use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use ratatui::layout::Rect;
use ratatui::widgets::ListState;

use crate::format::{clean_path, format_date};
use crate::tree::{ScanMessage, Tree};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Command,
}

/// Which pane receives keyboard navigation: the tree or the allocation map.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
    Tree,
    Map,
}

/// A clickable rectangle in the allocation treemap, bound to a tree node.
#[derive(Clone, Copy, Debug)]
pub struct MapHit {
    pub rect: Rect,
    pub node: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Info,
    Success,
    Error,
}

pub struct Status {
    pub kind: StatusKind,
    pub text: String,
}

pub struct App {
    pub tree: Tree,
    rx: Receiver<ScanMessage>,
    pub visible: Vec<usize>,
    pub selected: usize,
    pub list_state: ListState,
    pub dirs_only: bool,
    pub mode: Mode,
    pub command_input: String,
    pub history: Vec<String>,
    history_pos: Option<usize>,
    pub status: Option<Status>,
    pub show_help: bool,
    pub spinner: usize,
    pub should_quit: bool,
    pub page_height: usize,
    pub focus: Focus,
    /// When set (while navigating the map with the keyboard), the treemap
    /// stays anchored to this directory instead of following the selection.
    pub map_root: Option<usize>,
    /// Hit rectangles produced by the last render of the allocation map.
    pub treemap_hits: Vec<MapHit>,
}

const COMMANDS: [&str; 11] = [
    "cd", "..", "go", "go -d", "ls", "cls", "scan", "rescan", "help", "exit", "quit",
];

