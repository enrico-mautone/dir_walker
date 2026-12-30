use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::format::clean_path;

#[derive(Clone, Copy, Default, Debug)]
pub struct DirStats {
    pub size: u64,
    pub files: u64,
    pub dirs: u64,
}

/// A cached scan result for one directory, with the time (Unix seconds) when
/// the scan that produced it was started.
#[derive(Clone, Copy, Debug)]
pub struct ScanRecord {
    pub stats: DirStats,
    pub scanned_at: i64,
}

/// Progress of a scan currently running in the background.
#[derive(Clone, Debug)]
pub struct ScanState {
    /// Directory the scan was launched on.
    pub root: PathBuf,
    /// Display name of that directory.
    pub name: String,
    /// File/dir counters accumulated so far.
    pub progress: DirStats,
    /// Total files in the scanned subtree (known after the counting pass).
    pub total_files: Option<u64>,
}

pub struct ScanMessage {
    pub generation: u64,
    pub scan_id: u64,
    pub path: Option<PathBuf>,
    pub stats: Option<DirStats>,
    pub progress: Option<DirStats>,
    pub total_files: Option<u64>,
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
    /// Unix timestamp of the scan that produced `stats`, if any.
    pub scanned_at: Option<i64>,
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
    pub stats_cache: HashMap<PathBuf, ScanRecord>,
    cache_path: Option<PathBuf>,
    tx: Sender<ScanMessage>,
    pub generation: u64,
    pub active_scans: usize,
    next_scan_id: u64,
    pub scan_states: HashMap<u64, ScanState>,
    scan_started_at: HashMap<u64, i64>,
}

impl Tree {
    /// Build a tree rooted at the virtual filesystem root ("This PC" on Windows,
    /// "File System" elsewhere), expand the chain down to `start`, expand and
    /// start analyzing `start`, and return the index of the `start` node.
    pub fn new(start: &Path) -> (Tree, Receiver<ScanMessage>, usize) {
        let cache_path = if cfg!(test) {
            None
        } else {
            default_cache_path()
        };
        Self::new_with_cache(start, cache_path)
    }

