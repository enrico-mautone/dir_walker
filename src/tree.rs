use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::SystemTime;

use crate::format::clean_path;

#[derive(Clone, Copy, Default, Debug)]
pub struct DirStats {
    pub size: u64,
    pub files: u64,
    pub dirs: u64,
}

pub struct ScanMessage {
    pub generation: u64,
    pub scan_id: u64,
    pub path: Option<PathBuf>,
    pub stats: Option<DirStats>,
    pub progress: Option<DirStats>,
    pub done: bool,
}

pub struct Node {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_virtual: bool,
    pub size: Option<u64>,
    pub stats: Option<DirStats>,
    pub modified: Option<SystemTime>,
    pub readonly: bool,
    pub children: Vec<usize>,
    pub children_loaded: bool,
    pub expanded: bool,
    pub depth: usize,
    pub parent: Option<usize>,
}

pub struct Tree {
    pub nodes: Vec<Node>,
    index: HashMap<PathBuf, usize>,
    pub stats_cache: HashMap<PathBuf, DirStats>,
    tx: Sender<ScanMessage>,
    pub generation: u64,
    pub active_scans: usize,
    next_scan_id: u64,
    pub scan_progress: HashMap<u64, DirStats>,
}

impl Tree {
    /// Build a tree rooted at the virtual filesystem root ("This PC" on Windows,
    /// "File System" elsewhere), expand the chain down to `start`, expand and
    /// start analyzing `start`, and return the index of the `start` node.
    pub fn new(start: &Path) -> (Tree, Receiver<ScanMessage>, usize) {
        let (tx, rx) = mpsc::channel();
        let mut tree = Tree {
            nodes: Vec::new(),
            index: HashMap::new(),
            stats_cache: HashMap::new(),
            tx,
            generation: 1,
            active_scans: 0,
            next_scan_id: 0,
            scan_progress: HashMap::new(),
        };
        tree.nodes.push(Node {
            path: PathBuf::new(),
            name: if cfg!(windows) { "This PC" } else { "File System" }.to_string(),
            is_dir: true,
            is_symlink: false,
            is_virtual: true,
            size: None,
            stats: None,
            modified: None,
            readonly: false,
            children: Vec::new(),
            children_loaded: false,
            expanded: true,
            depth: 0,
            parent: None,
        });
        tree.load_children(0);

        let start_clean = clean_path(start);
        let start_idx = tree
            .walk_to(&start_clean)
            .or_else(|| tree.select_fallback())
            .unwrap_or(0);

        if tree.nodes[start_idx].is_dir && !tree.nodes[start_idx].is_virtual {
            tree.set_expanded(start_idx, true);
        }
        (tree, rx, start_idx)
    }

    fn select_fallback(&mut self) -> Option<usize> {
        self.nodes
            .get(0)
            .and_then(|root| root.children.first().copied())
    }

    pub fn scanning(&self) -> bool {
        self.active_scans > 0
    }

    pub fn scan_totals(&self) -> DirStats {
        let mut total = DirStats::default();
        for s in self.scan_progress.values() {
            total.size += s.size;
            total.files += s.files;
            total.dirs += s.dirs;
        }
        total
    }

    /// Load the direct children of a node. The virtual root lists drives (or "/").
    pub fn load_children(&mut self, idx: usize) {
        if self.nodes[idx].children_loaded || !self.nodes[idx].is_dir {
            return;
        }
        if self.nodes[idx].is_virtual {
            self.load_drives(idx);
            return;
        }
        let dir_path = self.nodes[idx].path.clone();
        let depth = self.nodes[idx].depth + 1;

        struct Raw {
            is_dir: bool,
            is_symlink: bool,
            name: String,
            path: PathBuf,
            size: Option<u64>,
            modified: Option<SystemTime>,
            readonly: bool,
        }

        let mut raw: Vec<Raw> = Vec::new();
        if let Ok(rd) = fs::read_dir(&dir_path) {
            for entry in rd.flatten() {
                let path = entry.path();
                let Ok(ft) = entry.file_type() else { continue };
                let symlink = ft.is_symlink();
                let is_dir = ft.is_dir();
                let md = if symlink {
                    fs::symlink_metadata(&path).ok()
                } else {
                    entry.metadata().ok()
                };
                raw.push(Raw {
                    is_dir,
                    is_symlink: symlink,
                    name: entry.file_name().to_string_lossy().to_string(),
                    path,
                    size: if is_dir {
                        None
                    } else {
                        md.as_ref().map(|m| m.len())
                    },
                    modified: md.as_ref().and_then(|m| m.modified().ok()),
                    readonly: md.as_ref().map(|m| m.permissions().readonly()).unwrap_or(false),
                });
            }
        }

        raw.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        self.nodes[idx].children_loaded = true;
        for r in raw {
            let stats = if r.is_dir {
                self.stats_cache.get(&r.path).copied()
            } else {
                None
            };
            let size = if r.is_dir {
                stats.map(|s| s.size)
            } else {
                r.size
            };
            let node = Node {
                path: r.path.clone(),
                name: r.name,
                is_dir: r.is_dir,
                is_symlink: r.is_symlink,
                is_virtual: false,
                size,
                stats,
                modified: r.modified,
                readonly: r.readonly,
                children: Vec::new(),
                children_loaded: false,
                expanded: false,
                depth,
                parent: Some(idx),
            };
            let child_idx = self.nodes.len();
            self.nodes.push(node);
            self.index.insert(r.path, child_idx);
            self.nodes[idx].children.push(child_idx);
        }
    }