impl App {
    pub fn new(start: Option<PathBuf>) -> App {
        let raw = start
            .or_else(|| env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let resolved = clean_path(&fs::canonicalize(&raw).unwrap_or(raw));
        let (tree, rx, start_idx) = Tree::new(&resolved);
        let mut app = App {
            tree,
            rx,
            visible: Vec::new(),
            selected: 0,
            list_state: ListState::default(),
            dirs_only: false,
            mode: Mode::Normal,
            command_input: String::new(),
            history: Vec::new(),
            history_pos: None,
            status: None,
            show_help: false,
            spinner: 0,
            should_quit: false,
            page_height: 20,
            focus: Focus::Tree,
            map_root: None,
            treemap_hits: Vec::new(),
        };
        app.recompute_visible(Some(start_idx));
        app.scroll_selection_to_top();
        app
    }

    /// Directory whose allocation the map shows for a given tree selection:
    /// the folder itself when a folder is selected, its parent for files.
    pub fn auto_map_root(&self, sel: usize) -> Option<usize> {
        let n = self.tree.nodes.get(sel)?;
        if n.is_dir {
            Some(sel)
        } else {
            n.parent
        }
    }

    /// Expand the ancestors of `idx` without triggering new scans so the node
    /// becomes visible in the tree.
    fn reveal_ancestors(&mut self, idx: usize) {
        let mut chain = Vec::new();
        let mut cur = self.tree.nodes[idx].parent;
        while let Some(p) = cur {
            chain.push(p);
            cur = self.tree.nodes[p].parent;
        }
        for &p in chain.iter().rev() {
            if self.tree.nodes[p].is_dir && !self.tree.nodes[p].is_symlink && !self.tree.nodes[p].expanded
            {
                self.tree.expand_silent(p);
            }
        }
    }

    /// Select a node in the tree (e.g. from a click on an allocation block)
    /// and return keyboard focus to the tree.
    pub fn select_node(&mut self, idx: usize) {
        if idx >= self.tree.nodes.len() {
            return;
        }
        self.reveal_ancestors(idx);
        self.focus = Focus::Tree;
        self.map_root = None;
        self.recompute_visible(Some(idx));
    }

    /// Select a node while keeping the allocation map frozen on its root.
    fn select_node_keep_map(&mut self, idx: usize) {
        if idx >= self.tree.nodes.len() {
            return;
        }
        self.reveal_ancestors(idx);
        self.recompute_visible(Some(idx));
    }

    /// Handle a left click on the allocation map: selects the deepest block
    /// under the cursor (directory or file) in the tree.
    pub fn handle_map_click(&mut self, col: u16, row: u16) -> bool {
        let hit = self.treemap_hits.iter().rev().find(|h| {
            col >= h.rect.x
                && col < h.rect.x.saturating_add(h.rect.width)
                && row >= h.rect.y
                && row < h.rect.y.saturating_add(h.rect.height)
        });
        if let Some(h) = hit {
            let node = h.node;
            self.select_node(node);
            true
        } else {
            false
        }
    }

    /// Tab: switch keyboard focus between the tree and the allocation map.
    pub fn toggle_focus(&mut self) {
        match self.focus {
            Focus::Tree => {
                let Some(sel) = self.selected_node() else { return };
                let Some(root) = self.auto_map_root(sel) else { return };
                if self.treemap_hits.is_empty() {
                    self.toast(
                        StatusKind::Info,
                        "No allocation map here — analyze a folder first (press s)",
                    );
                    return;
                }
                self.map_root = Some(root);
                self.focus = Focus::Map;
                self.toast(
                    StatusKind::Info,
                    "Allocation map focus — arrows select blocks · Enter opens · Tab/Esc back",
                );
            }
            Focus::Map => self.exit_map_focus(false),
        }
    }

    pub fn exit_map_focus(&mut self, quiet: bool) {
        self.focus = Focus::Tree;
        self.map_root = None;
        if !quiet {
            self.status = None;
        }
    }

    /// Move the block selection inside the allocation map using arrow keys.
    pub fn map_move(&mut self, dx: i32, dy: i32) {
        if self.treemap_hits.is_empty() {
            return;
        }
        let current = self.selected_node().and_then(|idx| {
            self.treemap_hits
                .iter()
                .rev()
                .find(|h| h.node == idx)
                .copied()
        });
        let Some(cur) = current else {
            let node = self.treemap_hits[0].node;
            self.select_node_keep_map(node);
            return;
        };
        let cur_cx = cur.rect.x as i32 * 2 + cur.rect.width as i32;
        let cur_cy = cur.rect.y as i32 * 2 + cur.rect.height as i32;
        let mut best: Option<(i64, usize)> = None;
        for h in &self.treemap_hits {
            if h.node == cur.node {
                continue;
            }
            // Ignore ancestor containers of the current block.
            if cur.rect.x >= h.rect.x
                && cur.rect.y >= h.rect.y
                && cur.rect.x + cur.rect.width <= h.rect.x + h.rect.width
                && cur.rect.y + cur.rect.height <= h.rect.y + h.rect.height
            {
                continue;
            }
            let cx = h.rect.x as i32 * 2 + h.rect.width as i32;
            let cy = h.rect.y as i32 * 2 + h.rect.height as i32;
            let vx = cx - cur_cx;
            let vy = cy - cur_cy;
            let (primary, perp) = if dx != 0 {
                if vx * dx <= 0 {
                    continue;
                }
                (vx.abs(), vy.abs())
            } else {
                if vy * dy <= 0 {
                    continue;
                }
                (vy.abs(), vx.abs())
            };
            let score = primary as i64 * 2 + perp as i64 * 3;
            if best.map_or(true, |(bs, _)| score < bs) {
                best = Some((score, h.node));
            }
        }
        if let Some((_, node)) = best {
            self.select_node_keep_map(node);
        }
    }

    /// Enter while the map is focused: open the selected folder inside the map
    /// (drill down) or confirm a file selection and return to the tree.
    pub fn map_enter(&mut self) {
        let Some(idx) = self.selected_node() else { return };
        let (is_dir, is_virtual, name) = {
            let n = &self.tree.nodes[idx];
            (n.is_dir, n.is_virtual, n.name.clone())
        };
        if is_dir && !is_virtual {
            if self.map_root == Some(idx) {
                // already showing this folder's contents: drill to first child
                if let Some(&first) = self.tree.nodes[idx].children.first() {
                    self.select_node_keep_map(first);
                }
            } else {
                self.map_root = Some(idx);
                self.toast(
                    StatusKind::Info,
                    format!("Allocation of {name} — Tab/Esc to leave the map"),
                );
            }
        } else {
            self.exit_map_focus(true);
        }
    }

    /// Place the selected row near the top of the viewport so its children
    /// (directly below it) are visible after a jump or at startup.
    fn scroll_selection_to_top(&mut self) {
        *self.list_state.offset_mut() = self.selected.saturating_sub(1);
    }

    pub fn recompute_visible(&mut self, keep_node: Option<usize>) {
        self.visible = self.tree.visible_rows(self.dirs_only);
        if self.visible.is_empty() {
            self.visible = vec![0];
        }
        let pos = keep_node
            .and_then(|n| self.visible.iter().position(|&v| v == n))
            .unwrap_or_else(|| self.selected.min(self.visible.len() - 1));
        self.selected = pos;
        self.list_state.select(Some(pos));
    }

    pub fn selected_node(&self) -> Option<usize> {
        self.visible.get(self.selected).copied()
    }

    /// Directory used to resolve relative command paths: the selected folder,
    /// or the parent of the selected file.
    pub fn selected_dir(&self) -> Option<PathBuf> {
        let idx = self.selected_node()?;
        let n = &self.tree.nodes[idx];
        if n.is_dir && !n.is_virtual {
            return Some(n.path.clone());
        }
        let p = n.parent?;
        let pn = &self.tree.nodes[p];
        if pn.is_dir && !pn.is_virtual {
            Some(pn.path.clone())
        } else {
            None
        }
    }

    pub fn drain_scan(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            self.tree.apply(msg);
        }
    }

