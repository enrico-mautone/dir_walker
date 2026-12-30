use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Borders, Clear, List, ListItem, Paragraph, Wrap};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

use crate::app::{App, Focus, MapHit, Mode, StatusKind};
use crate::format::{clean_path, detailed_size, format_date, format_time, human_size, truncate};
use crate::tree::{Node, ScanState, Tree};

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

// Allocation treemap palette (WinDirStat-inspired).
const MAP_SELECT: Color = Color::Rgb(250, 204, 21);
const MAP_DIRS: [Color; 4] = [
    Color::Rgb(30, 64, 175),
    Color::Rgb(37, 99, 235),
    Color::Rgb(29, 78, 216),
    Color::Rgb(49, 46, 129),
];
const MAP_CODE: Color = Color::Rgb(21, 128, 61);
const MAP_DOCS: Color = Color::Rgb(14, 116, 144);
const MAP_MEDIA: Color = Color::Rgb(180, 83, 9);
const MAP_ARCHIVE: Color = Color::Rgb(185, 28, 28);
const MAP_BINARY: Color = Color::Rgb(109, 40, 217);
const MAP_OTHER: Color = Color::Rgb(71, 85, 105);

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
            .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
            .split(body);
        render_tree(frame, app, cols[0]);
        render_details(frame, app, cols[1]);
    } else {
        app.treemap_hits.clear();
        render_tree(frame, app, body);
    }

    if app.mode == Mode::Command {
        render_command_bar(frame, app, chunks[2]);
    } else {
        render_footer(frame, app, chunks[2]);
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
        let scan_name = app
            .tree
            .scan_states
            .iter()
            .max_by_key(|(id, _)| **id)
            .map(|(_, s)| s.name.clone())
            .unwrap_or_default();
        vec![
            Span::styled(
                format!("{} analyzing ", SPINNER[spinner_idx]),
                Style::default().fg(WARN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                truncate(&scan_name, 24),
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" · {} files · {} ", p.files, human_size(p.size)),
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
                "Enter expand · s analyze · r rescan · : for cd/.. commands · ? all shortcuts",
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
    } else if node.is_dir && app.tree.scan_for_path(&node.path).is_some() {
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

/// Lines for the "Analyzing <folder>" block shown in the details panel while
/// the selected folder (or one of its subfolders) is being scanned.
fn scan_progress_lines(app: &App, scan: &ScanState, width: usize) -> Vec<Line<'static>> {
    let track_color = Color::Rgb(55, 65, 81);
    let mut lines = Vec::new();
    lines.push(Line::from(vec![
        Span::styled(" ", Style::default()),
        Span::styled(
            "Analyzing ",
            Style::default().fg(WARN).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            truncate(&scan.name, width.saturating_sub(11)),
            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
        ),
    ]));
    let bar_w = width.saturating_sub(1).max(8);
    match scan.total_files {
        None => {
            // Indeterminate sliding bar while total file count is discovered.
            let seg = (bar_w / 4).max(2).min(bar_w);
            let span = bar_w.saturating_sub(seg).max(1);
            let start = app.spinner % (span + 1);
            lines.push(Line::from(vec![
                Span::styled(" ", Style::default()),
                Span::styled("░".repeat(start), Style::default().fg(track_color)),
                Span::styled("█".repeat(seg), Style::default().fg(WARN)),
                Span::styled(
                    "░".repeat(bar_w - start - seg),
                    Style::default().fg(track_color),
                ),
            ]));
            lines.push(Line::from(vec![
                Span::styled(" ", Style::default()),
                Span::styled(
                    format!(
                        "Counting files… {} found so far · {}",
                        scan.progress.files,
                        human_size(scan.progress.size)
                    ),
                    Style::default().fg(DIM_TEXT),
                ),
            ]));
        }
        Some(total) => {
            let done = scan.progress.files.min(total);
            let ratio = if total == 0 {
                1.0
            } else {
                done as f64 / total as f64
            };
            let pct = (ratio * 100.0).round() as u32;
            let filled = ((bar_w as f64) * ratio).round().clamp(0.0, bar_w as f64) as usize;
            lines.push(Line::from(vec![
                Span::styled(" ", Style::default()),
                Span::styled("█".repeat(filled), Style::default().fg(WARN)),
                Span::styled(
                    "░".repeat(bar_w - filled),
                    Style::default().fg(track_color),
                ),
            ]));
            lines.push(Line::from(vec![
                Span::styled(" ", Style::default()),
                Span::styled(
                    format!(
                        "{done} / {total} files · {pct}% · {}",
                        human_size(scan.progress.size)
                    ),
                    Style::default().fg(DIM_TEXT),
                ),
            ]));
        }
    }
    lines
}

fn render_details(frame: &mut Frame, app: &mut App, area: Rect) {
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
    let width = inner.width.saturating_sub(2) as usize;
    let selected_scan = {
        let node = &app.tree.nodes[idx];
        if node.is_dir && !node.is_virtual {
            app.tree.scan_for_path(&node.path).cloned()
        } else {
            None
        }
    };
    let scan_active = selected_scan.is_some();
    let node: &Node = &app.tree.nodes[idx];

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
        if let Some(scan) = &selected_scan {
            lines.extend(scan_progress_lines(app, scan, width));
        }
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
            None if node.is_dir && scan_active => ("analyzing…".to_string(), WARN),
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
                None if scan_active => "analyzing…".to_string(),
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
        if node.is_dir && !node.is_virtual {
            let last_scan = match node.scanned_at {
                Some(ts) => format_date(ts),
                None => "—".to_string(),
            };
            let color = if node.scanned_at.is_some() { TEXT } else { MUTED };
            lines.push(kv_line("Last scan", last_scan, color));
        }
        if node.is_symlink {
            lines.push(kv_line("Note", "Symlinks are not followed".to_string(), WARN));
        }
    }

    let info_h = lines.len() as u16;
    let map_min_h: u16 = 7;
    if inner.height < info_h + map_min_h || inner.width < 24 {
        let paragraph = Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false });
        frame.render_widget(paragraph, inner);
        app.treemap_hits.clear();
        return;
    }
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(info_h), Constraint::Min(map_min_h)])
        .split(inner);
    frame.render_widget(Paragraph::new(Text::from(lines)), chunks[0]);
    let map_area = chunks[1];

    let map_root = if app.focus == Focus::Map {
        app.map_root
    } else {
        app.auto_map_root(idx)
    };
    let Some(root_idx) = map_root else {
        app.treemap_hits.clear();
        return;
    };
    {
        let rn = &app.tree.nodes[root_idx];
        if rn.is_dir && !rn.is_virtual && !rn.children_loaded {
            app.tree.load_children(root_idx);
        }
    }
    let root_name = app.tree.nodes[root_idx].name.clone();
    let focus_tag = if app.focus == Focus::Map { " · MAP FOCUS" } else { "" };
    let map_title = Line::from(vec![
        Span::styled(
            " ▦ Allocation",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(" · {root_name}{focus_tag}"),
            Style::default().fg(if app.focus == Focus::Map { WARN } else { MUTED }),
        ),
    ]);
    frame.render_widget(
        Paragraph::new(map_title),
        Rect {
            x: map_area.x,
            y: map_area.y,
            width: map_area.width,
            height: 1,
        },
    );
    let map_rect = Rect {
        x: map_area.x,
        y: map_area.y + 1,
        width: map_area.width,
        height: map_area.height.saturating_sub(1),
    };
    if map_rect.height < 3 || map_rect.width < 4 {
        app.treemap_hits.clear();
        return;
    }

    let root_scan = app
        .tree
        .scan_for_path(&app.tree.nodes[root_idx].path)
        .cloned();
    let hint: Option<String> = {
        let root_node = &app.tree.nodes[root_idx];
        if root_node.is_virtual {
            Some("Select a folder or drive to view its allocation map".to_string())
        } else if root_node.is_symlink {
            Some("Symbolic links are not analyzed".to_string())
        } else if root_node.stats.is_none() {
            if let Some(scan) = &root_scan {
                Some(format!(
                    "Analyzing {}… sizes will appear here",
                    scan.name
                ))
            } else {
                Some(format!(
                    "Press s to analyze {root_name} and reveal its allocation map"
                ))
            }
        } else if root_node
            .children
            .iter()
            .all(|&c| app.tree.nodes[c].size.unwrap_or(0) == 0)
        {
            Some("Empty folder · 0 B allocated".to_string())
        } else {
            None
        }
    };

    if let Some(hint) = hint {
        fill_rect(frame.buffer_mut(), map_rect, BG_PANEL);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate(&hint, map_rect.width.saturating_sub(1) as usize),
                Style::default().fg(MUTED),
            ))),
            Rect {
                x: map_rect.x,
                y: map_rect.y + 1,
                width: map_rect.width,
                height: 1,
            },
        );
        app.treemap_hits.clear();
        return;
    }

    let selected_map = if idx == root_idx {
        None
    } else {
        Some(idx)
    };
    let mut hits: Vec<MapHit> = Vec::new();
    {
        let buf = frame.buffer_mut();
        draw_treemap_children(buf, &app.tree, root_idx, map_rect, selected_map, &mut hits, 0);
    }
    app.treemap_hits = hits;
}

