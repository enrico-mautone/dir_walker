use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::SystemTime;

#[derive(Clone, Copy, Default, Debug)]
pub struct DirStats {
    pub size: u64,
    pub files: u64,
    pub dirs: u64,
}

pub struct ScanMessage {
    pub generation: u64,
    pub path: Option<PathBuf>,
    pub stats: Option<DirStats>,
    pub total: Option<DirStats>,
    pub done: bool,
}

pub struct Node {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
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
    pub root: PathBuf,
    pub generation: u64,
    pub scanning: bool,
    pub progress: DirStats,
}

impl Tree {
    pub fn new(root: PathBuf) -> (Tree, Receiver<ScanMessage>) {
        let root = fs::canonicalize(&root).unwrap_or(root);
        let mut tree = Tree {
            nodes: Vec::new(),
            index: HashMap::new(),
            stats_cache: HashMap::new(),
            root: root.clone(),
            generation: 1,
            scanning: false,
            progress: DirStats::default(),
        };
        tree.build_root();
        let rx = tree.start_scan();
        (tree, rx)
    }

    fn build_root(&mut self) {
        self.nodes.clear();
        self.index.clear();
        self.progress = DirStats::default();
        let meta = fs::metadata(&self.root).ok();
        let name = self
            .root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| self.root.to_string_lossy().to_string());
        self.nodes.push(Node {
            path: self.root.clone(),
            name,
            is_dir: true,
            is_symlink: false,
            size: None,
            stats: None,
            modified: meta.as_ref().and_then(|m| m.modified().ok()),
            readonly: meta.as_ref().map(|m| m.permissions().readonly()).unwrap_or(false),
            children: Vec::new(),
            children_loaded: false,
            expanded: true,
            depth: 0,
            parent: None,
        });
        self.index.insert(self.root.clone(), 0);
        self.load_children(0);
    }

    fn start_scan(&mut self) -> Receiver<ScanMessage> {
        let (tx, rx) = mpsc::channel();
        self.scanning = true;
        let root = self.root.clone();
        let generation = self.generation;
        thread::spawn(move || {
            let mut total = DirStats::default();
            scan_dir(&root, &tx, generation, &mut total);
            let _ = tx.send(ScanMessage {
                generation,
                path: None,
                stats: None,
                total: Some(total),
                done: true,
            });
        });
        rx
    }

    /// Switch the tree root to a new directory and restart scanning.
    pub fn set_root(&mut self, path: PathBuf) -> Receiver<ScanMessage> {
        let path = fs::canonicalize(&path).unwrap_or(path);
        self.root = path;
        self.generation += 1;
        self.stats_cache.clear();
        self.build_root();
        self.start_scan()
    }

    /// Refresh the current directory: rebuild the tree and rescan.
    pub fn refresh(&mut self) -> Receiver<ScanMessage> {
        self.generation += 1;
        self.stats_cache.clear();
        self.build_root();
        self.start_scan()
    }

    pub fn load_children(&mut self, idx: usize) {
        if self.nodes[idx].children_loaded || !self.nodes[idx].is_dir {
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

    pub fn set_expanded(&mut self, idx: usize, expanded: bool) {
        if !self.nodes[idx].is_dir || self.nodes[idx].is_symlink {
            return;
        }
        self.nodes[idx].expanded = expanded;
        if expanded {
            self.load_children(idx);
        }
    }

    pub fn toggle_expanded(&mut self, idx: usize) {
        let target = !self.nodes[idx].expanded;
        self.set_expanded(idx, target);
    }

    pub fn collapse_all(&mut self) {
        for i in 1..self.nodes.len() {
            self.nodes[i].expanded = false;
        }
    }

    pub fn expand_all_loaded(&mut self) {
        let mut i = 0;
        while i < self.nodes.len() {
            if self.nodes[i].is_dir && !self.nodes[i].is_symlink {
                self.load_children(i);
                self.nodes[i].expanded = true;
            }
            i += 1;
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
        if let Some(total) = msg.total {
            self.progress = total;
        }
        if let (Some(path), Some(stats)) = (msg.path, msg.stats) {
            self.stats_cache.insert(path.clone(), stats);
            if let Some(&idx) = self.index.get(&path) {
                self.nodes[idx].stats = Some(stats);
                self.nodes[idx].size = Some(stats.size);
            }
        }
        if msg.done {
            self.scanning = false;
        }
    }

    pub fn root_stats(&self) -> Option<DirStats> {
        self.stats_cache.get(&self.root).copied()
    }
}

fn scan_dir(dir: &Path, tx: &Sender<ScanMessage>, generation: u64, total: &mut DirStats) -> DirStats {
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
            let child = scan_dir(&entry.path(), tx, generation, total);
            stats.size += child.size;
            stats.files += child.files;
            stats.dirs += child.dirs + 1;
        } else if ft.is_file() {
            if let Ok(md) = entry.metadata() {
                stats.size += md.len();
                stats.files += 1;
                total.files += 1;
                total.size += md.len();
                if total.files % 512 == 0 {
                    let _ = tx.send(ScanMessage {
                        generation,
                        path: None,
                        stats: None,
                        total: Some(*total),
                        done: false,
                    });
                }
            }
        }
    }
    let _ = tx.send(ScanMessage {
        generation,
        path: Some(dir.to_path_buf()),
        stats: Some(stats),
        total: None,
        done: false,
    });
    stats
}
