use regex::Regex;
use std::sync::OnceLock;

pub use crate::encoding::{clean_invisible_chars, read_file_safely};

pub const TAG_PREFIX: &str = concat!("@@WW", "_FILE_");
pub const TAG_START: &str = concat!("@@WW", "_FILE_START:");
pub const TAG_END: &str = concat!("@@WW", "_FILE_END:");
pub const TAG_PATCH: &str = concat!("@@WW", "_FILE_PATCH:");
pub const MARKER_SEARCH: &str = concat!("<<<<", " SEARCH");
pub const MARKER_SEP: &str = concat!("==", "==");
pub const MARKER_REPLACE: &str = concat!(">>>>", " REPLACE");
pub const FENCE_STR: &str = "\x60\x60\x60";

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

fn elision_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?im)(?:(?://|#|--)\s*\.{3}\s*(?:existing\s+code|rest\s+of\s+(?:the\s+)?file|unchanged|omitted|more\s+code|same\s+as\s+before)[^\n]*|/\*\s*\.{3}\s*(?:existing\s+code|rest\s+of\s+(?:the\s+)?file|unchanged|omitted)[^*]*\*/)",
        )
        .unwrap()
    })
}

pub fn is_search_marker(trimmed: &str) -> bool {
    let stripped = trimmed.trim_start_matches('<');
    let count = trimmed.len() - stripped.len();
    if !(4..=9).contains(&count) {
        return false;
    }
    let label = stripped.trim().to_uppercase();
    matches!(label.as_str(), "SEARCH" | "ORIGINAL" | "HEAD")
}

pub fn is_sep_marker(trimmed: &str) -> bool {
    (4..=9).contains(&trimmed.len()) && trimmed.bytes().all(|b| b == b'=')
}

pub fn is_exact_sep_marker(trimmed: &str) -> bool {
    trimmed == MARKER_SEP
}

pub fn is_replace_marker(trimmed: &str) -> bool {
    let stripped = trimmed.trim_start_matches('>');
    let count = trimmed.len() - stripped.len();
    if !(4..=9).contains(&count) {
        return false;
    }
    let label = stripped.trim().to_uppercase();
    matches!(label.as_str(), "REPLACE" | "UPDATED")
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
    let mut in_patch_section = false;

    let mut i = 0usize;
    while i < raw_lines.len() {
        let line = raw_lines[i];
        let trimmed = line.trim();
        let unbackticked = trimmed.trim_matches('`').trim();

        // Strip markdown fences immediately wrapping protocol tags or markers (including asymmetric ones)
        if trimmed.starts_with(FENCE_STR) {
            let prev_is_tag = out_lines
                .last()
                .map(|l| {
                    let lt = l.trim();
                    is_protocol_tag_line(lt)
                        || lt == MARKER_REPLACE
                        || (in_patch_section && (lt == MARKER_SEARCH || lt == MARKER_SEP))
                })
                .unwrap_or(false);
            let next_is_tag = raw_lines
                .get(i + 1)
                .map(|l| {
                    let u = l.trim().trim_matches('`').trim();
                    is_protocol_tag_line(u)
                        || (in_patch_section
                            && (is_search_marker(u) || is_sep_marker(u) || is_replace_marker(u)))
                })
                .unwrap_or(false);

            // Preserve opening fence inside Full blocks so parse_ai_payload prose-swallow guard can inspect it
            let prev_is_start = out_lines
                .last()
                .map(|l| l.trim().starts_with(TAG_START))
                .unwrap_or(false);
            if (prev_is_tag || next_is_tag) && !prev_is_start {
                fixes += 1;
                i += 1;
                continue;
            }
        }

        let healed = if unbackticked.starts_with(TAG_START)
            || unbackticked.starts_with(TAG_END)
            || unbackticked.starts_with(TAG_PATCH)
        {
            if unbackticked.starts_with(TAG_PATCH) {
                in_patch_section = true;
            } else {
                in_patch_section = false;
            }
            let normalized = heal_protocol_header(unbackticked);
            if normalized != line {
                fixes += 1;
            }
            normalized
        } else if in_patch_section && is_search_marker(unbackticked) {
            if trimmed != MARKER_SEARCH {
                fixes += 1;
            }
            MARKER_SEARCH.to_string()
        } else if in_patch_section && is_replace_marker(unbackticked) {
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

pub fn detect_lazy_elision(original: &str, candidate: &str) -> Option<String> {
    let re = elision_regex();
    for m in re.find_iter(candidate) {
        let matched = m.as_str().trim();
        if !original.contains(matched) {
            return Some(format!(
                "Lazy elision placeholder detected (syntax_violation): {}",
                matched
            ));
        }
    }
    None
}

pub fn validate_code_sanity_with_original(
    rel_path: &str,
    original: &str,
    code: &str,
) -> Option<(String, &'static str)> {
    if code.contains(MARKER_SEARCH) || code.contains(MARKER_REPLACE) {
        return Some((
            "Unresolved SEARCH/REPLACE markers remain inside source code.".into(),
            "sanity_check_failed",
        ));
    }
    if code.contains(TAG_START) || code.contains(TAG_PATCH) {
        return Some((
            "Unresolved WW protocol tags remain inside source code.".into(),
            "sanity_check_failed",
        ));
    }
    if let Some(elision_err) = detect_lazy_elision(original, code) {
        return Some((elision_err, "syntax_violation"));
    }
    if rel_path.to_lowercase().ends_with(".json") {
        if let Err(e) = serde_json::from_str::<serde_json::Value>(code) {
            return Some((format!("JSON syntax error: {}", e), "sanity_check_failed"));
        }
    }
    None
}

pub fn validate_code_sanity(rel_path: &str, code: &str) -> Option<String> {
    validate_code_sanity_with_original(rel_path, "", code).map(|(msg, _)| msg)
}