    fn load_drives(&mut self, idx: usize) {
        self.nodes[idx].children_loaded = true;
        let mut roots: Vec<(String, PathBuf)> = Vec::new();
        #[cfg(windows)]
        {
            for letter in b'A'..=b'Z' {
                let p = PathBuf::from(format!("{}:\\", letter as char));
                if fs::metadata(&p).is_ok() {
                    roots.push((format!("{}:\\", letter as char), p));
                }
            }
        }
        #[cfg(not(windows))]
        {
            roots.push(("/".to_string(), PathBuf::from("/")));
        }
        roots.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        roots.dedup_by(|a, b| a.1 == b.1);

        for (name, path) in roots {
            let meta = fs::metadata(&path).ok();
            let node = Node {
                path: path.clone(),
                name,
                is_dir: true,
                is_symlink: false,
                is_virtual: false,
                size: None,
                stats: None,
                modified: meta.as_ref().and_then(|m| m.modified().ok()),
                readonly: meta.as_ref().map(|m| m.permissions().readonly()).unwrap_or(false),
                children: Vec::new(),
                children_loaded: false,
                expanded: false,
                depth: self.nodes[idx].depth + 1,
                parent: Some(idx),
            };
            let child_idx = self.nodes.len();
            self.nodes.push(node);
            self.index.insert(path, child_idx);
            self.nodes[idx].children.push(child_idx);
        }
    }

    /// Walk from the virtual root to `path`, loading and silently expanding
    /// intermediate folders. Returns the index of the target node if the path
    /// can actually be resolved through the filesystem.
    pub fn walk_to(&mut self, path: &Path) -> Option<usize> {
        self.load_children(0);
        let clean = clean_path(path);
        let components: Vec<String> = clean
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect();
        if components.is_empty() {
            return Some(0);
        }

        // First real component: drive root "C:\" on Windows, "/" on Unix.
        let trim_sep = |s: &str| s.trim_end_matches(['\\', '/']).to_lowercase();
        let first = trim_sep(&components[0]);
        let root_idx = self.nodes[0].children.iter().copied().find(|&c| {
            let n = &self.nodes[c];
            trim_sep(&n.name) == first || trim_sep(&n.path.to_string_lossy()) == first
        })?;
        let mut cur = root_idx;
        for comp in components.iter().skip(1) {
            if comp.is_empty() || comp == "." || comp == "/" || comp == "\\" {
                continue;
            }
            self.expand_silent(cur);
            let next = self.nodes[cur]
                .children
                .iter()
                .copied()
                .find(|&c| self.nodes[c].name.eq_ignore_ascii_case(comp))?;
            cur = next;
        }
        Some(cur)
    }

    /// Expand a folder without starting a background scan (used while walking
    /// to a target or during expand-all).
    pub fn expand_silent(&mut self, idx: usize) {
        if !self.nodes[idx].is_dir || self.nodes[idx].is_symlink {
            return;
        }
        self.load_children(idx);
        self.nodes[idx].expanded = true;
    }

    /// Expand/collapse a folder. Expanding a real (non-drive) folder starts an
    /// asynchronous size analysis if it has never been analyzed.
    pub fn set_expanded(&mut self, idx: usize, expanded: bool) {
        if !self.nodes[idx].is_dir || self.nodes[idx].is_symlink {
            return;
        }
        self.nodes[idx].expanded = expanded;
        if expanded {
            self.load_children(idx);
            if !self.nodes[idx].is_virtual && !self.is_drive_root(idx) {
                self.ensure_scanned(idx);
            }
        }
    }

    pub fn toggle_expanded(&mut self, idx: usize) {
        let target = !self.nodes[idx].expanded;
        self.set_expanded(idx, target);
    }

    fn is_drive_root(&self, idx: usize) -> bool {
        self.nodes[idx].parent == Some(0) && !self.nodes[idx].is_virtual
    }

    /// Start a background analysis of the directory at `idx` if it is not
    /// already cached.
    pub fn ensure_scanned(&mut self, idx: usize) {
        let node = &self.nodes[idx];
        if !node.is_dir || node.is_virtual || node.is_symlink {
            return;
        }
        let path = node.path.clone();
        if self.stats_cache.contains_key(&path) {
            return;
        }
        self.start_scan(path);
    }

    /// Force a fresh scan of the directory at `idx` (ignores the cache).
    pub fn scan_now(&mut self, idx: usize) {
        let node = &self.nodes[idx];
        if !node.is_dir || node.is_virtual || node.is_symlink {
            return;
        }
        let path = node.path.clone();
        self.start_scan(path);
    }

