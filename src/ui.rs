use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Borders, Clear, List, ListItem, Paragraph, Wrap};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

use crate::app::{App, Mode, StatusKind};
use crate::format::{clean_path, detailed_size, format_time, human_size, truncate};
use crate::tree::{Node, Tree};

const BG_PANEL: Color = Color::Rgb(15, 23, 42);
const BORDER: Color = Color::Rgb(51, 65, 85);
const BORDER_ACCENT: Color = Color::Rgb(56, 189, 248);
const ACCENT: Color = Color::Rgb(94, 234, 212);
const MUTED: Color = Color::Rgb(100, 116, 139);
const TEXT: Color = Color::Rgb(226, 232, 240);
const DIM_TEXT: Color = Color::Rgb(148, 163, 184);
const DIR_COLOR: Color = Color::Rgb(192, 132, 252);
const FILE_COLOR: Color = Color::Rgb(134, 239, 172);
const LINK_COLOR: Color = Color::Rgb(103, 232, 249);
const SUCCESS: Color = Color::Rgb(74, 222, 128);
const ERROR: Color = Color::Rgb(248, 113, 113);
const SELECT_BG: Color = Color::Rgb(30, 41, 59);
const WARN: Color = Color::Rgb(251, 191, 36);

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn render(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    let bottom_height = if app.mode == Mode::Command { 3 } else { 3 };
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),
            Constraint::Min(3),
            Constraint::Length(bottom_height),
        ])
        .split(area);

    render_header(frame, app, chunks[0]);

    let body = chunks[1];
    let show_details = body.width >= 96 && body.height >= 10;
    if show_details {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(64), Constraint::Percentage(36)])
            .split(body);
        render_tree(frame, app, cols[0]);
        render_details(frame, app, cols[1]);
    } else {
        render_tree(frame, app, body);
    }

    if app.mode == Mode::Command {
        render_command_bar(frame, app, chunks[2]);
    } else {
        render_footer(frame, chunks[2]);
    }

    if app.show_help {
        render_help(frame, area);
    }
}

fn panel_block(title: Vec<Span<'static>>, border: Color) -> Block<'static> {
    Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border))
        .style(Style::default().bg(BG_PANEL))
        .title(Line::from(title))
}

fn render_header(frame: &mut Frame, app: &App, area: Rect) {
    let (root_display, is_virtual) = match app.selected_node() {
        Some(idx) => {
            let n = &app.tree.nodes[idx];
            if n.is_virtual {
                (n.name.clone(), true)
            } else {
                (clean_path(&n.path).display().to_string(), false)
            }
        }
        None => (String::new(), true),
    };
    let title = vec![
        Span::styled(" ◆ ", Style::default().fg(ACCENT)),
        Span::styled(
            "DIR WALKER",
            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
        ),
        Span::styled("  v2.0", Style::default().fg(MUTED)),
    ];
    let block = panel_block(title, BORDER);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(1)])
        .split(inner);

    // Right side status: scanning progress or stats of the selected node.
    let spinner_idx = app.spinner % SPINNER.len();
    let selected = app.selected_node().map(|i| &app.tree.nodes[i]);
    let right_spans: Vec<Span> = if app.tree.scanning() {
        let p = app.tree.scan_totals();
        vec![
            Span::styled(
                format!("{} analyzing ", SPINNER[spinner_idx]),
                Style::default().fg(WARN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{} files · {} ", p.files, human_size(p.size)),
                Style::default().fg(DIM_TEXT),
            ),
        ]
    } else if let Some(node) = selected {
        if let Some(stats) = node.stats {
            vec![
                Span::styled(
                    format!("{} folders", stats.dirs),
                    Style::default().fg(DIR_COLOR),
                ),
                Span::styled("  ·  ", Style::default().fg(MUTED)),
                Span::styled(
                    format!("{} files", stats.files),
                    Style::default().fg(FILE_COLOR),
                ),
                Span::styled("  ·  ", Style::default().fg(MUTED)),
                Span::styled(
                    human_size(stats.size),
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
            ]
        } else if node.is_virtual {
            vec![Span::styled(
                format!("{} drives ", node.children.len()),
                Style::default().fg(ACCENT),
            )]
        } else if node.is_dir {
            vec![Span::styled(
                "size — · press s to analyze ",
                Style::default().fg(MUTED),
            )]
        } else {
            vec![Span::styled(
                format!("{} ", human_size(node.size.unwrap_or(0))),
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            )]
        }
    } else {
        vec![Span::styled("ready ", Style::default().fg(MUTED))]
    };
    let right_width: usize = right_spans
        .iter()
        .map(|s| UnicodeWidthStr::width(s.content.as_ref()))
        .sum::<usize>()
        .saturating_add(1);

    let top_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Min(10),
            Constraint::Length(right_width.min(inner.width as usize) as u16),
        ])
        .split(rows[0]);

    let max_path = top_cols[0].width.saturating_sub(4) as usize;
    let path_line = Line::from(vec![
        Span::styled(" ", Style::default().fg(ACCENT)),
        Span::styled(if is_virtual { "◆ " } else { "▸ " }, Style::default().fg(ACCENT)),
        Span::styled(
            truncate(&root_display, max_path),
            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
        ),
    ]);
    frame.render_widget(Paragraph::new(path_line), top_cols[0]);

    let right_line = Line::from(right_spans).alignment(ratatui::layout::Alignment::Right);
    frame.render_widget(Paragraph::new(right_line), top_cols[1]);

    // Second row: status message or default hints.
    let status_line: Line = match &app.status {
        Some(st) => {
            let color = match st.kind {
                StatusKind::Info => ACCENT,
                StatusKind::Success => SUCCESS,
                StatusKind::Error => ERROR,
            };
            let icon = match st.kind {
                StatusKind::Info => "● ",
                StatusKind::Success => "✔ ",
                StatusKind::Error => "✖ ",
            };
            let max = inner.width.saturating_sub(3) as usize;
            Line::from(vec![
                Span::styled(" ", Style::default()),
                Span::styled(icon, Style::default().fg(color).add_modifier(Modifier::BOLD)),
                Span::styled(
                    truncate(&st.text, max),
                    Style::default().fg(color),
                ),
            ])
        }
        None => Line::from(vec![
            Span::styled(" ", Style::default()),
            Span::styled(
                "Enter expand · ← up · s analyze · : for cd/.. commands · ? all shortcuts",
                Style::default().fg(MUTED),
            ),
        ]),
    };
    frame.render_widget(Paragraph::new(status_line), rows[1]);
}

