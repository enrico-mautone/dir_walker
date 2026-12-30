use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use ratatui::widgets::ListState;

use crate::tree::{ScanMessage, Tree};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Command,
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
}

const COMMANDS: [&str; 9] = ["cd", "..", "go", "go -d", "ls", "cls", "help", "exit", "quit"];

impl App {
    pub fn new(start: Option<PathBuf>) -> App {
        let root = start
            .or_else(|| env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let (tree, rx) = Tree::new(root);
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
        };
        app.recompute_visible(None);
        app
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
            self.tree.toggle_expanded(idx);
            self.recompute_visible(Some(idx));
        } else {
            let name = node.name.clone();
            self.toast(StatusKind::Info, format!("{name} is a file — press Enter on a folder to expand it"));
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
        if idx == 0 {
            self.toast(StatusKind::Info, "Already at the top of the tree");
            return;
        }
        let depth = self.tree.nodes[idx].depth;
        let target_depth = depth - 1;
        // Walk the visible list backwards to the nearest node one level up.
        let mut target = None;
        for i in (0..self.selected).rev() {
            let n = &self.tree.nodes[self.visible[i]];
            if n.depth == target_depth {
                target = Some(self.visible[i]);
                break;
            }
        }
        if let Some(t) = target {
            self.recompute_visible(Some(t));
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
        let any_collapsed = self.tree.nodes.iter().skip(1).any(|n| n.is_dir && n.expanded);
        let keep = self.selected_node();
        if any_collapsed {
            self.tree.collapse_all();
            self.toast(StatusKind::Info, "Collapsed all folders");
        } else {
            self.tree.expand_all_loaded();
            self.toast(StatusKind::Info, "Expanded all loaded folders");
        }
        self.recompute_visible(keep);
    }

    pub fn refresh(&mut self) {
        self.rx = self.tree.refresh();
        self.recompute_visible(None);
        self.toast(StatusKind::Info, "Rescanning current directory…");
    }

    fn open_root(&mut self, path: &Path, ok_message: String) {
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        self.rx = self.tree.set_root(canonical);
        self.selected = 0;
        self.recompute_visible(None);
        self.list_state.select(Some(0));
        self.toast(StatusKind::Success, ok_message);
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
            self.cd_parent();
        } else if let Some(rest) = trimmed.strip_prefix("cd ").or_else(|| trimmed.strip_prefix("CD ")) {
            self.cd_to(rest.trim());
        } else if lower == "cd" {
            self.toast(StatusKind::Error, "Usage: cd <path>");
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
            self.tree.collapse_all();
            self.recompute_visible(Some(0));
            self.selected = 0;
            self.list_state.select(Some(0));
            self.status = None;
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

    fn cd_parent(&mut self) {
        match self.tree.root.parent() {
            Some(parent) if parent != self.tree.root => {
                let parent = parent.to_path_buf();
                let name = parent
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| parent.to_string_lossy().to_string());
                self.open_root(&parent, format!("Changed directory to {name}"));
            }
            _ => self.toast(StatusKind::Error, "Already at the filesystem root"),
        }
    }

    fn cd_to(&mut self, input: &str) {
        if input.is_empty() {
            self.toast(StatusKind::Error, "Usage: cd <path>");
            return;
        }
        let unquoted = input.trim_matches('"').trim_matches('\'');
        let expanded = expand_tilde(unquoted);
        let candidate = if expanded.is_absolute() {
            expanded
        } else {
            self.tree.root.join(expanded)
        };
        match fs::canonicalize(&candidate) {
            Ok(p) if p.is_dir() => {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| p.to_string_lossy().to_string());
                self.open_root(&p, format!("Changed directory to {name}"));
            }
            Ok(_) => self.toast(
                StatusKind::Error,
                format!("'{input}' is not a directory"),
            ),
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
                self.tree.root.clone()
            } else {
                let exp = expand_tilde(dir_part);
                if exp.is_absolute() {
                    exp
                } else {
                    self.tree.root.join(exp)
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
            self.command_input = if *first == "cd" { "cd ".to_string() } else { (*first).to_string() };
        }
    }
}

fn expand_tilde(input: &str) -> PathBuf {
    if input == "~" || input.starts_with("~/") || input.starts_with("~\\") {
        let home = env::var_os("USERPROFILE")
            .or_else(|| env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_default();
        if input.len() <= 1 {
            return home;
        }
        return home.join(&input[2..]);
    }
    PathBuf::from(input)
}

impl App {
    pub fn current_dir(&self) -> &Path {
        &self.tree.root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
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
        while app.tree.scanning && start.elapsed() < Duration::from_secs(5) {
            app.tick();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!app.tree.scanning, "scan did not finish in time");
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

    #[test]
    fn scans_sizes_and_navigation() {
        let base = make_tree("scan");
        let mut app = App::new(Some(base.clone()));
        wait_scan(&mut app);

        let stats = app.tree.root_stats().expect("root stats");
        assert_eq!(stats.size, 5 + 2048 + 10);
        assert_eq!(stats.files, 3);
        assert_eq!(stats.dirs, 3);

        // root + alpha + beta + root.txt (folders first)
        let names: Vec<String> = app
            .visible
            .iter()
            .map(|&i| app.tree.nodes[i].name.clone())
            .collect();
        assert_eq!(names, vec!["dir_walker_app_test_scan_".to_string() + &std::process::id().to_string(), "alpha".into(), "beta".into(), "root.txt".into()]);

        // expand alpha -> children appear and size is propagated
        let alpha = find(&app, "alpha");
        app.tree.set_expanded(alpha, true);
        app.recompute_visible(Some(alpha));
        assert_eq!(app.tree.nodes[alpha].size, Some(5 + 2048));
        assert!(app.visible.iter().any(|&i| app.tree.nodes[i].name == "file.txt"));
        assert!(app.visible.iter().any(|&i| app.tree.nodes[i].name == "inner"));

        // dirs-only hides files
        app.toggle_dirs_only();
        assert!(app.visible.iter().all(|&i| app.tree.nodes[i].is_dir));
        app.toggle_dirs_only();
        assert!(app.visible.iter().any(|&i| app.tree.nodes[i].name == "root.txt"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn commands_work() {
        let base = make_tree("cmd");
        let mut app = App::new(Some(base.clone()));
        wait_scan(&mut app);
        let root = app.tree.root.clone();

        submit(&mut app, "go -d");
        assert!(app.dirs_only);
        submit(&mut app, "go");
        assert!(!app.dirs_only);

        submit(&mut app, "cd alpha");
        assert_eq!(app.tree.root, fs::canonicalize(base.join("alpha")).unwrap());
        assert!(matches!(app.status.as_ref().map(|s| s.kind), Some(StatusKind::Success)));
        wait_scan(&mut app);
        assert_eq!(app.tree.root_stats().unwrap().files, 2);

        submit(&mut app, "..");
        assert_eq!(app.tree.root, root);

        submit(&mut app, "cd does-not-exist");
        assert_eq!(app.tree.root, root);
        assert!(matches!(app.status.as_ref().map(|s| s.kind), Some(StatusKind::Error)));

        submit(&mut app, "bogus");
        assert!(app.status.as_ref().unwrap().text.contains("Unknown command"));

        submit(&mut app, "help");
        assert!(app.show_help);

        submit(&mut app, "ls");
        wait_scan(&mut app);

        submit(&mut app, "cls");
        assert!(app.status.is_none());
        assert_eq!(app.selected, 0);

        assert_eq!(app.history.len(), 9);
        assert!(!app.should_quit);
        submit(&mut app, "exit");
        assert!(app.should_quit);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn selection_navigation_and_history() {
        let base = make_tree("nav");
        let mut app = App::new(Some(base.clone()));
        wait_scan(&mut app);

        app.move_selection(1);
        assert_eq!(app.selected, 1);
        assert_eq!(app.tree.nodes[app.selected_node().unwrap()].name, "alpha");

        // Enter expands the folder; children insert right below it
        app.activate_selected();
        let alpha = find(&app, "alpha");
        assert!(app.tree.nodes[alpha].expanded);
        app.collapse_or_parent();
        assert!(!app.tree.nodes[alpha].expanded);
        // collapsing a closed file jumps to its parent folder
        app.move_selection(5);
        let selected_idx = app.selected_node().unwrap();
        if app.tree.nodes[selected_idx].name == "beta" {
            app.collapse_or_parent();
            assert_eq!(app.tree.nodes[app.selected_node().unwrap()].depth, 0);
        }

        app.go_top();
        assert_eq!(app.selected, 0);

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
}