    pub fn tick(&mut self) {
        self.spinner = self.spinner.wrapping_add(1);
        self.drain_scan();
    }

    fn toast(&mut self, kind: StatusKind, text: impl Into<String>) {
        self.status = Some(Status {
            kind,
            text: text.into(),
        });
    }

    // ---------- navigation ----------

    pub fn move_selection(&mut self, delta: isize) {
        if self.visible.is_empty() {
            return;
        }
        let last = self.visible.len() - 1;
        let cur = self.selected as isize;
        let next = (cur + delta).clamp(0, last as isize) as usize;
        self.selected = next;
        self.list_state.select(Some(next));
    }

    pub fn go_top(&mut self) {
        self.selected = 0;
        self.list_state.select(Some(0));
    }

    pub fn go_bottom(&mut self) {
        if !self.visible.is_empty() {
            self.selected = self.visible.len() - 1;
            self.list_state.select(Some(self.selected));
        }
    }

    pub fn page(&mut self, down: bool) {
        let step = self.page_height.saturating_sub(1).max(1) as isize;
        self.move_selection(if down { step } else { -step });
    }

    pub fn activate_selected(&mut self) {
        let Some(idx) = self.selected_node() else { return };
        let node = &self.tree.nodes[idx];
        if node.is_dir && !node.is_symlink {
            let became_expanded = !node.expanded;
            self.tree.toggle_expanded(idx);
            self.recompute_visible(Some(idx));
            if became_expanded
                && !self.tree.nodes[idx].is_virtual
                && self.tree.nodes[idx].stats.is_none()
            {
                let scanning = self.tree.scan_for_path(&self.tree.nodes[idx].path).is_some();
                if scanning {
                    let name = self.tree.nodes[idx].name.clone();
                    self.toast(StatusKind::Info, format!("Analyzing {name}…"));
                }
            }
        } else {
            let name = node.name.clone();
            self.toast(
                StatusKind::Info,
                format!("{name} is a file — press Enter on a folder to expand it"),
            );
        }
    }

    pub fn expand_or_descend(&mut self) {
        let Some(idx) = self.selected_node() else { return };
        let node = &self.tree.nodes[idx];
        if node.is_dir && !node.is_symlink {
            if !node.expanded {
                self.tree.set_expanded(idx, true);
                self.recompute_visible(Some(idx));
            } else if let Some(&first) = self.tree.nodes[idx].children.first() {
                self.recompute_visible(Some(idx));
                if let Some(pos) = self.visible.iter().position(|&v| v == first) {
                    self.selected = pos;
                    self.list_state.select(Some(pos));
                }
            }
        }
    }