    fn start_scan(&mut self, path: PathBuf) {
        self.next_scan_id += 1;
        let scan_id = self.next_scan_id;
        let generation = self.generation;
        self.active_scans += 1;
        self.scan_progress.insert(scan_id, DirStats::default());
        let tx = self.tx.clone();
        thread::spawn(move || {
            let mut total = DirStats::default();
            scan_dir(&path, &tx, generation, scan_id, &mut total);
            let _ = tx.send(ScanMessage {
                generation,
                scan_id,
                path: None,
                stats: None,
                progress: None,
                done: true,
            });
        });
    }

    /// Reload the children of a directory and re-run its analysis.
    pub fn reload(&mut self, idx: usize) {
        if !self.nodes[idx].is_dir || self.nodes[idx].is_virtual {
            return;
        }
        let path = self.nodes[idx].path.clone();
        let keys: Vec<PathBuf> = self
            .stats_cache
            .keys()
            .filter(|k| k.starts_with(&path))
            .cloned()
            .collect();
        for k in keys {
            self.stats_cache.remove(&k);
        }
        let was_expanded = self.nodes[idx].expanded;
        {
            let node = &mut self.nodes[idx];
            node.children.clear();
            node.children_loaded = false;
            node.size = None;
            node.stats = None;
            node.expanded = was_expanded;
        }
        if was_expanded {
            self.load_children(idx);
            self.ensure_scanned(idx);
        }
    }

    /// Refresh the listing of the virtual root (re-enumerate drives).
    pub fn reload_virtual(&mut self) {
        let node = &mut self.nodes[0];
        node.children.clear();
        node.children_loaded = false;
        node.expanded = true;
        self.load_children(0);
    }

    pub fn collapse_all_keep(&mut self, keep_idx: usize) {
        // Expand only the ancestors of keep_idx.
        let mut chain: Vec<usize> = Vec::new();
        let mut cur = self.nodes[keep_idx].parent;
        while let Some(p) = cur {
            chain.push(p);
            cur = self.nodes[p].parent;
        }
        for i in 0..self.nodes.len() {
            if i == 0 || chain.contains(&i) {
                continue;
            }
            if self.nodes[i].is_dir {
                self.nodes[i].expanded = false;
            }
        }
    }

    /// Expand all currently loaded folders without triggering new scans.
    pub fn expand_all_loaded(&mut self) {
        let snapshot = self.nodes.len();
        for i in 0..snapshot {
            if self.nodes[i].is_dir && !self.nodes[i].is_symlink {
                self.expand_silent(i);
            }
        }
    }

    pub fn visible_rows(&self, dirs_only: bool) -> Vec<usize> {
        let mut out = Vec::new();
        self.collect(0, dirs_only, true, &mut out);
        out
    }

    fn collect(&self, idx: usize, dirs_only: bool, is_root: bool, out: &mut Vec<usize>) {
        let node = &self.nodes[idx];
        if is_root || !dirs_only || node.is_dir {
            out.push(idx);
        }
        if node.is_dir && node.expanded {
            for &c in &node.children {
                self.collect(c, dirs_only, false, out);
            }
        }
    }

    pub fn apply(&mut self, msg: ScanMessage) {
        if msg.generation != self.generation {
            return;
        }
        if let Some(progress) = msg.progress {
            self.scan_progress.insert(msg.scan_id, progress);
        }
        if let (Some(path), Some(stats)) = (msg.path, msg.stats) {
            self.stats_cache.insert(path.clone(), stats);
            if let Some(&idx) = self.index.get(&path) {
                self.nodes[idx].stats = Some(stats);
                self.nodes[idx].size = Some(stats.size);
            }
        }
        if msg.done {
            self.scan_progress.remove(&msg.scan_id);
            self.active_scans = self.active_scans.saturating_sub(1);
        }
    }
}

fn scan_dir(
    dir: &Path,
    tx: &Sender<ScanMessage>,
    generation: u64,
    scan_id: u64,
    total: &mut DirStats,
) -> DirStats {
    let mut stats = DirStats::default();
    let Ok(rd) = fs::read_dir(dir) else {
        return stats;
    };
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            total.dirs += 1;
            let child = scan_dir(&entry.path(), tx, generation, scan_id, total);
            stats.size += child.size;
            stats.files += child.files;
            stats.dirs += child.dirs + 1;
        } else if ft.is_file() {
            if let Ok(md) = entry.metadata() {
                stats.size += md.len();
                stats.files += 1;
                total.files += 1;
                total.size += md.len();
                if total.files % 256 == 0 {
                    let _ = tx.send(ScanMessage {
                        generation,
                        scan_id,
                        path: None,
                        stats: None,
                        progress: Some(*total),
                        done: false,
                    });
                }
            }
        }
    }
    let _ = tx.send(ScanMessage {
        generation,
        scan_id,
        path: Some(dir.to_path_buf()),
        stats: Some(stats),
        progress: Some(*total),
        done: false,
    });
    stats
}