    /// Like [`Tree::new`] but with an explicit persistent cache file (or `None`
    /// to keep the cache in memory only).
    pub fn new_with_cache(
        start: &Path,
        cache_path: Option<PathBuf>,
    ) -> (Tree, Receiver<ScanMessage>, usize) {
        let (tx, rx) = mpsc::channel();
        let stats_cache = cache_path
            .as_ref()
            .map(|p| load_cache(p))
            .unwrap_or_default();
        let mut tree = Tree {
            nodes: Vec::new(),
            index: HashMap::new(),
            stats_cache,
            cache_path,
            tx,
            generation: 1,
            active_scans: 0,
            next_scan_id: 0,
            scan_states: HashMap::new(),
            scan_started_at: HashMap::new(),
        };
        tree.nodes.push(Node {
            path: PathBuf::new(),
            name: if cfg!(windows) { "This PC" } else { "File System" }.to_string(),
            is_dir: true,
            is_symlink: false,
            is_virtual: true,
            size: None,
            stats: None,
            scanned_at: None,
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
        for s in self.scan_states.values() {
            total.size += s.progress.size;
            total.files += s.progress.files;
            total.dirs += s.progress.dirs;
        }
        total
    }

    /// The active scan that covers `path` (the scanned folder itself or one of
    /// its descendants), preferring the most recently launched one.
    pub fn scan_for_path(&self, path: &Path) -> Option<&ScanState> {
        self.scan_states
            .iter()
            .filter(|(_, state)| path == state.root || path.starts_with(&state.root))
            .max_by_key(|(id, _)| **id)
            .map(|(_, state)| state)
    }

    fn save_cache(&self) {
        let Some(path) = &self.cache_path else { return };
        let mut out = String::new();
        out.push_str("dir_walker_scan_cache_v1\n");
        for (p, rec) in &self.stats_cache {
            out.push_str(&hex_encode(p.to_string_lossy().as_bytes()));
            out.push('\t');
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\n",
                rec.stats.size, rec.stats.files, rec.stats.dirs, rec.scanned_at
            ));
        }
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        let _ = fs::write(path, out);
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
            let record = if r.is_dir {
                self.stats_cache.get(&r.path).copied()
            } else {
                None
            };
            let stats = record.map(|rec| rec.stats);
            let scanned_at = record.map(|rec| rec.scanned_at);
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
                scanned_at,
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
                scanned_at: None,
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
        if self.scan_for_path(&path).is_some() {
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
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| clean_path(&path).display().to_string());
        self.scan_states.insert(
            scan_id,
            ScanState {
                root: path.clone(),
                name,
                progress: DirStats::default(),
                total_files: None,
            },
        );
        self.scan_started_at.insert(scan_id, now_unix());
        let tx = self.tx.clone();
        thread::spawn(move || {
            let total_files = count_files(&path);
            let _ = tx.send(ScanMessage {
                generation,
                scan_id,
                path: None,
                stats: None,
                progress: None,
                total_files: Some(total_files),
                done: false,
            });
            let mut total = DirStats::default();
            scan_dir(&path, &tx, generation, scan_id, &mut total);
            let _ = tx.send(ScanMessage {
                generation,
                scan_id,
                path: None,
                stats: None,
                progress: None,
                total_files: None,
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
            node.scanned_at = None;
            node.expanded = was_expanded;
        }
        self.save_cache();
        if was_expanded {
            self.load_children(idx);
        }
        self.ensure_scanned(idx);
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
        if let Some(total) = msg.total_files {
            if let Some(state) = self.scan_states.get_mut(&msg.scan_id) {
                state.total_files = Some(total);
            }
        }
        if let Some(progress) = msg.progress {
            if let Some(state) = self.scan_states.get_mut(&msg.scan_id) {
                state.progress = progress;
            }
        }
        if let (Some(path), Some(stats)) = (msg.path, msg.stats) {
            let scanned_at = self
                .scan_started_at
                .get(&msg.scan_id)
                .copied()
                .unwrap_or_else(now_unix);
            self.stats_cache.insert(path.clone(), ScanRecord { stats, scanned_at });
            if let Some(&idx) = self.index.get(&path) {
                self.nodes[idx].stats = Some(stats);
                self.nodes[idx].size = Some(stats.size);
                self.nodes[idx].scanned_at = Some(scanned_at);
            }
        }
        if msg.done {
            self.scan_states.remove(&msg.scan_id);
            self.scan_started_at.remove(&msg.scan_id);
            self.active_scans = self.active_scans.saturating_sub(1);
            self.save_cache();
        }
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn default_cache_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(base) = env::var_os("LOCALAPPDATA").or_else(|| env::var_os("APPDATA")) {
            return Some(PathBuf::from(base).join("dir_walker").join("scan_cache.tsv"));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(base) = env::var_os("XDG_CACHE_HOME") {
            return Some(PathBuf::from(base).join("dir_walker").join("scan_cache.tsv"));
        }
        if let Some(home) = env::var_os("HOME") {
            return Some(
                PathBuf::from(home)
                    .join(".cache")
                    .join("dir_walker")
                    .join("scan_cache.tsv"),
            );
        }
    }
    Some(env::temp_dir().join("dir_walker").join("scan_cache.tsv"))
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    let nibble = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    };
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        out.push((nibble(pair[0])? << 4) | nibble(pair[1])?);
    }
    Some(out)
}

fn load_cache(path: &Path) -> HashMap<PathBuf, ScanRecord> {
    let mut map = HashMap::new();
    let Ok(text) = fs::read_to_string(path) else {
        return map;
    };
    for line in text.lines().skip(1) {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() != 5 {
            continue;
        }
        let (Some(size), Some(files), Some(dirs), Some(scanned_at)) = (
            parts[1].parse::<u64>().ok(),
            parts[2].parse::<u64>().ok(),
            parts[3].parse::<u64>().ok(),
            parts[4].parse::<i64>().ok(),
        ) else {
            continue;
        };
        let Some(bytes) = hex_decode(parts[0]) else { continue };
        let Ok(path_str) = String::from_utf8(bytes) else { continue };
        map.insert(
            PathBuf::from(path_str),
            ScanRecord {
                stats: DirStats { size, files, dirs },
                scanned_at,
            },
        );
    }
    map
}

fn count_files(dir: &Path) -> u64 {
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            total += count_files(&entry.path());
        } else if ft.is_file() {
            total += 1;
        }
    }
    total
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
                if total.files % 128 == 0 {
                    let _ = tx.send(ScanMessage {
                        generation,
                        scan_id,
                        path: None,
                        stats: None,
                        progress: Some(*total),
                        total_files: None,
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
        total_files: None,
        done: false,
    });
    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn drain_until_done(tree: &mut Tree, rx: &Receiver<ScanMessage>) {
        let start = std::time::Instant::now();
        while tree.scanning() && start.elapsed() < Duration::from_secs(5) {
            while let Ok(msg) = rx.try_recv() {
                tree.apply(msg);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        while let Ok(msg) = rx.try_recv() {
            tree.apply(msg);
        }
        assert!(!tree.scanning(), "scan did not finish in time");
    }

    #[test]
    fn scan_cache_persists_across_tree_instances() {
        let base = env::temp_dir().join(format!(
            "dir_walker_tree_cache_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("sub")).unwrap();
        fs::write(base.join("sub/a.txt"), b"abc").unwrap();
        fs::write(base.join("b.txt"), b"defgh").unwrap();
        let cache_file = base.with_extension("cache.tsv");
        let _ = fs::remove_file(&cache_file);

        let (mut tree, rx, _start) = Tree::new_with_cache(&base, Some(cache_file.clone()));
        assert!(tree.scanning());
        drain_until_done(&mut tree, &rx);
        assert!(cache_file.exists());
        let clean_base = clean_path(&fs::canonicalize(&base).unwrap());
        let rec = *tree.stats_cache.get(&clean_base).expect("root stats cached");
        assert_eq!(rec.stats.files, 2);
        assert!(rec.scanned_at > 0);

        // A fresh instance reuses the persisted cache without scanning again.
        let (mut tree2, rx2, start_idx) = Tree::new_with_cache(&base, Some(cache_file.clone()));
        assert!(!tree2.scanning(), "cached start folder should not rescan");
        assert_eq!(tree2.nodes[start_idx].stats.unwrap().files, 2);
        assert!(tree2.nodes[start_idx].scanned_at.is_some());
        assert!(tree2.nodes[start_idx].children_loaded);
        let _ = rx2.try_recv();

        // The scanned state is exposed for the root and its subfolders only.
        let root_path = tree2.nodes[start_idx].path.clone();
        let sub_idx = tree2.nodes[start_idx]
            .children
            .iter()
            .copied()
            .find(|&c| tree2.nodes[c].name == "sub")
            .unwrap();
        tree2.scan_states.insert(
            99,
            ScanState {
                root: root_path.clone(),
                name: "base".to_string(),
                progress: DirStats::default(),
                total_files: Some(4),
            },
        );
        assert!(tree2.scan_for_path(&root_path).is_some());
        let sub_path = tree2.nodes[sub_idx].path.clone();
        assert!(tree2.scan_for_path(&sub_path).is_some());
        assert!(tree2.scan_for_path(&base.with_extension("cache.tsv")).is_none());

        let _ = fs::remove_file(&cache_file);
        let _ = fs::remove_dir_all(&base);
    }
}