// ---------- Allocation treemap ----------

fn fill_rect(buf: &mut Buffer, rect: Rect, bg: Color) {
    let area = rect.intersection(buf.area);
    if area.width == 0 || area.height == 0 {
        return;
    }
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            cell.set_symbol(" ");
            cell.set_style(Style::default().bg(bg));
        }
    }
}

fn draw_label(buf: &mut Buffer, x: u16, y: u16, max_w: u16, text: &str, fg: Color, bg: Color) {
    if max_w == 0 || y < buf.area.y || y >= buf.area.bottom() || x >= buf.area.right() {
        return;
    }
    let fitted = truncate(text, max_w as usize);
    buf.set_string(x, y, fitted, Style::default().fg(fg).bg(bg));
}

fn draw_frame(buf: &mut Buffer, rect: Rect, color: Color) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    if rect.width < 3 || rect.height < 3 {
        fill_rect(buf, rect, color);
        return;
    }
    let area = rect.intersection(buf.area);
    if area.width == 0 || area.height == 0 {
        return;
    }
    for x in area.left()..area.right() {
        for y in [area.top(), area.bottom() - 1] {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(" ");
                cell.set_style(Style::default().bg(color));
            }
        }
    }
    for y in area.top()..area.bottom() {
        for x in [area.left(), area.right() - 1] {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(" ");
                cell.set_style(Style::default().bg(color));
            }
        }
    }
}