    pub fn collapse_or_parent(&mut self) {
        let Some(idx) = self.selected_node() else { return };
        if idx != 0 && self.tree.nodes[idx].is_dir && self.tree.nodes[idx].expanded {
            self.tree.set_expanded(idx, false);
            self.recompute_visible(Some(idx));
            return;
        }
        self.jump_to_parent();
    }

    pub fn jump_to_parent(&mut self) {
        let Some(idx) = self.selected_node() else { return };
        match self.tree.nodes[idx].parent {
            Some(parent) => {
                self.recompute_visible(Some(parent));
            }
            None => self.toast(StatusKind::Info, "Already at the filesystem root"),
        }
    }

    pub fn toggle_dirs_only(&mut self) {
        let keep = self.selected_node();
        self.dirs_only = !self.dirs_only;
        self.recompute_visible(keep);
        if self.dirs_only {
            self.toast(StatusKind::Info, "Directories only — press d to show files again");
        } else {
            self.toast(StatusKind::Info, "Showing files and directories");
        }
    }

    pub fn toggle_expand_all(&mut self) {
        let any_expanded = self
            .visible
            .iter()
            .skip(1)
            .any(|&i| self.tree.nodes[i].is_dir && self.tree.nodes[i].expanded);
        let keep = self.selected_node();
        if any_expanded {
            if let Some(k) = keep {
                self.tree.collapse_all_keep(k);
            }
            self.toast(StatusKind::Info, "Collapsed all folders");
        } else {
            self.tree.expand_all_loaded();
            self.toast(
                StatusKind::Info,
                "Expanded loaded folders — press s to analyze sizes",
            );
        }
        self.recompute_visible(keep);
    }

    /// Analyze the selected folder (or the parent folder of a selected file).
    /// Cached results are reused: only folders never analyzed before are scanned.
    pub fn scan_selected(&mut self) {
        let Some(sel) = self.selected_node() else { return };
        let mut idx = sel;
        if !self.tree.nodes[idx].is_dir {
            match self.tree.nodes[idx].parent {
                Some(p) => idx = p,
                None => return,
            }
        }
        if self.tree.nodes[idx].is_virtual {
            self.toast(StatusKind::Error, "Select a drive or folder to analyze");
            return;
        }
        let name = self.tree.nodes[idx].name.clone();
        if let Some(record) = self.tree.stats_cache.get(&self.tree.nodes[idx].path).copied() {
            self.toast(
                StatusKind::Info,
                format!(
                    "{} already analyzed on {} — press r or run :rescan to refresh",
                    name,
                    format_date(record.scanned_at)
                ),
            );
            return;
        }
        if self.tree.scan_for_path(&self.tree.nodes[idx].path).is_some() {
            self.toast(StatusKind::Info, format!("Analyzing {name}…"));
            return;
        }
        self.tree.scan_now(idx);
        self.toast(StatusKind::Success, format!("Analyzing {name}…"));
    }

    /// Force a fresh scan of the selected folder (or the parent folder of a
    /// selected file), ignoring any cached result.
    pub fn rescan_selected(&mut self) {
        let Some(sel) = self.selected_node() else { return };
        let mut idx = sel;
        if !self.tree.nodes[idx].is_dir {
            match self.tree.nodes[idx].parent {
                Some(p) => idx = p,
                None => return,
            }
        }
        if self.tree.nodes[idx].is_virtual {
            self.toast(StatusKind::Error, "Select a drive or folder to rescan");
            return;
        }
        let name = self.tree.nodes[idx].name.clone();
        self.tree.reload(idx);
        self.recompute_visible(Some(idx));
        self.toast(StatusKind::Success, format!("Rescanning {name}…"));
    }

    pub fn refresh(&mut self) {
        let Some(sel) = self.selected_node() else { return };
        let idx = if self.tree.nodes[sel].is_dir {
            sel
        } else {
            match self.tree.nodes[sel].parent {
                Some(p) => p,
                None => return,
            }
        };
        if self.tree.nodes[idx].is_virtual {
            self.tree.reload_virtual();
            self.recompute_visible(None);
            self.go_top();
            self.toast(StatusKind::Info, "Refreshed drives");
            return;
        }
        let name = self.tree.nodes[idx].name.clone();
        self.tree.reload(idx);
        self.recompute_visible(Some(idx));
        self.toast(StatusKind::Success, format!("Rescanning {name}…"));
    }

