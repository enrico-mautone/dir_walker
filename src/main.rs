mod app;
mod format;
mod tree;
mod ui;

use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::time::Duration;

use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::execute;

use app::{App, Focus, Mode};

const USAGE: &str = "\
dir_walker 2.0 — premium terminal directory explorer & analyzer

The tree is rooted at the filesystem root (This PC / drives on Windows, / elsewhere)
and opens expanded on PATH, so you can move freely across the whole filesystem.

USAGE:
    dir_walker [PATH]

ARGS:
    <PATH>    Starting directory (defaults to the current working directory)

OPTIONS:
    -h, --help       Show this help
    -V, --version    Show version

INTERACTIVE KEYS:
    ↑/↓, j/k           Move selection
    Enter / Space      Expand or collapse a folder
    → / l              Expand, or jump into the first child
    ← / h / Backspace  Collapse, or go to the parent folder (up to This PC)
    d                  Toggle directories-only mode (like `go -d`)
    a                  Expand / collapse loaded folders
    s                  Analyze folder sizes (saved scans are reused)
    r / F5             Rescan the selected folder (fresh scan, ignores the cache)
    Tab                Focus the allocation map shown in the details panel
    Arrows (in map)    Select a block (folder or file) in the map
    Enter (in map)     Open the selected folder inside the map
    Esc / Tab (in map) Return focus to the tree
    Mouse              Click an allocation block to select it in the tree
    :                  Command bar: cd <path>, .., go [-d], ls, cls, scan, rescan, help, exit
    ?                  Show the full shortcut list
    q                  Quit
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut start: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return;
            }
            "-V" | "--version" => {
                println!("dir_walker {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            other => {
                if start.is_some() {
                    eprintln!("Unexpected argument: {other}\n\n{USAGE}");
                    std::process::exit(2);
                }
                start = Some(PathBuf::from(other));
            }
        }
        i += 1;
    }

    if let Some(path) = &start {
        let resolved = if path.is_absolute() {
            path.clone()
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(path)
        };
        match std::fs::canonicalize(&resolved) {
            Ok(p) if p.is_dir() => start = Some(p),
            Ok(_) => {
                eprintln!("Error: '{}' is not a directory", path.display());
                std::process::exit(1);
            }
            Err(_) => {
                eprintln!("Error: '{}' is not a valid directory", path.display());
                std::process::exit(1);
            }
        }
    }

    if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        eprintln!("Error: dir_walker needs an interactive terminal (TTY).");
        std::process::exit(1);
    }

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), DisableMouseCapture, LeaveAlternateScreen);
        default_hook(info);
    }));

    let mut terminal = match setup_terminal() {
        Ok(t) => t,
        Err(err) => {
            eprintln!("Error: unable to initialize the terminal: {err}");
            std::process::exit(1);
        }
    };
    let mut app = App::new(start);
    let result = run(&mut terminal, &mut app);
    let _ = execute!(io::stdout(), DisableMouseCapture, LeaveAlternateScreen);
    let _ = disable_raw_mode();
    let _ = terminal.show_cursor();

    if let Err(err) = result {
        eprintln!("dir_walker terminated with an error: {err}");
        std::process::exit(1);
    }
}

fn setup_terminal() -> io::Result<ratatui::DefaultTerminal> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = ratatui::backend::CrosstermBackend::new(stdout);
    ratatui::Terminal::new(backend)
}

fn handle_mouse(app: &mut App, mouse: MouseEvent) {
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            app.handle_map_click(mouse.column, mouse.row);
        }
        MouseEventKind::ScrollUp => app.move_selection(-3),
        MouseEventKind::ScrollDown => app.move_selection(3),
        _ => {}
    }
}

fn run(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
) -> io::Result<()> {
    loop {
        app.tick();
        terminal.draw(|frame| ui::render(frame, app))?;

        if event::poll(Duration::from_millis(80))? {
            match event::read()? {
                Event::Key(key) => {
                    if key.kind == KeyEventKind::Press {
                        handle_key(app, key);
                    }
                }
                Event::Mouse(mouse) => handle_mouse(app, mouse),
                _ => {}
            }
        }
        if app.should_quit {
            break;
        }
    }
    Ok(())
}

fn handle_key(app: &mut App, key: KeyEvent) {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.should_quit = true;
        return;
    }

    match app.mode {
        Mode::Command => handle_command_key(app, key),
        Mode::Normal => handle_normal_key(app, key),
    }
}

fn handle_command_key(app: &mut App, key: KeyEvent) {
    match key.code {
        KeyCode::Enter => app.submit_command(),
        KeyCode::Esc => app.cancel_command_mode(),
        KeyCode::Backspace => {
            app.command_input.pop();
        }
        KeyCode::Up => app.history_prev(),
        KeyCode::Down => app.history_next(),
        KeyCode::Tab => app.complete_command(),
        KeyCode::Char(c) => {
            if !key.modifiers.contains(KeyModifiers::CONTROL) {
                app.command_input.push(c);
            }
        }
        _ => {}
    }
}

fn handle_normal_key(app: &mut App, key: KeyEvent) {
    if app.show_help {
        app.show_help = false;
        return;
    }
    if app.focus == Focus::Map {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => app.map_move(0, -1),
            KeyCode::Down | KeyCode::Char('j') => app.map_move(0, 1),
            KeyCode::Left | KeyCode::Char('h') => app.map_move(-1, 0),
            KeyCode::Right | KeyCode::Char('l') => app.map_move(1, 0),
            KeyCode::Enter | KeyCode::Char(' ') => app.map_enter(),
            KeyCode::Esc | KeyCode::Tab | KeyCode::BackTab => app.exit_map_focus(false),
            KeyCode::Char('q') => app.should_quit = true,
            KeyCode::Char('r') | KeyCode::F(5) => app.refresh(),
            KeyCode::Char('?') => app.show_help = true,
            KeyCode::Char(':') | KeyCode::Char('/') => {
                app.exit_map_focus(true);
                app.enter_command_mode();
            }
            _ => {}
        }
        return;
    }
    match key.code {
        KeyCode::Char('q') => app.should_quit = true,
        KeyCode::Char(':') | KeyCode::Char('/') => app.enter_command_mode(),
        KeyCode::Char('?') => app.show_help = true,
        KeyCode::Tab => app.toggle_focus(),
        KeyCode::Up | KeyCode::Char('k') => app.move_selection(-1),
        KeyCode::Down | KeyCode::Char('j') => app.move_selection(1),
        KeyCode::PageUp => app.page(false),
        KeyCode::PageDown => app.page(true),
        KeyCode::Home | KeyCode::Char('g') => app.go_top(),
        KeyCode::End | KeyCode::Char('G') => app.go_bottom(),
        KeyCode::Enter | KeyCode::Char(' ') => app.activate_selected(),
        KeyCode::Right | KeyCode::Char('l') => app.expand_or_descend(),
        KeyCode::Left | KeyCode::Char('h') | KeyCode::Backspace => app.collapse_or_parent(),
        KeyCode::Char('d') => app.toggle_dirs_only(),
        KeyCode::Char('a') => app.toggle_expand_all(),
        KeyCode::Char('s') => app.scan_selected(),
        KeyCode::Char('r') | KeyCode::F(5) => app.refresh(),
        KeyCode::Esc => {
            app.status = None;
        }
        _ => {}
    }
}