fn dir_body_color(depth: u8) -> Color {
    MAP_DIRS[(depth as usize) % MAP_DIRS.len()]
}

fn dir_head_color(depth: u8) -> Color {
    match depth % 4 {
        0 => Color::Rgb(23, 37, 84),
        1 => Color::Rgb(30, 58, 138),
        2 => Color::Rgb(23, 37, 84),
        _ => Color::Rgb(49, 46, 129),
    }
}

fn map_color(node: &Node) -> Color {
    if node.is_dir {
        return MAP_DIRS[0];
    }
    let ext = node
        .name
        .rsplit_once('.')
        .map(|(_, e)| e.to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "rs" | "py" | "js" | "jsx" | "ts" | "tsx" | "c" | "cc" | "cpp" | "h" | "hpp" | "cs"
        | "java" | "go" | "rb" | "php" | "swift" | "kt" | "sh" | "bat" | "ps1" | "cmd"
        | "html" | "css" | "scss" | "json" | "toml" | "yaml" | "yml" | "xml" | "sql" => MAP_CODE,
        "md" | "txt" | "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "csv"
        | "rtf" | "log" => MAP_DOCS,
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "svg" | "ico" | "mp4" | "mkv"
        | "avi" | "mov" | "mp3" | "wav" | "flac" | "ogg" => MAP_MEDIA,
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" => MAP_ARCHIVE,
        "exe" | "dll" | "so" | "dylib" | "bin" | "o" | "obj" | "lib" | "a" | "class" | "jar"
        | "msi" => MAP_BINARY,
        _ => MAP_OTHER,
    }
}