    // ---------- command mode ----------

    pub fn enter_command_mode(&mut self) {
        self.mode = Mode::Command;
        self.command_input.clear();
        self.history_pos = None;
        self.show_help = false;
    }

    pub fn cancel_command_mode(&mut self) {
        self.mode = Mode::Normal;
        self.command_input.clear();
        self.history_pos = None;
    }

    pub fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let pos = match self.history_pos {
            None => self.history.len() - 1,
            Some(0) => 0,
            Some(p) => p - 1,
        };
        self.history_pos = Some(pos);
        self.command_input = self.history[pos].clone();
    }

    pub fn history_next(&mut self) {
        let Some(pos) = self.history_pos else { return };
        if pos + 1 >= self.history.len() {
            self.history_pos = None;
            self.command_input.clear();
        } else {
            self.history_pos = Some(pos + 1);
            self.command_input = self.history[pos + 1].clone();
        }
    }

    pub fn submit_command(&mut self) {
        let raw = self.command_input.trim().to_string();
        self.mode = Mode::Normal;
        self.command_input.clear();
        self.history_pos = None;
        if raw.is_empty() {
            return;
        }
        self.history.push(raw.clone());
        self.execute_command(&raw);
    }

    fn execute_command(&mut self, raw: &str) {
        let trimmed = raw.trim();
        let lower = trimmed.to_lowercase();

        if lower == ".." {
            self.jump_to_parent();
        } else if lower == "cd" {
            self.toast(StatusKind::Error, "Usage: cd <path>");
        } else if lower.starts_with("cd ") || lower.starts_with("cd\t") {
            let rest = trimmed[2..].trim().to_string();
            self.cd_to(&rest);
        } else if lower.starts_with("go") {
            let only = lower.split_whitespace().any(|t| t == "-d");
            let keep = self.selected_node();
            self.dirs_only = only;
            self.recompute_visible(keep);
            if only {
                self.toast(StatusKind::Success, "go -d · directories only");
            } else {
                self.toast(StatusKind::Success, "go · full tree view");
            }
        } else if lower == "ls" {
            self.refresh();
        } else if lower == "cls" {
            if let Some(sel) = self.selected_node() {
                self.tree.collapse_all_keep(sel);
                self.recompute_visible(Some(sel));
            }
            self.status = None;
        } else if lower == "scan" {
            self.scan_selected();
        } else if lower == "rescan" || lower == "scan --force" || lower == "scan -f" {
            self.rescan_selected();
        } else if lower == "exit" || lower == "quit" {
            self.should_quit = true;
        } else if lower == "help" || lower == "?" {
            self.show_help = true;
        } else {
            self.toast(
                StatusKind::Error,
                format!("Unknown command '{trimmed}' — try help"),
            );
        }
    }

    fn jump_to_path(&mut self, path: &PathBuf, verb: &str) {
        let clean = clean_path(path);
        if let Some(idx) = self.tree.walk_to(&clean) {
            self.tree.set_expanded(idx, true);
            self.recompute_visible(Some(idx));
            self.scroll_selection_to_top();
            let name = {
                let n = &self.tree.nodes[idx];
                if n.is_virtual {
                    n.name.clone()
                } else {
                    n.path
                        .file_name()
                        .map(|f| f.to_string_lossy().to_string())
                        .unwrap_or_else(|| clean.display().to_string())
                }
            };
            let scanning = self.tree.nodes[idx].is_dir
                && !self.tree.nodes[idx].is_virtual
                && self.tree.nodes[idx].stats.is_none()
                && self.tree.scan_for_path(&self.tree.nodes[idx].path).is_some();
            if scanning {
                self.toast(
                    StatusKind::Success,
                    format!("{verb} {name} — analyzing…"),
                );
            } else {
                self.toast(StatusKind::Success, format!("{verb} {name}"));
            }
        } else {
            self.toast(
                StatusKind::Error,
                format!("'{}' is not a valid directory", clean.display()),
            );
        }
    }

    fn cd_to(&mut self, input: &str) {
        let unquoted = input.trim_matches('"').trim_matches('\'');
        if unquoted.is_empty() {
            self.toast(StatusKind::Error, "Usage: cd <path>");
            return;
        }
        if unquoted == ".." {
            self.jump_to_parent();
            return;
        }
        if unquoted == "~" || unquoted.starts_with("~/") || unquoted.starts_with("~\\") {
            let home = expand_tilde(unquoted);
            match fs::canonicalize(&home) {
                Ok(p) if p.is_dir() => self.jump_to_path(&p, "Changed directory to"),
                _ => self.toast(StatusKind::Error, format!("'{input}' is not a valid directory")),
            }
            return;
        }
        let base = match self.selected_dir() {
            Some(d) => d,
            None => env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        };
        let expanded = PathBuf::from(unquoted);
        let candidate = if expanded.is_absolute() {
            expanded
        } else {
            base.join(expanded)
        };
        match fs::canonicalize(&candidate) {
            Ok(p) if p.is_dir() => self.jump_to_path(&p, "Changed directory to"),
            Ok(_) => self.toast(StatusKind::Error, format!("'{input}' is not a directory")),
            Err(_) => self.toast(
                StatusKind::Error,
                format!("'{input}' is not a valid directory"),
            ),
        }
    }

    pub fn complete_command(&mut self) {
        let input = self.command_input.clone();
        if input.trim().is_empty() {
            self.command_input = "cd ".to_string();
            return;
        }
        if let Some(rest) = input.strip_prefix("cd ") {
            let (dir_part, prefix) = match rest.rfind(|c| c == '/' || c == '\\') {
                Some(i) => (&rest[..=i], &rest[i + 1..]),
                None => ("", rest),
            };
            let base = if dir_part.is_empty() {
                match self.selected_dir() {
                    Some(d) => d,
                    None => return,
                }
            } else {
                let expanded = PathBuf::from(dir_part);
                if expanded.is_absolute() {
                    expanded
                } else {
                    match self.selected_dir() {
                        Some(d) => d.join(expanded),
                        None => return,
                    }
                }
            };
            let mut dirs: Vec<String> = match fs::read_dir(&base) {
                Ok(rd) => rd
                    .flatten()
                    .filter(|e| e.file_type().map(|f| f.is_dir()).unwrap_or(false))
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .filter(|n| n.to_lowercase().starts_with(&prefix.to_lowercase()))
                    .collect(),
                Err(_) => Vec::new(),
            };
            dirs.sort_by_key(|n| n.to_lowercase());
            if let Some(first) = dirs.first() {
                self.command_input = format!("cd {dir_part}{first}");
                if dirs.len() == 1 {
                    self.command_input.push(std::path::MAIN_SEPARATOR);
                }
            }
            return;
        }
        let matches: Vec<&str> = COMMANDS
            .iter()
            .copied()
            .filter(|c| c.starts_with(input.trim()))
            .collect();
        if let Some(first) = matches.first() {
            self.command_input = if *first == "cd" {
                "cd ".to_string()
            } else {
                (*first).to_string()
            };
        }
    }
}

