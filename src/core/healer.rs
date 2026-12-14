use regex::Regex;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

pub const TAG_PREFIX: &str = concat!("@@WW", "_FILE_");
pub const TAG_START: &str = concat!("@@WW", "_FILE_START:");
pub const TAG_END: &str = concat!("@@WW", "_FILE_END:");
pub const TAG_PATCH: &str = concat!("@@WW", "_FILE_PATCH:");
pub const MARKER_SEARCH: &str = concat!("<<<<", " SEARCH");
pub const MARKER_REPLACE: &str = concat!(">>>>", " REPLACE");

fn header_link_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            "@@WW",
            "_FILE_(START|END|PATCH):\\s*\\[([^\\]]+)\\]\\([^)]+\\)\\s*(?:@@)?"
        ))
        .unwrap()
    })
}

pub fn clean_invisible_chars(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\u{00a0}', " ")
        .replace(['\u{200b}', '\u{200c}', '\u{200d}', '\u{feff}'], "")
}

pub fn read_file_safely(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    if let Some((enc, bom_len)) = encoding_rs::Encoding::for_bom(&bytes) {
        let (cow, _) = enc.decode_without_bom_handling(&bytes[bom_len..]);
        return Some(clean_invisible_chars(&cow));
    }
    if let Ok(s) = std::str::from_utf8(&bytes) {
        return Some(clean_invisible_chars(s));
    }
    let (cow, _, _) = encoding_rs::WINDOWS_1252.decode(&bytes);
    Some(clean_invisible_chars(&cow))
}

pub fn is_search_marker(trimmed: &str) -> bool {
    let stripped = trimmed.trim_start_matches('<');
    let count = trimmed.len() - stripped.len();
    count >= 4 && stripped.trim() == "SEARCH"
}

pub fn is_sep_marker(trimmed: &str) -> bool {
    trimmed.len() >= 4 && trimmed.bytes().all(|b| b == b'=')
}

pub fn is_exact_sep_marker(trimmed: &str) -> bool {
    trimmed == "===="
}

pub fn is_replace_marker(trimmed: &str) -> bool {
    let stripped = trimmed.trim_start_matches('>');
    let count = trimmed.len() - stripped.len();
    count >= 4 && stripped.trim() == "REPLACE"
}

fn is_protocol_tag_line(s: &str) -> bool {
    let t = s.trim().trim_matches('`').trim();
    t.starts_with(TAG_START) || t.starts_with(TAG_END) || t.starts_with(TAG_PATCH)
}

fn heal_protocol_header(unbackticked: &str) -> String {
    let link_re = header_link_regex();
    let after_link = link_re.replace(unbackticked, |caps: &regex::Captures| {
        format!("{}{}: {}@@", TAG_PREFIX, &caps[1], caps[2].trim())
    });

    for prefix in [TAG_START, TAG_END, TAG_PATCH] {
        if let Some(rest) = after_link.strip_prefix(prefix) {
            let trimmed_rest = rest.trim();
            let without_suffix = trimmed_rest.strip_suffix("@@").unwrap_or(trimmed_rest).trim();
            return format!("{} {}@@", prefix, without_suffix);
        }
    }
    after_link.into_owned()
}

pub fn auto_heal_protocol(raw: &str) -> (String, usize) {
    let cleaned = clean_invisible_chars(raw);
    let raw_lines: Vec<&str> = cleaned.lines().collect();
    let mut fixes = 0usize;
    let mut out_lines: Vec<String> = Vec::with_capacity(raw_lines.len());

    let mut i = 0usize;
    while i < raw_lines.len() {
        let line = raw_lines[i];
        let trimmed = line.trim();
        let unbackticked = trimmed.trim_matches('`').trim();

        // Strip stray markdown fences immediately wrapping protocol tags
        if trimmed.starts_with("```") {
            let prev_is_tag = out_lines
                .last()
                .map(|l| is_protocol_tag_line(l) || l.trim() == MARKER_REPLACE)
                .unwrap_or(false);
            let next_is_tag = raw_lines
                .get(i + 1)
                .map(|l| is_protocol_tag_line(l) || is_search_marker(l.trim().trim_matches('`').trim()))
                .unwrap_or(false);
            if prev_is_tag || next_is_tag {
                fixes += 1;
                i += 1;
                continue;
            }
        }

        let healed = if unbackticked.starts_with(TAG_START)
            || unbackticked.starts_with(TAG_END)
            || unbackticked.starts_with(TAG_PATCH)
        {
            let normalized = heal_protocol_header(unbackticked);
            if normalized != line {
                fixes += 1;
            }
            normalized
        } else if is_search_marker(unbackticked) {
            if trimmed != MARKER_SEARCH {
                fixes += 1;
            }
            MARKER_SEARCH.to_string()
        } else if is_replace_marker(unbackticked) {
            if trimmed != MARKER_REPLACE {
                fixes += 1;
            }
            MARKER_REPLACE.to_string()
        } else {
            line.to_string()
        };

        out_lines.push(healed);
        i += 1;
    }

    let mut result = out_lines.join("\n");
    if cleaned.ends_with('\n') && !result.ends_with('\n') {
        result.push('\n');
    }
    (result, fixes)
}

pub fn validate_code_sanity(rel_path: &str, code: &str) -> Option<String> {
    if code.contains(MARKER_SEARCH) || code.contains(MARKER_REPLACE) {
        return Some("Còn sót thẻ SEARCH/REPLACE chưa xử lý bên trong mã nguồn.".into());
    }
    if code.contains(TAG_START) || code.contains(TAG_PATCH) {
        return Some("Còn sót thẻ giao thức WW bên trong mã nguồn.".into());
    }
    if rel_path.to_lowercase().ends_with(".json") {
        if let Err(e) = serde_json::from_str::<serde_json::Value>(code) {
            return Some(format!("Lỗi cú pháp JSON: {}", e));
        }
    }
    None
}