fn draw_block(
    buf: &mut Buffer,
    tree: &Tree,
    idx: usize,
    rect: Rect,
    selected: Option<usize>,
    hits: &mut Vec<MapHit>,
    depth: u8,
) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let node = &tree.nodes[idx];
    // 1-cell gap between sibling blocks when there is room.
    let gap = if rect.width >= 4 && rect.height >= 3 { 1 } else { 0 };
    let block = Rect {
        x: rect.x,
        y: rect.y,
        width: rect.width.saturating_sub(gap),
        height: rect.height.saturating_sub(gap),
    };
    if block.width == 0 || block.height == 0 {
        return;
    }

    if node.is_dir && !node.is_symlink {
        let body = dir_body_color(depth);
        let head = dir_head_color(depth);
        fill_rect(buf, block, body);
        let has_header = block.height >= 2 && block.width >= 6;
        if has_header {
            fill_rect(
                buf,
                Rect {
                    x: block.x,
                    y: block.y,
                    width: block.width,
                    height: 1,
                },
                head,
            );
            let arrow = if node.expanded || node.children_loaded {
                "▾"
            } else {
                "▸"
            };
            let label = format!(" {arrow} {}/", node.name);
            draw_label(
                buf,
                block.x,
                block.y,
                block.width.saturating_sub(1),
                &label,
                Color::Rgb(239, 246, 255),
                head,
            );
        }
        let can_nest = depth < 4
            && node.children_loaded
            && !node.children.is_empty()
            && block.width >= 7
            && block.height >= 5;
        if can_nest {
            let inner = Rect {
                x: block.x + 1,
                y: block.y + 1,
                width: block.width.saturating_sub(2),
                height: block.height.saturating_sub(2),
            };
            if inner.width >= 3 && inner.height >= 2 {
                draw_treemap_children(buf, tree, idx, inner, selected, hits, depth + 1);
            } else if !has_header {
                let label = format!(" {}/", node.name);
                draw_label(
                    buf,
                    block.x,
                    block.y,
                    block.width,
                    &label,
                    Color::Rgb(239, 246, 255),
                    body,
                );
            }
        } else if !has_header {
            let label = format!("{}/", node.name);
            draw_label(
                buf,
                block.x,
                block.y,
                block.width,
                &label,
                Color::Rgb(239, 246, 255),
                body,
            );
        }
    } else {
        let body = map_color(node);
        fill_rect(buf, block, body);
        if block.width >= 6 && block.height >= 2 {
            let name = truncate(&node.name, block.width.saturating_sub(2) as usize);
            draw_label(
                buf,
                block.x + 1,
                block.y,
                block.width.saturating_sub(2),
                &name,
                Color::Rgb(240, 253, 244),
                body,
            );
            if block.height >= 3 {
                let sz = human_size(node.size.unwrap_or(0));
                draw_label(
                    buf,
                    block.x + 1,
                    block.y + 1,
                    block.width.saturating_sub(2),
                    &sz,
                    Color::Rgb(203, 213, 225),
                    body,
                );
            }
        } else if block.width >= 3 && block.height >= 1 {
            let ch = if node.is_symlink { "@" } else { "·" };
            draw_label(
                buf,
                block.x,
                block.y,
                block.width,
                ch,
                Color::Rgb(226, 232, 240),
                body,
            );
        }
    }

    if selected == Some(idx) {
        draw_frame(buf, block, MAP_SELECT);
    }
}