fn prefix_for(tree: &Tree, idx: usize) -> String {
    let node = &tree.nodes[idx];
    if node.depth == 0 {
        return String::new();
    }
    let mut parts: Vec<&str> = Vec::new();
    let mut cur = idx;
    while let Some(p) = tree.nodes[cur].parent {
        if p == 0 {
            break;
        }
        let is_last = tree.nodes[p].children.last().copied() == Some(cur);
        parts.push(if is_last { "   " } else { "│  " });
        cur = p;
    }
    parts.reverse();
    let mut s = parts.concat();
    let is_last_self = node
        .parent
        .map(|p| tree.nodes[p].children.last().copied() == Some(idx))
        .unwrap_or(true);
    s.push_str(if is_last_self { "└─ " } else { "├─ " });
    s
}

fn node_row(app: &App, idx: usize, content_width: usize) -> Line<'static> {
    let node = &app.tree.nodes[idx];
    let prefix = prefix_for(&app.tree, idx);

    let (icon, icon_color, name_color, bold) = if node.depth == 0 {
        ("◆ ", ACCENT, TEXT, true)
    } else if node.is_symlink {
        ("↗ ", LINK_COLOR, LINK_COLOR, false)
    } else if node.is_dir {
        (
            if node.expanded { "▾ " } else { "▸ " },
            DIR_COLOR,
            DIR_COLOR,
            true,
        )
    } else {
        ("• ", MUTED, FILE_COLOR, false)
    };

    let size_text = if let Some(size) = node.size {
        human_size(size)
    } else if node.is_dir && app.tree.scanning() {
        "…".to_string()
    } else if node.is_dir {
        "—".to_string()
    } else {
        String::new()
    };
    let size_color = if node.size.is_some() { DIM_TEXT } else { MUTED };

    let raw_name = if node.depth == 0 {
        node.name.clone()
    } else if node.is_dir {
        if node.name.ends_with(['\\', '/']) {
            node.name.clone()
        } else {
            format!("{}/", node.name)
        }
    } else {
        node.name.clone()
    };

    let prefix_w = UnicodeWidthStr::width(prefix.as_str());
    let size_w = UnicodeWidthStr::width(size_text.as_str());
    let fixed = prefix_w + 2; // icon glyph + space
    let max_name = content_width
        .saturating_sub(fixed + size_w + 2)
        .max(4);
    let name = truncate(&raw_name, max_name);
    let name_w = UnicodeWidthStr::width(name.as_str());
    let gap = content_width
        .saturating_sub(fixed + name_w + size_w)
        .max(1);

    let mut name_style = Style::default().fg(name_color);
    if bold {
        name_style = name_style.add_modifier(Modifier::BOLD);
    }

    let spans = vec![
        Span::styled(prefix, Style::default().fg(MUTED)),
        Span::styled(icon, Style::default().fg(icon_color)),
        Span::styled(name, name_style),
        Span::raw(" ".repeat(gap)),
        Span::styled(size_text, Style::default().fg(size_color)),
    ];
    Line::from(spans)
}

