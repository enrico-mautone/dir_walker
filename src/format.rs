use std::time::SystemTime;

/// Compact human readable size: "1.42 MB", "512 B", ...
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes == 0 {
        return "0 B".to_string();
    }
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

/// Multi-unit breakdown, like the original Python `format_size`:
/// "1536 bytes - 1.50 KB - 0.00 MB" (adaptive thresholds).
pub fn detailed_size(bytes: u64) -> String {
    if bytes == 0 {
        return "0 bytes".to_string();
    }
    let kb = bytes as f64 / 1024.0;
    let mb = kb / 1024.0;
    let gb = mb / 1024.0;
    let mut parts = vec![format!("{bytes} bytes")];
    if kb >= 1.0 {
        parts.push(format!("{kb:.2} KB"));
    }
    if mb >= 1.0 {
        parts.push(format!("{mb:.2} MB"));
    }
    if gb >= 1.0 {
        parts.push(format!("{gb:.2} GB"));
    }
    parts.join(" - ")
}

pub fn format_time(t: Option<SystemTime>) -> String {
    match t {
        Some(t) => {
            let dt: chrono::DateTime<chrono::Local> = t.into();
            dt.format("%Y-%m-%d %H:%M:%S").to_string()
        }
        None => "—".to_string(),
    }
}

/// Local calendar date (no time) for a Unix timestamp in seconds.
pub fn format_date(unix_secs: i64) -> String {
    match chrono::DateTime::from_timestamp(unix_secs, 0) {
        Some(dt) => dt
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d")
            .to_string(),
        None => "—".to_string(),
    }
}

/// Truncate a string (by chars) to fit `max` columns, adding an ellipsis.
pub fn truncate(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max {
        return s.to_string();
    }
    if max == 1 {
        return "…".to_string();
    }
    let mut out: String = s.chars().take(max - 1).collect();
    out.push('…');
    out
}

/// Strip the Windows extended-length prefix (`\\?\`) for friendly display.
pub fn clean_path(p: &std::path::Path) -> std::path::PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        if rest.len() >= 2 && rest.as_bytes()[1] == b':' {
            return std::path::PathBuf::from(rest);
        }
        if let Some(unc) = rest.strip_prefix("UNC\\") {
            return std::path::PathBuf::from(format!(r"\\{unc}"));
        }
    }
    p.to_path_buf()
}