fn draw_treemap_children(
    buf: &mut Buffer,
    tree: &Tree,
    parent_idx: usize,
    area: Rect,
    selected: Option<usize>,
    hits: &mut Vec<MapHit>,
    depth: u8,
) {
    if area.width < 2 || area.height < 2 {
        return;
    }
    let parent = &tree.nodes[parent_idx];
    let mut items: Vec<(usize, f64)> = Vec::new();
    for &c in &parent.children {
        let n = &tree.nodes[c];
        if n.is_virtual {
            continue;
        }
        let w = n.size.unwrap_or(0) as f64;
        if w > 0.0 {
            items.push((c, w));
        }
    }
    if items.is_empty() {
        return;
    }
    items.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let layout = squarify(&items, area);
    for (idx, rect) in layout {
        hits.push(MapHit { rect, node: idx });
        draw_block(buf, tree, idx, rect, selected, hits, depth);
    }
}

/// Squarified treemap: partitions `area` into rectangles proportional to the
/// weights, minimising extreme aspect ratios. Returns rectangles in cell space.
fn squarify(items: &[(usize, f64)], area: Rect) -> Vec<(usize, Rect)> {
    let mut result = Vec::new();
    if area.width == 0 || area.height == 0 || items.is_empty() {
        return result;
    }
    let total_weight: f64 = items.iter().map(|(_, w)| *w).sum();
    if total_weight <= 0.0 {
        return result;
    }
    let mut rest = area;
    let mut start = 0usize;
    let mut remaining_weight = total_weight;

    while start < items.len() && rest.width > 0 && rest.height > 0 && remaining_weight > 0.0 {
        let cells = rest.width as f64 * rest.height as f64;
        let factor = cells / remaining_weight;
        let short = rest.width.min(rest.height) as f64;
        let mut end = start;
        let mut best_worst = f64::INFINITY;
        let mut row_cells = 0.0f64;

        while end < items.len() {
            let a = items[end].1 * factor;
            let cand = row_cells + a;
            let t = cand / short;
            if t <= 0.0 {
                end += 1;
                continue;
            }
            let mut worst = 0.0f64;
            for k in start..=end {
                let ak = items[k].1 * factor;
                let extent = ak / t;
                if extent > 0.0 {
                    let aspect = (extent / t).max(t / extent);
                    if aspect > worst {
                        worst = aspect;
                    }
                }
            }
            if end > start && worst > best_worst {
                break;
            }
            row_cells = cand;
            best_worst = worst;
            end += 1;
        }
        if end == start {
            end = start + 1;
        }

        let row_weight: f64 = items[start..end].iter().map(|(_, w)| *w).sum();
        let horizontal = rest.width <= rest.height;
        let span = if horizontal {
            rest.width
        } else {
            rest.height
        } as f64;
        let thickness = ((row_cells / span).round() as u16)
            .clamp(1, if horizontal { rest.height } else { rest.width });

        let long_start = if horizontal { rest.x } else { rest.y };
        let long_len = if horizontal { rest.width } else { rest.height };
        let mut acc = 0.0f64;
        let mut cursor = long_start;
        for (pos, k) in (start..end).enumerate() {
            acc += items[k].1;
            let is_last = start + pos + 1 == end;
            let edge = if is_last {
                long_start + long_len
            } else {
                long_start + (long_len as f64 * (acc / row_weight)).round() as u16
            };
            let edge = edge.min(long_start + long_len).max(cursor);
            let extent = edge - cursor;
            if extent > 0 {
                let r = if horizontal {
                    Rect {
                        x: cursor,
                        y: rest.y,
                        width: extent,
                        height: thickness,
                    }
                } else {
                    Rect {
                        x: rest.x,
                        y: cursor,
                        width: thickness,
                        height: extent,
                    }
                };
                result.push((items[k].0, r));
            }
            cursor = edge;
        }

        if horizontal {
            rest.y += thickness;
            rest.height -= thickness;
        } else {
            rest.x += thickness;
            rest.width -= thickness;
        }
        remaining_weight -= row_weight;
        start = end;
    }
    result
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

fn render_footer(frame: &mut Frame, app: &App, area: Rect) {
    let hints: Vec<(&str, &str)> = if app.focus == Focus::Map {
        vec![
            ("←↑↓→", "Select block"),
            ("⏎", "Open folder"),
            ("Tab/Esc", "Back to tree"),
            ("q", "Quit"),
        ]
    } else {
        vec![
            ("↑↓", "Move"),
            ("⏎", "Open"),
            ("←", "Up"),
            ("d", "Dirs"),
            ("a", "Expand"),
            ("s", "Analyze"),
            ("r", "Rescan"),
            ("Tab", "Map"),
            (":", "Cmd"),
            ("?", "Help"),
            ("q", "Quit"),
        ]
    };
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
        .border_style(Style::default().fg(if app.focus == Focus::Map { WARN } else { BORDER }))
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
        Line::from(vec![key("s"), desc("Analyze folder sizes (reuses saved scans)")]),
        Line::from(vec![key("r / F5"), desc("Rescan the selected folder (fresh scan, ignores cache)")]),
        Line::from(vec![key("Tab"), desc("Focus the allocation map (arrow keys select blocks)")]),
        Line::from(vec![key("Enter (in map)"), desc("Open the selected folder inside the map")]),
        Line::from(vec![key("Mouse click"), desc("Select the corresponding block in the tree")]),
        Line::from(""),
        head("COMMANDS  (press : to open the command bar)"),
        Line::from(vec![key("cd <path>"), desc("Jump anywhere: absolute, relative, ~, Tab completes")]),
        Line::from(vec![key(".."), desc("Go up to the parent folder (cd .. works too)")]),
        Line::from(vec![key("go / go -d"), desc("Show the full tree / directories only")]),
        Line::from(vec![key("scan"), desc("Analyze the selected folder (reuses saved scans)")]),
        Line::from(vec![key("rescan"), desc("Force a fresh scan of the selected folder (same as ls)")]),
        Line::from(vec![key("ls"), desc("Rescan the selected folder (same as r)")]),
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

    #[test]
    fn allocation_map_blocks_select_matching_tree_nodes() {
        let base = make_tree("map");
        let mut app = App::new(Some(base.clone()));
        wait_scan(&mut app);
        let _ = render_text(&mut app, 120, 40);

        let find = |app: &App, name: &str| -> usize {
            app.tree
                .nodes
                .iter()
                .position(|n| n.name == name)
                .unwrap_or_else(|| panic!("node {name} not found"))
        };
        let notes = find(&app, "notes.md");
        let projects = find(&app, "projects");
        let base_name = base.file_name().unwrap().to_string_lossy().to_string();
        let root_node = find(&app, &base_name);

        // Every analyzed child (folder or file) gets an allocation block.
        let hits = app.treemap_hits.clone();
        assert!(hits.iter().any(|h| h.node == notes));
        assert!(hits.iter().any(|h| h.node == projects));

        // Clicking a file block selects that file in the tree.
        let file_hit = hits.iter().find(|h| h.node == notes).unwrap();
        let (fx, fy) = (file_hit.rect.x, file_hit.rect.y);
        assert!(app.handle_map_click(fx, fy));
        assert_eq!(app.selected_node(), Some(notes));

        // Clicking a folder block header selects that folder in the tree
        // (the nested children live below the header row).
        let _ = render_text(&mut app, 120, 40);
        let dir_hit = app
            .treemap_hits
            .iter()
            .rev()
            .find(|h| h.node == projects)
            .copied()
            .unwrap();
        assert!(app.handle_map_click(dir_hit.rect.x, dir_hit.rect.y));
        assert_eq!(app.selected_node(), Some(projects));

        // Tab focuses the map; arrow keys move the selection between blocks.
        app.select_node(root_node);
        let _ = render_text(&mut app, 120, 40);
        app.toggle_focus();
        assert_eq!(app.focus, Focus::Map);
        assert_eq!(app.map_root, Some(root_node));
        app.map_move(1, 0);
        assert_ne!(app.selected_node(), Some(root_node));
        assert!(app.treemap_hits.iter().any(|h| Some(h.node) == app.selected_node()));
        app.exit_map_focus(false);
        assert_eq!(app.focus, Focus::Tree);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn details_show_scan_progress_only_for_scanned_folder_and_subfolders() {
        use crate::tree::{DirStats, ScanState};

        let base = make_tree("scanui");
        let sibling = base.with_file_name(format!(
            "{}_sibling",
            base.file_name().unwrap().to_string_lossy()
        ));
        let _ = fs::remove_dir_all(&sibling);
        fs::create_dir_all(&sibling).unwrap();
        let mut app = App::new(Some(base.clone()));
        wait_scan(&mut app);

        let base_name = base.file_name().unwrap().to_string_lossy().to_string();
        let canonical_base = clean_path(&fs::canonicalize(&base).unwrap());
        let base_idx = app
            .tree
            .nodes
            .iter()
            .position(|n| n.name == base_name)
            .unwrap();
        let projects = app
            .tree
            .nodes
            .iter()
            .position(|n| n.name == "projects")
            .unwrap();
        let notes = app.tree.nodes.iter().position(|n| n.name == "notes.md").unwrap();
        let _ = base_idx;

        // The last scan date (no time) is shown for the analyzed folder.
        let recorded = app
            .tree
            .stats_cache
            .get(&canonical_base)
            .copied()
            .expect("start folder cached");
        let date = format_date(recorded.scanned_at);
        let text = render_text(&mut app, 120, 40);
        assert!(text.contains("Last scan"));
        assert!(text.contains(&date));
        assert_eq!(date.len(), 10, "date should be YYYY-MM-DD without time");

        // Simulate an active scan launched on the base folder during the
        // counting phase: name + indeterminate bar + found-so-far text.
        app.tree.scan_states.insert(
            776,
            ScanState {
                root: canonical_base.clone(),
                name: base_name.clone(),
                progress: DirStats {
                    size: 1024,
                    files: 2,
                    dirs: 1,
                },
                total_files: None,
            },
        );
        app.tree.active_scans += 1;
        let text = render_text(&mut app, 120, 40);
        assert!(text.contains("Analyzing "));
        assert!(text.contains(&base_name));
        assert!(text.contains("Counting files"));
        assert!(text.contains('█'));
        assert!(text.contains('░'));
        app.tree.scan_states.clear();
        app.tree.active_scans = 0;

        app.tree.scan_states.insert(
            777,
            ScanState {
                root: canonical_base.clone(),
                name: base_name.clone(),
                progress: DirStats {
                    size: 1024,
                    files: 2,
                    dirs: 1,
                },
                total_files: Some(4),
            },
        );
        app.tree.active_scans += 1;

        // Selected folder = scan root: Analyzing <name> + progress bar/counts.
        let text = render_text(&mut app, 120, 40);
        assert!(text.contains("Analyzing "));
        assert!(text.contains(&base_name));
        assert!(text.contains("2 / 4 files"));
        assert!(text.contains("50%"));
        assert!(text.contains('█'));
        assert!(text.contains('░'));

        // Selecting a file hides the Analyzing block.
        app.select_node(notes);
        let text = render_text(&mut app, 120, 40);
        assert!(!text.contains("Analyzing "));

        // Selecting a subfolder of the scanned folder keeps it visible.
        app.select_node(projects);
        let text = render_text(&mut app, 120, 40);
        assert!(text.contains("Analyzing "));
        assert!(text.contains("2 / 4 files"));

        // Move to an unrelated folder while a scan of `base` is still active:
        // its details must not show the Analyzing block.
        app.tree.scan_states.clear();
        app.tree.active_scans = 0;
        app.command_input = format!("cd {}", sibling.display());
        app.mode = Mode::Command;
        app.submit_command();
        wait_scan(&mut app);
        app.tree.scan_states.insert(
            778,
            ScanState {
                root: canonical_base.clone(),
                name: base_name.clone(),
                progress: DirStats {
                    size: 1024,
                    files: 2,
                    dirs: 1,
                },
                total_files: Some(4),
            },
        );
        app.tree.active_scans += 1;
        let text = render_text(&mut app, 120, 40);
        assert!(!text.contains("Analyzing "));

        app.tree.scan_states.clear();
        app.tree.active_scans = 0;
        let _ = fs::remove_dir_all(&sibling);
        let _ = fs::remove_dir_all(&base);
    }
}