fn render_tree(frame: &mut Frame, app: &mut App, area: Rect) {
    let mut title = vec![
        Span::styled(" Tree ", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
    ];
    if app.dirs_only {
        title.push(Span::styled("· dirs only ", Style::default().fg(WARN)));
    }
    let block = panel_block(title, BORDER_ACCENT);
    let inner = block.inner(area);

    let content_width = inner.width.saturating_sub(2) as usize;
    app.page_height = inner.height.max(1) as usize;

    let items: Vec<ListItem> = app
        .visible
        .iter()
        .map(|&idx| ListItem::new(node_row(app, idx, content_width)))
        .collect();

    let list = List::new(items)
        .highlight_symbol("▌ ")
        .highlight_style(
            Style::default()
                .bg(SELECT_BG)
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        );
    frame.render_widget(block, area);
    frame.render_stateful_widget(list, inner, &mut app.list_state);
}

fn kv_line<'a>(key: &'a str, value: String, value_color: Color) -> Line<'a> {
    Line::from(vec![
        Span::styled(format!(" {:<10}", key), Style::default().fg(MUTED)),
        Span::styled(value, Style::default().fg(value_color)),
    ])
}

fn render_details(frame: &mut Frame, app: &App, area: Rect) {
    let block = panel_block(
        vec![Span::styled(
            " Details ",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )],
        BORDER,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let Some(idx) = app.selected_node() else { return };
    let node: &Node = &app.tree.nodes[idx];
    let width = inner.width.saturating_sub(2) as usize;
    let scanning = app.tree.scanning();

    let mut lines: Vec<Line> = Vec::new();
    lines.push(Line::from(vec![
        Span::styled(" ", Style::default()),
        Span::styled(
            truncate(&node.name, width),
            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
        ),
    ]));

    if node.is_virtual {
        lines.push(Line::from(vec![
            Span::styled(" ", Style::default()),
            Span::styled("Filesystem root", Style::default().fg(ACCENT)),
        ]));
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            Span::styled(" Drives     ", Style::default().fg(MUTED)),
            Span::styled(node.children.len().to_string(), Style::default().fg(TEXT)),
        ]));
        let names: Vec<String> = node
            .children
            .iter()
            .map(|&c| app.tree.nodes[c].name.clone())
            .collect();
        lines.push(Line::from(vec![
            Span::styled(" ", Style::default()),
            Span::styled(truncate(&names.join(" · "), width), Style::default().fg(DIM_TEXT)),
        ]));
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            Span::styled(" ", Style::default()),
            Span::styled("Select a drive and press Enter to browse it.", Style::default().fg(MUTED)),
        ]));
        lines.push(Line::from(vec![
            Span::styled(" ", Style::default()),
            Span::styled("Use : then cd <path> or .. to jump anywhere.", Style::default().fg(MUTED)),
        ]));
    } else {
        let kind = if node.is_symlink {
            "Symbolic link"
        } else if node.is_dir {
            "Directory"
        } else {
            "File"
        };
        let kind_color = if node.is_dir { DIR_COLOR } else { FILE_COLOR };
        lines.push(Line::from(vec![
            Span::styled(" ", Style::default()),
            Span::styled(kind, Style::default().fg(kind_color)),
        ]));
        lines.push(Line::from(""));

        let full_path = clean_path(&node.path).display().to_string();
        lines.push(Line::from(vec![
            Span::styled(" Path       ", Style::default().fg(MUTED)),
            Span::styled(
                truncate(&full_path, width.saturating_sub(12)),
                Style::default().fg(TEXT),
            ),
        ]));
        let size_value = match node.size {
            Some(s) => (human_size(s), ACCENT),
            None if node.is_dir && scanning => ("analyzing…".to_string(), WARN),
            None if node.is_dir => ("— press s to analyze".to_string(), MUTED),
            None => ("—".to_string(), MUTED),
        };
        lines.push(Line::from(vec![
            Span::styled(" Size       ", Style::default().fg(MUTED)),
            Span::styled(
                size_value.0,
                Style::default().fg(size_value.1).add_modifier(Modifier::BOLD),
            ),
        ]));
        if let Some(s) = node.size {
            if s > 0 {
                lines.push(Line::from(vec![
                    Span::styled(" ", Style::default()),
                    Span::styled(
                        truncate(&detailed_size(s), width),
                        Style::default().fg(DIM_TEXT),
                    ),
                ]));
            }
        }
        lines.push(kv_line("Modified", format_time(node.modified), TEXT));
        if node.is_dir {
            let contents = match node.stats {
                Some(st) => format!("{} folders · {} files", st.dirs, st.files),
                None if scanning => "analyzing…".to_string(),
                None => "—".to_string(),
            };
            lines.push(kv_line("Contains", contents, TEXT));
        }
        lines.push(kv_line(
            "Access",
            if node.readonly {
                "Read-only".to_string()
            } else {
                "Read & write".to_string()
            },
            if node.readonly { WARN } else { SUCCESS },
        ));
        lines.push(kv_line("Depth", node.depth.to_string(), TEXT));
        if node.is_symlink {
            lines.push(kv_line("Note", "Symlinks are not followed".to_string(), WARN));
        }
    }

    if scanning {
        let p = app.tree.scan_totals();
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            Span::styled(" Analyzing ", Style::default().fg(WARN)),
            Span::styled(
                format!("{} files · {}", p.files, human_size(p.size)),
                Style::default().fg(DIM_TEXT),
            ),
        ]));
    }

    let paragraph = Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false });
    frame.render_widget(paragraph, inner);
}