fn expand_tilde(input: &str) -> PathBuf {
    let home = env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_default();
    if input == "~" {
        return home;
    }
    if input.len() > 1 && (input.starts_with("~/") || input.starts_with("~\\")) {
        return home.join(&input[2..]);
    }
    PathBuf::from(input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn make_tree(tag: &str) -> PathBuf {
        let base = env::temp_dir().join(format!(
            "dir_walker_app_test_{}_{}",
            tag,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("alpha/inner")).unwrap();
        fs::create_dir_all(base.join("beta")).unwrap();
        fs::write(base.join("alpha/file.txt"), b"hello").unwrap();
        fs::write(base.join("alpha/inner/deep.bin"), vec![0u8; 2048]).unwrap();
        fs::write(base.join("root.txt"), b"0123456789").unwrap();
        base
    }

    fn wait_scan(app: &mut App) {
        let start = Instant::now();
        while app.tree.scanning() && start.elapsed() < Duration::from_secs(5) {
            app.tick();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!app.tree.scanning(), "scan did not finish in time");
        app.tick();
    }

    fn submit(app: &mut App, cmd: &str) {
        app.command_input = cmd.to_string();
        app.mode = Mode::Command;
        app.submit_command();
    }

    fn find(app: &App, name: &str) -> usize {
        app.tree
            .nodes
            .iter()
            .position(|n| n.name == name)
            .unwrap_or_else(|| panic!("node {name} not found"))
    }

    fn selected(app: &App) -> &crate::tree::Node {
        &app.tree.nodes[app.selected_node().unwrap()]
    }

    #[test]
    fn starts_at_target_and_exposes_filesystem_ancestors() {
        let base = make_tree("start");
        let canonical = clean_path(&fs::canonicalize(&base).unwrap());
        let mut app = App::new(Some(base.clone()));
        wait_scan(&mut app);

        // selection starts on the target directory, with ancestors expanded above it
        assert_eq!(clean_path(&selected(&app).path), canonical);
        let root = app.visible[0];
        assert!(app.tree.nodes[root].is_virtual);

        // the target's children are visible and the whole subtree is analyzed
        let start_idx = find(&app, base.file_name().unwrap().to_str().unwrap());
        let stats = app.tree.nodes[start_idx].stats.expect("start stats");
        assert_eq!(stats.size, 5 + 2048 + 10);
        assert_eq!(stats.files, 3);
        assert_eq!(stats.dirs, 3);
        assert!(app.visible.iter().any(|&i| app.tree.nodes[i].name == "alpha"));
        assert!(app.visible.iter().any(|&i| app.tree.nodes[i].name == "root.txt"));

        // parent navigation goes up to the real parent, all the way to This PC
        app.jump_to_parent();
        let parent_name = canonical.parent().unwrap().file_name().unwrap().to_str().unwrap().to_string();
        assert_eq!(selected(&app).name, parent_name);
        app.cd_to("..");
        assert_eq!(
            selected(&app).name,
            canonical.parent().unwrap().parent().unwrap().file_name().unwrap().to_str().unwrap()
        );

        // can move into the drive root and then up to the virtual root
        let drive = if cfg!(windows) {
            format!("{}\\", &canonical.to_string_lossy()[..2])
        } else {
            "/".to_string()
        };
        submit(&mut app, &format!("cd {drive}"));
        assert!(selected(&app).is_dir);
        submit(&mut app, "..");
        assert_eq!(app.visible[0], app.selected_node().unwrap());
        assert!(selected(&app).is_virtual);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn commands_move_around_the_filesystem() {
        let base = make_tree("cmd");
        let mut app = App::new(Some(base.clone()));
        wait_scan(&mut app);
        let start_idx = app.selected_node().unwrap();

        submit(&mut app, "go -d");
        assert!(app.dirs_only);
        submit(&mut app, "go");
        assert!(!app.dirs_only);

        // relative cd from the selected directory
        submit(&mut app, "cd alpha");
        assert_eq!(selected(&app).name, "alpha");
        wait_scan(&mut app);
        assert_eq!(selected(&app).stats.unwrap().files, 2);
        assert!(app.visible.iter().any(|&i| app.tree.nodes[i].name == "file.txt"));

        submit(&mut app, "..");
        assert_eq!(app.selected_node().unwrap(), start_idx);

        // absolute cd by canonical path
        let alpha_abs = fs::canonicalize(base.join("alpha")).unwrap();
        submit(&mut app, &format!("cd {}", alpha_abs.display()));
        assert_eq!(selected(&app).name, "alpha");

        submit(&mut app, "cd does-not-exist");
        assert_eq!(selected(&app).name, "alpha");
        assert!(matches!(app.status.as_ref().map(|s| s.kind), Some(StatusKind::Error)));

        submit(&mut app, "bogus");
        assert!(app.status.as_ref().unwrap().text.contains("Unknown command"));

        submit(&mut app, "help");
        assert!(app.show_help);

        submit(&mut app, "ls");
        wait_scan(&mut app);

        submit(&mut app, "cls");
        assert!(app.status.is_none());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn expansion_scan_and_selection_navigation() {
        let base = make_tree("nav");
        let mut app = App::new(Some(base.clone()));
        wait_scan(&mut app);

        // move to "alpha" in the visible list and collapse/expand it
        let alpha = find(&app, "alpha");
        let pos = app.visible.iter().position(|&i| i == alpha).unwrap();
        app.selected = pos;
        app.list_state.select(Some(pos));
        assert!(!app.tree.nodes[alpha].expanded);
        app.activate_selected();
        assert!(app.tree.nodes[alpha].expanded);
        assert!(app.visible.iter().any(|&i| app.tree.nodes[i].name == "file.txt"));
        app.collapse_or_parent();
        assert!(!app.tree.nodes[alpha].expanded);
        assert!(!app.visible.iter().any(|&i| app.tree.nodes[i].name == "file.txt"));
        app.activate_selected();
        assert!(app.tree.nodes[alpha].expanded);
        assert!(app.tree.nodes[alpha].stats.is_some());
        assert!(app.visible.iter().any(|&i| app.tree.nodes[i].name == "file.txt"));

        // expanding a sibling folder lazily analyzes it too
        let beta = find(&app, "beta");
        let bpos = app.visible.iter().position(|&i| i == beta).unwrap();
        app.selected = bpos;
        app.list_state.select(Some(bpos));
        app.activate_selected();
        wait_scan(&mut app);
        assert_eq!(app.tree.nodes[beta].stats.unwrap().files, 0);

        // dirs-only hides files at every level
        app.toggle_dirs_only();
        assert!(app.visible.iter().all(|&i| app.tree.nodes[i].is_dir));
        app.toggle_dirs_only();

        // expand all / collapse all
        app.toggle_expand_all();
        app.go_top();
        assert_eq!(app.selected, 0);
        assert!(app.tree.nodes[app.selected_node().unwrap()].is_virtual);

        // command history navigation
        submit(&mut app, "go -d");
        submit(&mut app, "go");
        app.enter_command_mode();
        app.history_prev();
        assert_eq!(app.command_input, "go");
        app.history_prev();
        assert_eq!(app.command_input, "go -d");
        app.history_next();
        assert_eq!(app.command_input, "go");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn scan_command_reuses_cache_and_refresh_rescans() {
        let base = make_tree("cachescan");
        let mut app = App::new(Some(base.clone()));
        wait_scan(&mut app);

        let base_name = base.file_name().unwrap().to_string_lossy().to_string();
        let idx = find(&app, &base_name);
        let scanned_at = app.tree.nodes[idx].scanned_at.expect("initial scan timestamp");
        assert_eq!(app.tree.nodes[idx].stats.unwrap().files, 3);

        // `s` / `scan` on an already analyzed folder reuses the cache.
        app.scan_selected();
        assert!(!app.tree.scanning());
        let status = app.status.as_ref().unwrap().text.clone();
        assert!(status.contains("already analyzed on"), "status: {status}");
        assert!(status.contains(&format_date(scanned_at)));

        // `r` / `ls` forces a fresh scan and refreshes the timestamp.
        app.refresh();
        assert!(app.tree.scanning());
        wait_scan(&mut app);
        let new_ts = app.tree.nodes[idx].scanned_at.expect("rescan timestamp");
        assert!(new_ts >= scanned_at);
        assert_eq!(app.tree.nodes[idx].stats.unwrap().files, 3);

        // `scan` still reuses the cache, while the explicit `rescan` command
        // always forces a fresh scan.
        submit(&mut app, "scan");
        assert!(!app.tree.scanning());
        assert!(app
            .status
            .as_ref()
            .unwrap()
            .text
            .contains("already analyzed on"));
        submit(&mut app, "rescan");
        assert!(app.tree.scanning(), "rescan command should start a scan");
        let status = app.status.as_ref().unwrap().text.clone();
        assert!(status.contains("Rescanning"), "status: {status}");
        wait_scan(&mut app);
        assert!(app.tree.nodes[idx].scanned_at.unwrap() >= new_ts);

        let _ = fs::remove_dir_all(&base);
    }
}
