//! Minimal, format-preserving editor for MariaDB option files.

/// Normalise an option name: MariaDB treats `-` and `_` as equivalent.
fn norm(k: &str) -> String {
    k.trim().to_ascii_lowercase().replace('-', "_")
}

/// Set `key = value` inside `[section]`, replacing an existing (possibly
/// commented-out-free) assignment or appending one to the section. Creates the
/// section at the end if missing. Comments and layout are preserved.
pub fn set_option(text: &str, section: &str, key: &str, value: &str) -> String {
    let want = norm(key);
    let mut out: Vec<String> = Vec::new();
    let mut in_section = false;
    let mut section_seen = false;
    let mut done = false;
    let mut last_in_section: Option<usize> = None;
    let line_for = |k: &str| format!("{k:<26} = {value}");

    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            in_section = t[1..t.len() - 1].trim().eq_ignore_ascii_case(section);
            section_seen |= in_section;
            out.push(line.to_string());
            if in_section {
                last_in_section = Some(out.len() - 1);
            }
            continue;
        }
        if in_section && !done && !t.starts_with('#') && !t.starts_with(';') {
            let name = t.split('=').next().unwrap_or("");
            if !name.is_empty() && norm(name) == want {
                out.push(line_for(key));
                done = true;
                last_in_section = Some(out.len() - 1);
                continue;
            }
        }
        out.push(line.to_string());
        if in_section && !t.is_empty() {
            last_in_section = Some(out.len() - 1);
        }
    }

    if !done {
        match (section_seen, last_in_section) {
            (true, Some(idx)) => out.insert(idx + 1, line_for(key)),
            _ => {
                if out.last().is_some_and(|l| !l.trim().is_empty()) {
                    out.push(String::new());
                }
                out.push(format!("[{section}]"));
                out.push(line_for(key));
            }
        }
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// Name of the section that already assigns `key`, if any.
pub fn section_of(text: &str, key: &str) -> Option<String> {
    let want = norm(key);
    let mut section: Option<String> = None;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            section = Some(t[1..t.len() - 1].trim().to_string());
        } else if !t.starts_with('#') && !t.starts_with(';') {
            let name = t.split('=').next().unwrap_or("");
            if !name.trim().is_empty() && norm(name) == want {
                return section;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "# header\n[mariadbd]\nport = 3306\nslow_query_log = ON\n\n[galera]\nwsrep_on = OFF\n";

    #[test]
    fn replaces_existing_key_in_section() {
        let out = set_option(BASE, "mariadbd", "slow-query-log", "OFF");
        assert!(out.contains("slow-query-log             = OFF"));
        assert!(!out.contains("slow_query_log = ON"));
        assert!(out.contains("# header"));
        assert!(out.contains("wsrep_on = OFF"));
    }

    #[test]
    fn appends_to_section_before_next_one() {
        let out = set_option(BASE, "mariadbd", "long_query_time", "1.5");
        let idx_key = out.find("long_query_time").unwrap();
        let idx_galera = out.find("[galera]").unwrap();
        assert!(idx_key < idx_galera);
    }

    #[test]
    fn creates_missing_section() {
        let out = set_option(BASE, "client", "port", "3307");
        assert!(out.trim_end().ends_with("[client]\nport                       = 3307"));
    }

    #[test]
    fn finds_existing_section() {
        assert_eq!(section_of(BASE, "wsrep-on").as_deref(), Some("galera"));
        assert_eq!(section_of(BASE, "port").as_deref(), Some("mariadbd"));
        assert_eq!(section_of(BASE, "nope"), None);
    }

    #[test]
    fn does_not_touch_other_sections() {
        let out = set_option(BASE, "galera", "port", "1");
        assert!(out.contains("port = 3306"));
    }
}