fn render_command_bar(frame: &mut Frame, app: &App, area: Rect) {
    let title = vec![
        Span::styled(" ❯ Command ", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        Span::styled("· Tab complete · ↑↓ history · Esc cancel ", Style::default().fg(MUTED)),
    ];
    let block = panel_block(title, BORDER_ACCENT);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let input_width = UnicodeWidthStr::width(app.command_input.as_str());
    let max_w = inner.width.saturating_sub(3) as usize;
    let shown = if input_width > max_w {
        let skip = app.command_input.chars().count().saturating_sub(max_w.saturating_sub(1));
        format!("…{}", app.command_input.chars().skip(skip).collect::<String>())
    } else {
        app.command_input.clone()
    };
    let line = Line::from(vec![
        Span::styled(" ❯ ", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        Span::styled(shown.clone(), Style::default().fg(TEXT)),
    ]);
    let para = Paragraph::new(line);
    frame.render_widget(para, inner);

    let shown_w = UnicodeWidthStr::width(shown.as_str());
    let cursor_x = (inner.x as usize + 3 + shown_w)
        .min(inner.x as usize + inner.width.saturating_sub(1) as usize) as u16;
    let cursor_y = inner.y;
    frame.set_cursor_position((cursor_x, cursor_y));
}

fn render_footer(frame: &mut Frame, area: Rect) {
    let hints: Vec<(&str, &str)> = vec![
        ("↑↓", "Move"),
        ("⏎", "Open"),
        ("←", "Up"),
        ("d", "Dirs"),
        ("a", "Expand"),
        ("s", "Analyze"),
        ("r", "Reload"),
        (":", "Cmd"),
        ("?", "Help"),
        ("q", "Quit"),
    ];
    let mut spans: Vec<Span> = vec![Span::styled(" ", Style::default())];
    for (i, (key, label)) in hints.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled("  ·  ", Style::default().fg(MUTED)));
        }
        spans.push(Span::styled(
            (*key).to_string(),
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(format!(" {label}"), Style::default().fg(DIM_TEXT)));
    }
    let block = Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER))
        .style(Style::default().bg(BG_PANEL));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    frame.render_widget(Paragraph::new(Line::from(spans)), inner);
}

fn render_help(frame: &mut Frame, area: Rect) {
    let key = |k: &'static str| Span::styled(format!(" {k:<18}"), Style::default().fg(ACCENT).add_modifier(Modifier::BOLD));
    let desc = |d: &'static str| Span::styled(d, Style::default().fg(TEXT));
    let head = |h: &'static str| Line::from(Span::styled(format!(" {h}"), Style::default().fg(WARN).add_modifier(Modifier::BOLD)));

    let lines = vec![
        head("NAVIGATION"),
        Line::from(vec![key("↑ / ↓ / j / k"), desc("Move the selection")]),
        Line::from(vec![key("Enter / Space"), desc("Expand or collapse a folder")]),
        Line::from(vec![key("→ / l"), desc("Expand, or jump to the first child")]),
        Line::from(vec![key("← / h / ⌫"), desc("Collapse, or go to the parent folder (up to This PC)")]),
        Line::from(vec![key("g / G"), desc("Jump to first / last item")]),
        Line::from(vec![key("PgUp / PgDn"), desc("Scroll one page")]),
        Line::from(vec![key("d"), desc("Toggle directories-only mode")]),
        Line::from(vec![key("a"), desc("Expand or collapse loaded folders")]),
        Line::from(vec![key("s"), desc("Analyze folder sizes in the background")]),
        Line::from(vec![key("r"), desc("Reload and re-analyze the selected folder")]),
        Line::from(""),
        head("COMMANDS  (press : to open the command bar)"),
        Line::from(vec![key("cd <path>"), desc("Jump anywhere: absolute, relative, ~, Tab completes")]),
        Line::from(vec![key(".."), desc("Go up to the parent folder (cd .. works too)")]),
        Line::from(vec![key("go / go -d"), desc("Show the full tree / directories only")]),
        Line::from(vec![key("scan"), desc("Analyze the selected folder")]),
        Line::from(vec![key("ls"), desc("Reload the selected folder")]),
        Line::from(vec![key("cls"), desc("Clear messages and collapse folders")]),
        Line::from(vec![key("help"), desc("Open this help")]),
        Line::from(vec![key("exit / quit"), desc("Leave dir_walker (or just press q)")]),
    ];

    let popup_w = (area.width.saturating_mul(78) / 100)
        .max(area.width.min(60))
        .min(area.width);
    let popup_h = (lines.len() as u16 + 2).min(area.height);
    let popup = Rect {
        x: area.x + (area.width.saturating_sub(popup_w)) / 2,
        y: area.y + (area.height.saturating_sub(popup_h)) / 2,
        width: popup_w,
        height: popup_h,
    };
    frame.render_widget(Clear, popup);

    let block = Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_ACCENT))
        .style(Style::default().bg(Color::Rgb(17, 24, 39)))
        .title(Line::from(vec![
            Span::styled(" ? ", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
            Span::styled("Shortcuts", Style::default().fg(TEXT).add_modifier(Modifier::BOLD)),
            Span::styled("  ·  press any key to close ", Style::default().fg(MUTED)),
        ]));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    frame.render_widget(
        Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false }),
        inner,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    fn make_tree(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!(
            "dir_walker_ui_test_{}_{}",
            tag,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("projects/website")).unwrap();
        fs::write(base.join("projects/website/index.html"), b"<!doctype html>").unwrap();
        fs::write(base.join("notes.md"), b"# notes\n").unwrap();
        base
    }

    fn render_text(app: &mut App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render(f, app)).unwrap();
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    fn wait_scan(app: &mut App) {
        let start = Instant::now();
        while app.tree.scanning() && start.elapsed() < Duration::from_secs(5) {
            app.tick();
            std::thread::sleep(Duration::from_millis(10));
        }
        app.tick();
    }

    #[test]
    fn renders_wide_and_narrow_layouts() {
        let base = make_tree("wide");
        let mut app = App::new(Some(base.clone()));
        wait_scan(&mut app);

        let wide = render_text(&mut app, 120, 32);
        assert!(wide.contains("DIR WALKER"));
        assert!(wide.contains("projects/"));
        assert!(wide.contains("notes.md"));
        assert!(wide.contains("Details"));
        assert!(wide.contains("Cmd"));
        assert!(wide.contains("15 B"));
        // the selected starting folder sits near the top with its children visible
        let base_name = base.file_name().unwrap().to_string_lossy().to_string();
        assert!(wide.contains(&base_name));

        // narrow terminal: details pane hidden, still renders cleanly
        let narrow = render_text(&mut app, 60, 18);
        assert!(narrow.contains("DIR WALKER"));
        assert!(!narrow.contains("Details"));
        assert!(narrow.contains("projects/"));

        // tiny terminal: must not panic
        let _ = render_text(&mut app, 20, 8);
        let _ = render_text(&mut app, 4, 3);

        // help overlay
        app.show_help = true;
        let help = render_text(&mut app, 120, 32);
        assert!(help.contains("NAVIGATION"));
        app.show_help = false;

        // command bar
        app.enter_command_mode();
        app.command_input = "cd pro".to_string();
        let cmd = render_text(&mut app, 100, 24);
        assert!(cmd.contains("Command"));
        assert!(cmd.contains("cd pro"));

        let _ = fs::remove_dir_all(&base);
    }
}
