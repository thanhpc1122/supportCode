use regex::Regex;
use similar::{ChangeTag, TextDiff};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

use crate::encoding::{clean_invisible_chars, read_file_safely};
use crate::fuzzy_locator::{
    build_ambiguous_candidates, find_similar_paths, locate_fuzzy_candidates, truncate_snippet,
};
use crate::healer::{
    auto_heal_protocol, is_exact_sep_marker, is_replace_marker, is_search_marker, is_sep_marker,
    validate_code_sanity_with_original, FENCE_STR, MARKER_REPLACE, MARKER_SEARCH, TAG_END,
    TAG_PATCH, TAG_START,
};
use crate::history::{commit_transaction, compute_text_sha256, resolve_safe_subpath};
pub use crate::models::{DiffLine, DiffLineKind, DiffStats, InlineSpan, SideBySideRow};
use crate::models::{
    ApplyReport, PatchBlockResult, PatchStatus, ProjectRuleConfig, RestoreItem, SurgicalFailure,
};
use crate::scanner::scan_project_files;

#[derive(Debug, Clone)]
pub enum ParsedOp {
    Full {
        rel_path: String,
        content: String,
    },
    Patch {
        rel_path: String,
        blocks: Vec<(String, String)>,
        had_malformed_block: bool,
    },
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ApplyOptions {
    pub atomic_file: bool,
    pub allow_fuzzy: bool,
    pub dry_run: bool,
    pub verbose: bool,
}

fn line_number_prefix_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*\d+\s*\|\s?").unwrap())
}

fn extract_tag_path(trimmed: &str, prefix: &str) -> Option<String> {
    let rest = trimmed.strip_prefix(prefix)?;
    let inner = rest.strip_suffix("@@")?;
    let cleaned = inner
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '[' | ']' | '`'))
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_string();
    if is_placeholder_path(&cleaned) {
        return None;
    }
    Some(cleaned)
}

pub fn is_placeholder_path(path: &str) -> bool {
    let low = path.trim().to_lowercase();
    if low.is_empty() || (low.starts_with('<') && low.ends_with('>')) {
        return true;
    }
    matches!(
        low.as_str(),
        "<path>"
            | "<file>"
            | "path/to/file"
            | "path/to/file.ext"
            | "exact/relative/path.ext"
            | "relative/path"
    )
}

fn strip_wrapping_fences(lines: &[String]) -> &[String] {
    let mut slice = lines;
    if slice.len() >= 2
        && slice
            .first()
            .is_some_and(|l| l.trim().starts_with(FENCE_STR))
        && slice
            .last()
            .is_some_and(|l| l.trim().starts_with(FENCE_STR))
    {
        slice = &slice[1..slice.len() - 1];
    }
    slice
}

fn sanitize_full_content(lines: &[String]) -> String {
    let mut slice = lines;
    if let Some(first) = slice.first() {
        let t = first.trim();
        if t.len() >= 20 && t.bytes().all(|b| b == b'=') {
            slice = &slice[1..];
        }
    }
    while slice.first().is_some_and(|l| l.trim().is_empty()) {
        slice = &slice[1..];
    }
    while slice.last().is_some_and(|l| l.trim().is_empty()) {
        slice = &slice[..slice.len() - 1];
    }
    slice = strip_wrapping_fences(slice);
    let mut joined = slice.join("\n");
    if !joined.is_empty() && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

fn looks_like_prose_tail(lines: &[String]) -> bool {
    let non_empty: Vec<&str> = lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    if non_empty.is_empty() {
        return true;
    }
    !non_empty
        .iter()
        .any(|l| l.starts_with(TAG_START) || l.starts_with(TAG_END) || l.starts_with(TAG_PATCH))
}

fn apply_prose_swallow_guard(buf: &[String], extra_fixes: &mut usize) -> Vec<String> {
    let first_non_empty = buf.iter().position(|l| !l.trim().is_empty());
    let Some(start_idx) = first_non_empty else {
        return buf.to_vec();
    };
    let first_line = buf[start_idx].trim();
    if !first_line.starts_with(FENCE_STR) || first_line == FENCE_STR {
        return buf.to_vec();
    }
    // Look for a closing fence at column 0 followed only by prose (missing end tag)
    for idx in (start_idx + 1)..buf.len() {
        if buf[idx] == FENCE_STR || (buf[idx].starts_with(FENCE_STR) && buf[idx].trim() == FENCE_STR)
        {
            let tail = &buf[idx + 1..];
            if !tail.is_empty() && looks_like_prose_tail(tail) {
                *extra_fixes += 1;
                return buf[start_idx + 1..idx].to_vec();
            }
        }
    }
    buf.to_vec()
}

fn parse_search_replace_blocks(lines: &[String]) -> (Vec<(String, String)>, bool) {
    let mut blocks = Vec::new();
    let mut malformed = false;
    let mut i = 0usize;

    while i < lines.len() {
        if is_search_marker(lines[i].trim()) {
            let body_start = i + 1;
            let mut end_idx = None;
            let mut j = body_start;
            while j < lines.len() {
                let t = lines[j].trim();
                if is_replace_marker(t) {
                    end_idx = Some(j);
                    break;
                }
                if is_search_marker(t) {
                    break;
                }
                j += 1;
            }

            if let Some(rep_idx) = end_idx {
                let body = &lines[body_start..rep_idx];
                let sep_candidates: Vec<usize> = body
                    .iter()
                    .enumerate()
                    .filter(|(_, ln)| is_sep_marker(ln.trim()))
                    .map(|(k, _)| k)
                    .collect();

                let chosen_sep = if sep_candidates.len() == 1 {
                    Some(sep_candidates[0])
                } else if sep_candidates.len() > 1 {
                    let exact: Vec<usize> = sep_candidates
                        .iter()
                        .copied()
                        .filter(|&k| is_exact_sep_marker(body[k].trim()))
                        .collect();
                    if exact.len() == 1 {
                        Some(exact[0])
                    } else if !exact.is_empty() {
                        let mid = body.len() / 2;
                        exact.into_iter().min_by_key(|&k| k.abs_diff(mid))
                    } else {
                        let mid = body.len() / 2;
                        sep_candidates.into_iter().min_by_key(|&k| k.abs_diff(mid))
                    }
                } else {
                    malformed = true;
                    None
                };

                if let Some(sep_pos) = chosen_sep {
                    if !is_exact_sep_marker(body[sep_pos].trim()) {
                        // Track auto-healed non-standard separator (e.g. =======)
                    }
                    let s_slice = strip_wrapping_fences(&body[..sep_pos]);
                    let r_slice = strip_wrapping_fences(&body[sep_pos + 1..]);
                    blocks.push((s_slice.join("\n"), r_slice.join("\n")));
                }
                i = rep_idx + 1;
                continue;
            } else {
                malformed = true;
            }
        }
        i += 1;
    }
    (blocks, malformed)
}

pub fn parse_ai_payload(raw_text: &str) -> (Vec<ParsedOp>, usize) {
    let (healed, mut fix_count) = auto_heal_protocol(raw_text);
    let lines: Vec<String> = healed.lines().map(|s| s.to_string()).collect();

    enum Mode {
        Idle,
        Full { rel_path: String, buf: Vec<String> },
        Patch { rel_path: String, buf: Vec<String> },
    }

    let mut ops = Vec::new();
    let mut mode = Mode::Idle;

    let flush = |m: Mode, had_explicit_end: bool, ops: &mut Vec<ParsedOp>, fixes: &mut usize| match m
    {
        Mode::Idle => {}
        Mode::Full { rel_path, buf } => {
            let guarded = if had_explicit_end {
                buf
            } else {
                apply_prose_swallow_guard(&buf, fixes)
            };
            ops.push(ParsedOp::Full {
                rel_path,
                content: sanitize_full_content(&guarded),
            });
        }
        Mode::Patch { rel_path, buf } => {
            let (blocks, had_malformed_block) = parse_search_replace_blocks(&buf);
            ops.push(ParsedOp::Patch {
                rel_path,
                blocks,
                had_malformed_block,
            });
        }
    };

    for line in lines {
        let trimmed = line.trim();
        if let Some(path) = extract_tag_path(trimmed, TAG_START) {
            flush(mode, false, &mut ops, &mut fix_count);
            mode = Mode::Full {
                rel_path: path,
                buf: Vec::new(),
            };
            continue;
        }
        if let Some(path) = extract_tag_path(trimmed, TAG_PATCH) {
            flush(mode, false, &mut ops, &mut fix_count);
            mode = Mode::Patch {
                rel_path: path,
                buf: Vec::new(),
            };
            continue;
        }
        if trimmed.starts_with(TAG_END) && trimmed.ends_with("@@") {
            if matches!(mode, Mode::Full { .. }) {
                flush(mode, true, &mut ops, &mut fix_count);
                mode = Mode::Idle;
                continue;
            }
        }

        match &mut mode {
            Mode::Idle => {}
            Mode::Full { buf, .. } | Mode::Patch { buf, .. } => buf.push(line),
        }
    }
    flush(mode, false, &mut ops, &mut fix_count);

    (ops, fix_count)
}

fn leading_ws(line: &str) -> &str {
    let trimmed = line.trim_start_matches([' ', '\t']);
    &line[..line.len() - trimmed.len()]
}

fn expand_tabs_len(ws: &str) -> usize {
    ws.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

fn apply_auto_indent(
    matched_orig: &[String],
    search_lines: &[String],
    replace_lines: &[String],
) -> Vec<String> {
    if replace_lines.is_empty() {
        return Vec::new();
    }
    let orig_first = matched_orig.iter().find(|l| !l.trim().is_empty());
    let search_first = search_lines.iter().find(|l| !l.trim().is_empty());
    let (Some(of), Some(sf)) = (orig_first, search_first) else {
        return replace_lines.to_vec();
    };
    let orig_indent = leading_ws(of);
    let search_indent = leading_ws(sf);
    if orig_indent == search_indent {
        return replace_lines.to_vec();
    }

    let use_tabs = orig_indent.contains('\t');
    let delta: isize =
        expand_tabs_len(orig_indent) as isize - expand_tabs_len(search_indent) as isize;

    replace_lines
        .iter()
        .map(|r| {
            if r.trim().is_empty() {
                String::new()
            } else if let Some(rest) = r.strip_prefix(search_indent) {
                format!("{}{}", orig_indent, rest)
            } else {
                let curr_len = expand_tabs_len(leading_ws(r)) as isize;
                let new_len = (curr_len + delta).max(0) as usize;
                let content = r.trim_start_matches([' ', '\t']);
                let ws = if use_tabs {
                    format!("{}{}", "\t".repeat(new_len / 4), " ".repeat(new_len % 4))
                } else {
                    " ".repeat(new_len)
                };
                format!("{}{}", ws, content)
            }
        })
        .collect()
}

fn find_all_strict_matches(orig: &[String], target: &[String]) -> Vec<(usize, usize)> {
    let (o_len, t_len) = (orig.len(), target.len());
    if t_len == 0 || t_len > o_len {
        return Vec::new();
    }

    let mut exact = Vec::new();
    for i in 0..=o_len - t_len {
        if orig[i] == target[0] && orig[i..i + t_len] == target[..] {
            exact.push((i, i + t_len));
        }
    }
    if !exact.is_empty() {
        return exact;
    }

    let o_trim: Vec<&str> = orig.iter().map(|s| s.trim()).collect();
    let t_trim: Vec<&str> = target.iter().map(|s| s.trim()).collect();
    let mut trimmed_hits = Vec::new();
    for i in 0..=o_len - t_len {
        if o_trim[i] == t_trim[0] && o_trim[i..i + t_len] == t_trim[..] {
            trimmed_hits.push((i, i + t_len));
        }
    }
    if !trimmed_hits.is_empty() {
        return trimmed_hits;
    }

    let t_ne: Vec<&str> = target
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    let o_ne: Vec<(usize, &str)> = orig
        .iter()
        .enumerate()
        .filter_map(|(idx, s)| {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                Some((idx, t))
            }
        })
        .collect();
    let mut ne_hits = Vec::new();
    if !t_ne.is_empty() && t_ne.len() <= o_ne.len() {
        for j in 0..=o_ne.len() - t_ne.len() {
            if o_ne[j].1 == t_ne[0]
                && o_ne[j..j + t_ne.len()]
                    .iter()
                    .zip(t_ne.iter())
                    .all(|(a, b)| a.1 == *b)
            {
                ne_hits.push((o_ne[j].0, o_ne[j + t_ne.len() - 1].0 + 1));
            }
        }
    }
    ne_hits
}

fn try_strip_line_number_prefixes(lines: &[String]) -> Option<Vec<String>> {
    let re = line_number_prefix_regex();
    let non_empty_count = lines.iter().filter(|l| !l.trim().is_empty()).count();
    if non_empty_count == 0 {
        return None;
    }
    let all_prefixed = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .all(|l| re.is_match(l));
    if !all_prefixed {
        return None;
    }
    Some(
        lines
            .iter()
            .map(|l| {
                if l.trim().is_empty() {
                    String::new()
                } else {
                    re.replace(l, "").into_owned()
                }
            })
            .collect(),
    )
}

fn trim_boundary_blank_lines(lines: &[String], max_trim: usize) -> Option<Vec<String>> {
    let mut start = 0usize;
    let mut trimmed_lead = 0usize;
    while start < lines.len() && trimmed_lead < max_trim && lines[start].trim().is_empty() {
        start += 1;
        trimmed_lead += 1;
    }
    let mut end = lines.len();
    let mut trimmed_tail = 0usize;
    while end > start && trimmed_tail < max_trim && lines[end - 1].trim().is_empty() {
        end -= 1;
        trimmed_tail += 1;
    }
    if trimmed_lead == 0 && trimmed_tail == 0 {
        return None;
    }
    if start >= end {
        return None;
    }
    Some(lines[start..end].to_vec())
}

fn normalize_unicode_typography(line: &str) -> String {
    line.chars()
        .map(|c| match c {
            '\u{201C}' | '\u{201D}' => '"',
            '\u{2018}' | '\u{2019}' => '\'',
            _ => c,
        })
        .collect()
}

fn normalize_syntax_tolerant(line: &str, normalize_unicode: bool) -> String {
    let base = if normalize_unicode {
        normalize_unicode_typography(line)
    } else {
        line.to_string()
    };
    base.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, ',' | ';'))
        .map(|c| if matches!(c, '\'' | '`') { '"' } else { c })
        .collect()
}

fn find_all_tolerant_matches(
    orig: &[String],
    search: &[String],
    normalize_unicode: bool,
) -> Vec<(usize, usize)> {
    let s_ne: Vec<String> = search
        .iter()
        .map(|l| normalize_syntax_tolerant(l, normalize_unicode))
        .filter(|l| !l.is_empty())
        .collect();
    if s_ne.is_empty() {
        return Vec::new();
    }
    let o_ne: Vec<(usize, String)> = orig
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let n = normalize_syntax_tolerant(l, normalize_unicode);
            if n.is_empty() {
                None
            } else {
                Some((i, n))
            }
        })
        .collect();
    if s_ne.len() > o_ne.len() {
        return Vec::new();
    }
    let last_idx = s_ne.len() - 1;
    let mut hits = Vec::new();
    for j in 0..=o_ne.len() - s_ne.len() {
        if o_ne[j].1 == s_ne[0]
            && o_ne[j + last_idx].1 == s_ne[last_idx]
            && o_ne[j..j + s_ne.len()]
                .iter()
                .zip(s_ne.iter())
                .all(|(a, b)| a.1 == *b)
        {
            hits.push((o_ne[j].0, o_ne[j + last_idx].0 + 1));
        }
    }
    hits
}

fn format_match_locations(matches: &[(usize, usize)]) -> String {
    matches
        .iter()
        .take(5)
        .map(|(s, e)| format!("{}-{}", s + 1, e))
        .collect::<Vec<_>>()
        .join(", ")
}

fn replace_line_span(
    orig_lines: &[String],
    start: usize,
    end: usize,
    replacement: Vec<String>,
    had_trailing_nl: bool,
) -> String {
    let mut out = Vec::with_capacity(orig_lines.len() + replacement.len());
    out.extend_from_slice(&orig_lines[..start]);
    out.extend(replacement);
    out.extend_from_slice(&orig_lines[end..]);
    let mut joined = out.join("\n");
    if had_trailing_nl && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

pub fn apply_single_patch_block(
    original: &str,
    search_raw: &str,
    replace_raw: &str,
    block_index: usize,
) -> (String, PatchBlockResult) {
    let orig_norm = clean_invisible_chars(original);
    let had_nl = orig_norm.ends_with('\n');
    let search_clean = clean_invisible_chars(search_raw)
        .trim_matches('\n')
        .to_string();
    let replace_clean = clean_invisible_chars(replace_raw)
        .trim_matches('\n')
        .to_string();

    if search_clean.trim().is_empty() {
        return (
            orig_norm,
            PatchBlockResult {
                block_index,
                status: PatchStatus::Failed,
                algo_used: 0,
                matched_line_start: 0,
                matched_line_end: 0,
                detail: "SEARCH block is empty.".into(),
                raw_search: search_clean,
                raw_replace: replace_clean,
                enabled: false,
                error_type: Some("syntax_violation".into()),
            },
        );
    }

    let orig_lines: Vec<String> = orig_norm.lines().map(|s| s.to_string()).collect();
    let search_lines: Vec<String> = search_clean.lines().map(|s| s.to_string()).collect();
    let replace_lines: Vec<String> = if replace_clean.is_empty() {
        Vec::new()
    } else {
        replace_clean.lines().map(|s| s.to_string()).collect()
    };

    // Upgrade 1: Run strict SEARCH matching FIRST before AlreadyApplied check
    let strict_hits = find_all_strict_matches(&orig_lines, &search_lines);
    if strict_hits.len() > 1 {
        let locs = format_match_locations(&strict_hits);
        return (
            orig_norm,
            PatchBlockResult {
                block_index,
                status: PatchStatus::ReviewRequired,
                algo_used: 1,
                matched_line_start: strict_hits[0].0 + 1,
                matched_line_end: strict_hits[0].1,
                detail: format!(
                    "Ambiguous: SEARCH matches {} locations (lines {}). Add surrounding context.",
                    strict_hits.len(),
                    locs
                ),
                raw_search: search_clean,
                raw_replace: replace_clean,
                enabled: false,
                error_type: Some("ambiguous_match".into()),
            },
        );
    }
    if let Some(&(ms, me)) = strict_hits.first() {
        let rep = apply_auto_indent(&orig_lines[ms..me], &search_lines, &replace_lines);
        let next = replace_line_span(&orig_lines, ms, me, rep, had_nl);
        return (
            next,
            PatchBlockResult {
                block_index,
                status: PatchStatus::PatchExactReady,
                algo_used: 1,
                matched_line_start: ms + 1,
                matched_line_end: me,
                detail: format!("Exact match (Algo 1) at lines {}-{}.", ms + 1, me),
                raw_search: search_clean,
                raw_replace: replace_clean,
                enabled: true,
                error_type: None,
            },
        );
    }

    // Upgrade 4: Line-Number Prefix Stripper (when 100% of non-empty SEARCH lines have `481 | `)
    if let Some(stripped_search) = try_strip_line_number_prefixes(&search_lines) {
        let stripped_hits = find_all_strict_matches(&orig_lines, &stripped_search);
        if stripped_hits.len() == 1 {
            let (ms, me) = stripped_hits[0];
            let effective_replace =
                try_strip_line_number_prefixes(&replace_lines).unwrap_or_else(|| replace_lines.clone());
            let rep = apply_auto_indent(&orig_lines[ms..me], &stripped_search, &effective_replace);
            let next = replace_line_span(&orig_lines, ms, me, rep, had_nl);
            return (
                next,
                PatchBlockResult {
                    block_index,
                    status: PatchStatus::PatchExactReady,
                    algo_used: 1,
                    matched_line_start: ms + 1,
                    matched_line_end: me,
                    detail: format!(
                        "Matched after stripping line-number prefixes (Algo 1) at lines {}-{}.",
                        ms + 1,
                        me
                    ),
                    raw_search: search_clean,
                    raw_replace: replace_clean,
                    enabled: true,
                    error_type: None,
                },
            );
        }
    }

    // Upgrade 5: Algo 1.5 Boundary Blank-Line Drift (trim 1-2 stray blank lines at boundaries)
    let raw_search_untrimmed: Vec<String> =
        clean_invisible_chars(search_raw).lines().map(|s| s.to_string()).collect();
    if let Some(trimmed_search) = trim_boundary_blank_lines(&raw_search_untrimmed, 2) {
        let drift_hits = find_all_strict_matches(&orig_lines, &trimmed_search);
        if drift_hits.len() == 1 {
            let (ms, me) = drift_hits[0];
            let rep = apply_auto_indent(&orig_lines[ms..me], &trimmed_search, &replace_lines);
            let next = replace_line_span(&orig_lines, ms, me, rep, had_nl);
            return (
                next,
                PatchBlockResult {
                    block_index,
                    status: PatchStatus::PatchExactReady,
                    algo_used: 15,
                    matched_line_start: ms + 1,
                    matched_line_end: me,
                    detail: format!(
                        "Matched with boundary blank-line trim (Algo 1.5) at lines {}-{}.",
                        ms + 1,
                        me
                    ),
                    raw_search: search_clean,
                    raw_replace: replace_clean,
                    enabled: true,
                    error_type: None,
                },
            );
        }
    }

    // Upgrade 1 (second half): Only mark AlreadyApplied when SEARCH matched 0 AND REPLACE matches uniquely 1
    if !replace_lines.is_empty() && replace_clean.trim() != search_clean.trim() {
        let rep_hits = find_all_strict_matches(&orig_lines, &replace_lines);
        if rep_hits.len() == 1 {
            let (rs, re) = rep_hits[0];
            return (
                orig_norm,
                PatchBlockResult {
                    block_index,
                    status: PatchStatus::AlreadyApplied,
                    algo_used: 9,
                    matched_line_start: rs + 1,
                    matched_line_end: re,
                    detail: format!("Already synced at lines {}-{}.", rs + 1, re),
                    raw_search: search_clean,
                    raw_replace: replace_clean,
                    enabled: false,
                    error_type: None,
                },
            );
        }
    }

    // Algo 2: Syntax/punctuation tolerant matching
    let tol_hits = find_all_tolerant_matches(&orig_lines, &search_lines, false);
    if tol_hits.len() > 1 {
        let locs = format_match_locations(&tol_hits);
        return (
            orig_norm,
            PatchBlockResult {
                block_index,
                status: PatchStatus::ReviewRequired,
                algo_used: 2,
                matched_line_start: tol_hits[0].0 + 1,
                matched_line_end: tol_hits[0].1,
                detail: format!(
                    "Ambiguous (Algo 2): matches {} locations (lines {}).",
                    tol_hits.len(),
                    locs
                ),
                raw_search: search_clean,
                raw_replace: replace_clean,
                enabled: false,
                error_type: Some("ambiguous_match".into()),
            },
        );
    }
    if let Some(&(ms, me)) = tol_hits.first() {
        let rep = apply_auto_indent(&orig_lines[ms..me], &search_lines, &replace_lines);
        let next = replace_line_span(&orig_lines, ms, me, rep, had_nl);
        return (
            next,
            PatchBlockResult {
                block_index,
                status: PatchStatus::ReviewRequired,
                algo_used: 2,
                matched_line_start: ms + 1,
                matched_line_end: me,
                detail: format!(
                    "Tolerant match (Algo 2) at lines {}-{}. Please review Diff.",
                    ms + 1,
                    me
                ),
                raw_search: search_clean,
                raw_replace: replace_clean,
                enabled: true,
                error_type: None,
            },
        );
    }

    // Upgrade 6: Algo 2.5 Unicode Typography Normalization
    let uni_hits = find_all_tolerant_matches(&orig_lines, &search_lines, true);
    if uni_hits.len() > 1 {
        let locs = format_match_locations(&uni_hits);
        return (
            orig_norm,
            PatchBlockResult {
                block_index,
                status: PatchStatus::ReviewRequired,
                algo_used: 25,
                matched_line_start: uni_hits[0].0 + 1,
                matched_line_end: uni_hits[0].1,
                detail: format!(
                    "Ambiguous (Algo 2.5): matches {} locations (lines {}).",
                    uni_hits.len(),
                    locs
                ),
                raw_search: search_clean,
                raw_replace: replace_clean,
                enabled: false,
                error_type: Some("ambiguous_match".into()),
            },
        );
    }
    if let Some(&(ms, me)) = uni_hits.first() {
        let rep_norm: Vec<String> = replace_lines
            .iter()
            .map(|l| normalize_unicode_typography(l))
            .collect();
        let rep = apply_auto_indent(&orig_lines[ms..me], &search_lines, &rep_norm);
        let next = replace_line_span(&orig_lines, ms, me, rep, had_nl);
        return (
            next,
            PatchBlockResult {
                block_index,
                status: PatchStatus::ReviewRequired,
                algo_used: 25,
                matched_line_start: ms + 1,
                matched_line_end: me,
                detail: format!(
                    "Unicode typography normalized match (Algo 2.5) at lines {}-{}. Please review Diff.",
                    ms + 1,
                    me
                ),
                raw_search: search_clean,
                raw_replace: replace_clean,
                enabled: true,
                error_type: None,
            },
        );
    }

    (
        orig_norm,
        PatchBlockResult {
            block_index,
            status: PatchStatus::Failed,
            algo_used: 0,
            matched_line_start: 0,
            matched_line_end: 0,
            detail: "No matching SEARCH block found on disk.".into(),
            raw_search: search_clean,
            raw_replace: replace_clean,
            enabled: false,
            error_type: Some("no_match".into()),
        },
    )
}

pub fn refresh_item_diff_cache(item: &mut RestoreItem) {
    let (lines, stats) = build_structured_diff(&item.original_content, &item.final_content);
    item.hunk_indices = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.kind == DiffLineKind::Hunk)
        .map(|(i, _)| i)
        .collect();
    item.cached_sbs = build_side_by_side_rows(&lines);
    item.cached_diff = lines;
    item.diff_stats = stats;
}

pub fn rebuild_item_from_blocks(item: &mut RestoreItem) {
    if !item.is_patch || item.block_results.is_empty() {
        refresh_item_diff_cache(item);
        return;
    }

    let exists = !item.is_new_file;
    let mut working = item.original_content.clone();
    let old_blocks = item.block_results.clone();
    let mut next_blocks = Vec::with_capacity(old_blocks.len());

    for blk in old_blocks {
        if !blk.enabled {
            next_blocks.push(blk);
            continue;
        }
        let (next_txt, mut res) =
            apply_single_patch_block(&working, &blk.raw_search, &blk.raw_replace, blk.block_index);
        res.enabled = blk.enabled && res.status != PatchStatus::Failed;
        working = next_txt;
        next_blocks.push(res);
    }

    item.block_results = next_blocks;
    item.final_content = working;
    recalculate_patch_status(item, exists);
    refresh_item_diff_cache(item);
}

pub fn scan_payload_against_project(
    project_root: &Path,
    raw_payload: &str,
) -> (Vec<RestoreItem>, usize, Vec<String>) {
    let (ops, heal_fixes) = parse_ai_payload(raw_payload);
    let mut map: BTreeMap<String, RestoreItem> = BTreeMap::new();
    let mut warnings = Vec::new();

    for op in ops {
        let rel = match &op {
            ParsedOp::Full { rel_path, .. } | ParsedOp::Patch { rel_path, .. } => rel_path.clone(),
        };
        let Some(target_path) = resolve_safe_subpath(project_root, &rel) else {
            warnings.push(format!("Rejected unsafe path: {}", rel));
            continue;
        };

        let key = rel.to_lowercase();
        let exists = target_path.is_file();

        let item = map.entry(key).or_insert_with(|| {
            let orig = if exists {
                read_file_safely(&target_path).unwrap_or_default()
            } else {
                String::new()
            };
            let sha = compute_text_sha256(&orig);
            RestoreItem {
                target_path: target_path.clone(),
                rel_path: rel.clone(),
                original_content: orig.clone(),
                final_content: orig,
                source_sha256: sha,
                is_patch: false,
                is_new_file: !exists,
                ambiguous_sequence: false,
                op_count: 0,
                status: PatchStatus::FullFileReady,
                selected: true,
                note: String::new(),
                block_results: Vec::new(),
                cached_diff: Vec::new(),
                cached_sbs: Vec::new(),
                diff_stats: DiffStats::default(),
                hunk_indices: Vec::new(),
            }
        });

        if item.op_count > 0 {
            item.ambiguous_sequence = true;
        }
        item.op_count += 1;

        match op {
            ParsedOp::Full { content, .. } => {
                item.final_content = content;
                if let Some((err, _)) = validate_code_sanity_with_original(
                    &item.rel_path,
                    &item.original_content,
                    &item.final_content,
                ) {
                    item.status = PatchStatus::Failed;
                    item.note = err;
                } else if exists
                    && item.original_content.trim() == item.final_content.trim()
                    && !item.ambiguous_sequence
                {
                    item.status = PatchStatus::AlreadyApplied;
                    item.note = "File on disk already matches AI output.".into();
                } else if item.ambiguous_sequence {
                    item.status = PatchStatus::ReviewRequired;
                    item.note = "Multiple overlapping operations on same file — review Diff.".into();
                } else {
                    item.status = PatchStatus::FullFileReady;
                    item.note = if item.is_new_file {
                        "Create new file".into()
                    } else {
                        "Overwrite full file".into()
                    };
                }
            }
            ParsedOp::Patch {
                blocks,
                had_malformed_block,
                ..
            } => {
                item.is_patch = true;
                if !exists && item.final_content.is_empty() {
                    item.status = PatchStatus::FailedNoFile;
                    item.note = "Cannot patch because file does not exist on disk.".into();
                    continue;
                }
                if blocks.is_empty() || had_malformed_block {
                    if blocks.is_empty() {
                        item.status = PatchStatus::Failed;
                        item.note = "No valid SEARCH/REPLACE blocks found (syntax_violation).".into();
                        continue;
                    }
                }
                let mut working = item.final_content.clone();
                for (s_blk, r_blk) in blocks {
                    let b_idx = item.block_results.len() + 1;
                    let (next_txt, res) = apply_single_patch_block(&working, &s_blk, &r_blk, b_idx);
                    working = next_txt;
                    item.block_results.push(res);
                }
                item.final_content = working;
                recalculate_patch_status(item, exists);
            }
        }
        item.selected = item.status.auto_select();
    }

    let mut items: Vec<RestoreItem> = map.into_values().collect();
    for it in &mut items {
        refresh_item_diff_cache(it);
    }

    (items, heal_fixes, warnings)
}

fn recalculate_patch_status(item: &mut RestoreItem, exists: bool) {
    if let Some((err, _)) = validate_code_sanity_with_original(
        &item.rel_path,
        &item.original_content,
        &item.final_content,
    ) {
        item.status = PatchStatus::Failed;
        item.note = err;
        return;
    }
    let total = item.block_results.len();
    let failed = item
        .block_results
        .iter()
        .filter(|b| b.status == PatchStatus::Failed)
        .count();
    let synced = item
        .block_results
        .iter()
        .filter(|b| b.status == PatchStatus::AlreadyApplied)
        .count();
    let review = item
        .block_results
        .iter()
        .filter(|b| b.status == PatchStatus::ReviewRequired)
        .count();
    let exact_enabled = item
        .block_results
        .iter()
        .filter(|b| b.enabled && b.status == PatchStatus::PatchExactReady)
        .count();
    let enabled_total = item.block_results.iter().filter(|b| b.enabled).count();

    if total == 0 || failed > 0 {
        item.status = PatchStatus::Failed;
        item.note = format!("Failed {}/{} blocks.", failed, total);
    } else if (synced == total
        || enabled_total == 0
        || (exists && item.original_content.trim() == item.final_content.trim()))
        && !item.ambiguous_sequence
        && review == 0
    {
        item.status = PatchStatus::AlreadyApplied;
        item.note = if enabled_total == 0 && synced < total {
            "All patch blocks disabled for this file.".into()
        } else {
            format!("Already synced ({}/{} blocks).", synced, total)
        };
    } else if review > 0 || item.ambiguous_sequence {
        item.status = PatchStatus::ReviewRequired;
        item.note = format!(
            "{} block(s) require review (tolerant or ambiguous match).",
            review.max(1)
        );
    } else {
        item.status = PatchStatus::PatchExactReady;
        item.note = format!("Exact match {}/{} blocks.", exact_enabled, total);
    }
}

pub fn apply_payload_hunk_level(
    project_root: &Path,
    raw_payload: &str,
    note: &str,
    opts: ApplyOptions,
) -> ApplyReport {
    let (ops, auto_healed_fixes) = parse_ai_payload(raw_payload);
    let mut failures: Vec<SurgicalFailure> = Vec::new();
    let mut commit_items: Vec<RestoreItem> = Vec::new();
    let mut applied_hunks = 0usize;
    let mut already_applied_hunks = 0usize;

    let project_paths: Vec<String> = if ops.iter().any(|op| matches!(op, ParsedOp::Patch { .. })) {
        scan_project_files(project_root, &ProjectRuleConfig::default())
            .into_iter()
            .map(|f| f.rel_path)
            .collect()
    } else {
        Vec::new()
    };

    struct DeferredFailure {
        hunk_id: String,
        rel_path: String,
        error_type: String,
        expected_search: String,
        intended_replace: String,
        is_ambiguous: bool,
    }
    let mut deferred_failures: Vec<DeferredFailure> = Vec::new();
    let mut post_apply_contents: BTreeMap<String, String> = BTreeMap::new();

    for op in ops {
        let rel = match &op {
            ParsedOp::Full { rel_path, .. } | ParsedOp::Patch { rel_path, .. } => rel_path.clone(),
        };
        let Some(target_path) = resolve_safe_subpath(project_root, &rel) else {
            failures.push(SurgicalFailure {
                hunk_id: format!("{}#H1", rel),
                file_path: rel,
                error_type: "unsafe_path".into(),
                expected_search: None,
                intended_replace: None,
                truncated: false,
                hint: Some("Path escapes project root or uses reserved device name.".into()),
                similar_paths: Vec::new(),
                candidates: Vec::new(),
            });
            continue;
        };

        let exists = target_path.is_file();
        let orig = if exists {
            read_file_safely(&target_path).unwrap_or_default()
        } else {
            String::new()
        };
        let sha = compute_text_sha256(&orig);

        match op {
            ParsedOp::Full { content, .. } => {
                if let Some((err, code)) = validate_code_sanity_with_original(&rel, &orig, &content)
                {
                    failures.push(SurgicalFailure {
                        hunk_id: format!("{}#FULL", rel),
                        file_path: rel,
                        error_type: code.into(),
                        expected_search: None,
                        intended_replace: None,
                        truncated: false,
                        hint: Some(err),
                        similar_paths: Vec::new(),
                        candidates: Vec::new(),
                    });
                    continue;
                }
                if exists && orig.trim() == content.trim() {
                    already_applied_hunks += 1;
                    continue;
                }
                applied_hunks += 1;
                post_apply_contents.insert(rel.clone(), content.clone());
                commit_items.push(RestoreItem {
                    target_path,
                    rel_path: rel,
                    original_content: orig,
                    final_content: content,
                    source_sha256: sha,
                    is_patch: false,
                    is_new_file: !exists,
                    ambiguous_sequence: false,
                    op_count: 1,
                    status: PatchStatus::FullFileReady,
                    selected: true,
                    note: "Full file".into(),
                    block_results: Vec::new(),
                    cached_diff: Vec::new(),
                    cached_sbs: Vec::new(),
                    diff_stats: DiffStats::default(),
                    hunk_indices: Vec::new(),
                });
            }
            ParsedOp::Patch {
                blocks,
                had_malformed_block,
                ..
            } => {
                if !exists {
                    let similar_paths = find_similar_paths(&rel, &project_paths, 2);
                    failures.push(SurgicalFailure {
                        hunk_id: format!("{}#H1", rel),
                        file_path: rel,
                        error_type: "file_not_found".into(),
                        expected_search: None,
                        intended_replace: None,
                        truncated: false,
                        hint: Some("Target file does not exist on disk.".into()),
                        similar_paths,
                        candidates: Vec::new(),
                    });
                    continue;
                }
                if blocks.is_empty() {
                    failures.push(SurgicalFailure {
                        hunk_id: format!("{}#H1", rel),
                        file_path: rel,
                        error_type: "syntax_violation".into(),
                        expected_search: None,
                        intended_replace: None,
                        truncated: false,
                        hint: Some(
                            "Missing separator or malformed SEARCH/REPLACE markers.".into(),
                        ),
                        similar_paths: Vec::new(),
                        candidates: Vec::new(),
                    });
                    continue;
                }
                if had_malformed_block {
                    failures.push(SurgicalFailure {
                        hunk_id: format!("{}#SYNTAX", rel),
                        file_path: rel.clone(),
                        error_type: "syntax_violation".into(),
                        expected_search: None,
                        intended_replace: None,
                        truncated: false,
                        hint: Some("One or more SEARCH/REPLACE blocks had missing markers.".into()),
                        similar_paths: Vec::new(),
                        candidates: Vec::new(),
                    });
                }

                let mut working = post_apply_contents
                    .get(&rel)
                    .cloned()
                    .unwrap_or_else(|| orig.clone());
                let mut file_applied_hunks = 0usize;
                let mut file_failed_deferred: Vec<DeferredFailure> = Vec::new();
                let mut block_results = Vec::new();

                for (idx, (s_blk, r_blk)) in blocks.into_iter().enumerate() {
                    let b_idx = idx + 1;
                    let hunk_id = format!("{}#H{}", rel, b_idx);
                    let (next_txt, res) = apply_single_patch_block(&working, &s_blk, &r_blk, b_idx);

                    let allowed = match res.status {
                        PatchStatus::PatchExactReady => true,
                        PatchStatus::AlreadyApplied => {
                            already_applied_hunks += 1;
                            block_results.push(res);
                            continue;
                        }
                        PatchStatus::ReviewRequired => {
                            let is_fuzzy_algo = res.algo_used == 2 || res.algo_used == 25;
                            let is_ambiguous =
                                res.error_type.as_deref() == Some("ambiguous_match");
                            is_fuzzy_algo && !is_ambiguous && opts.allow_fuzzy
                        }
                        _ => false,
                    };

                    if allowed {
                        if let Some((err, code)) =
                            validate_code_sanity_with_original(&rel, &working, &next_txt)
                        {
                            failures.push(SurgicalFailure {
                                hunk_id,
                                file_path: rel.clone(),
                                error_type: code.into(),
                                expected_search: None,
                                intended_replace: None,
                                truncated: false,
                                hint: Some(err),
                                similar_paths: Vec::new(),
                                candidates: Vec::new(),
                            });
                            continue;
                        }
                        working = next_txt;
                        file_applied_hunks += 1;
                        block_results.push(res);
                    } else {
                        let is_ambiguous = res.error_type.as_deref() == Some("ambiguous_match");
                        let error_type = res
                            .error_type
                            .clone()
                            .unwrap_or_else(|| "no_match".to_string());
                        file_failed_deferred.push(DeferredFailure {
                            hunk_id,
                            rel_path: rel.clone(),
                            error_type,
                            expected_search: res.raw_search.clone(),
                            intended_replace: res.raw_replace.clone(),
                            is_ambiguous,
                        });
                        block_results.push(res);
                    }
                }

                // Atomic-file mode rejects the entire file if any hunk failed
                let should_commit_file = file_applied_hunks > 0
                    && (!opts.atomic_file || file_failed_deferred.is_empty());

                if should_commit_file {
                    if let Some((err, code)) =
                        validate_code_sanity_with_original(&rel, &orig, &working)
                    {
                        failures.push(SurgicalFailure {
                            hunk_id: format!("{}#SANITY", rel),
                            file_path: rel.clone(),
                            error_type: code.into(),
                            expected_search: None,
                            intended_replace: None,
                            truncated: false,
                            hint: Some(err),
                            similar_paths: Vec::new(),
                            candidates: Vec::new(),
                        });
                        post_apply_contents.insert(rel.clone(), orig.clone());
                    } else {
                        applied_hunks += file_applied_hunks;
                        post_apply_contents.insert(rel.clone(), working.clone());
                        commit_items.push(RestoreItem {
                            target_path,
                            rel_path: rel.clone(),
                            original_content: orig,
                            final_content: working,
                            source_sha256: sha,
                            is_patch: true,
                            is_new_file: false,
                            ambiguous_sequence: false,
                            op_count: 1,
                            status: PatchStatus::PatchExactReady,
                            selected: true,
                            note: format!("Applied {} hunk(s)", file_applied_hunks),
                            block_results,
                            cached_diff: Vec::new(),
                            cached_sbs: Vec::new(),
                            diff_stats: DiffStats::default(),
                            hunk_indices: Vec::new(),
                        });
                    }
                } else {
                    post_apply_contents.insert(rel.clone(), orig);
                }

                deferred_failures.extend(file_failed_deferred);
            }
        }
    }

    let mut tx_id = None;
    let mut applied_files = 0usize;
    let mut applied_file_paths = Vec::new();

    if !commit_items.is_empty() {
        if opts.dry_run {
            applied_files = commit_items.len();
            if opts.verbose {
                applied_file_paths = commit_items.iter().map(|i| i.rel_path.clone()).collect();
            }
        } else {
            let outcome = commit_transaction(project_root, &mut commit_items, note);
            applied_files = outcome.committed_count;
            if let Some(mf) = outcome.manifest {
                tx_id = Some(mf.transaction_id);
                if opts.verbose {
                    applied_file_paths = mf.files.into_iter().map(|f| f.rel_path).collect();
                }
            }
            for item in &commit_items {
                if item.status == PatchStatus::StaleSource {
                    let disk_lines: Vec<String> = read_file_safely(&item.target_path)
                        .unwrap_or_default()
                        .lines()
                        .map(|s| s.to_string())
                        .collect();
                    let first_search = item
                        .block_results
                        .first()
                        .map(|b| b.raw_search.as_str())
                        .unwrap_or("");
                    let candidates = locate_fuzzy_candidates(&disk_lines, first_search, 1);
                    failures.push(SurgicalFailure {
                        hunk_id: format!("{}#STALE", item.rel_path),
                        file_path: item.rel_path.clone(),
                        error_type: "stale_source".into(),
                        expected_search: None,
                        intended_replace: None,
                        truncated: false,
                        hint: Some("File changed on disk between scan and commit.".into()),
                        similar_paths: Vec::new(),
                        candidates,
                    });
                }
            }
        }
    }

    // Run fuzzy_locator ONLY on failed hunks against POST-APPLY disk lines
    for df in deferred_failures {
        let post_text = if !opts.dry_run {
            resolve_safe_subpath(project_root, &df.rel_path)
                .and_then(|p| read_file_safely(&p))
                .or_else(|| post_apply_contents.get(&df.rel_path).cloned())
                .unwrap_or_default()
        } else {
            post_apply_contents
                .get(&df.rel_path)
                .cloned()
                .unwrap_or_default()
        };
        let post_lines: Vec<String> = post_text.lines().map(|s| s.to_string()).collect();

        let candidates = if df.is_ambiguous {
            let s_lines: Vec<String> = df.expected_search.lines().map(|s| s.to_string()).collect();
            let hits = find_all_strict_matches(&post_lines, &s_lines);
            if hits.len() >= 2 {
                build_ambiguous_candidates(&post_lines, &hits)
            } else {
                locate_fuzzy_candidates(&post_lines, &df.expected_search, 2)
            }
        } else {
            locate_fuzzy_candidates(&post_lines, &df.expected_search, 1)
        };

        let (exp_s, trunc_s) = truncate_snippet(&df.expected_search);
        let (int_r, trunc_r) = truncate_snippet(&df.intended_replace);
        failures.push(SurgicalFailure {
            hunk_id: df.hunk_id,
            file_path: df.rel_path,
            error_type: df.error_type,
            expected_search: Some(exp_s),
            intended_replace: Some(int_r),
            truncated: trunc_s || trunc_r,
            hint: None,
            similar_paths: Vec::new(),
            candidates,
        });
    }

    let failed_hunks_count = failures.len();
    let status = if failed_hunks_count == 0 {
        if opts.dry_run {
            "dry_run_ok"
        } else {
            "success"
        }
    } else if applied_hunks > 0 {
        "partial_failure"
    } else {
        "failed"
    };

    ApplyReport {
        schema_version: 1,
        status: status.to_string(),
        tx_id,
        applied_files,
        applied_hunks,
        already_applied_hunks,
        failed_hunks_count,
        auto_healed_fixes,
        applied_file_paths,
        failures,
    }
}

pub fn generate_unified_diff(rel_path: &str, old: &str, new: &str) -> String {
    let diff = TextDiff::from_lines(old, new);
    diff.unified_diff()
        .context_radius(4)
        .header(
            &format!("a/{} (Current Disk)", rel_path),
            &format!("b/{} (After AI Patch)", rel_path),
        )
        .to_string()
}

pub fn build_structured_diff(old: &str, new: &str) -> (Vec<DiffLine>, DiffStats) {
    if old == new {
        return (Vec::new(), DiffStats::default());
    }
    let diff = TextDiff::from_lines(old, new);
    let mut lines = Vec::new();
    let mut stats = DiffStats::default();

    for group in diff.grouped_ops(4) {
        if let (Some(first), Some(last)) = (group.first(), group.last()) {
            let old_start = first.old_range().start;
            let old_end = last.old_range().end;
            let new_start = first.new_range().start;
            let new_end = last.new_range().end;
            let old_len = old_end.saturating_sub(old_start);
            let new_len = new_end.saturating_sub(new_start);
            lines.push(DiffLine {
                kind: DiffLineKind::Hunk,
                old_line: None,
                new_line: None,
                text: format!(
                    "@@ -{},{} +{},{} @@",
                    old_start + 1,
                    old_len,
                    new_start + 1,
                    new_len
                ),
                inline_spans: Vec::new(),
            });
        }

        for op in &group {
            for change in diff.iter_inline_changes(op) {
                let kind = match change.tag() {
                    ChangeTag::Insert => {
                        stats.added += 1;
                        DiffLineKind::Added
                    }
                    ChangeTag::Delete => {
                        stats.removed += 1;
                        DiffLineKind::Removed
                    }
                    ChangeTag::Equal => DiffLineKind::Context,
                };
                let mut full_text = String::new();
                let mut spans = Vec::new();
                for &(emphasized, value) in change.values() {
                    let clean_v = value.trim_end_matches(['\n', '\r']);
                    if !clean_v.is_empty() {
                        full_text.push_str(clean_v);
                        if kind != DiffLineKind::Context {
                            spans.push(InlineSpan {
                                text: clean_v.to_string(),
                                emphasized,
                            });
                        }
                    }
                }
                lines.push(DiffLine {
                    kind,
                    old_line: change.old_index().map(|i| i + 1),
                    new_line: change.new_index().map(|i| i + 1),
                    text: full_text,
                    inline_spans: spans,
                });
            }
        }
    }

    (lines, stats)
}

pub fn build_side_by_side_rows(lines: &[DiffLine]) -> Vec<SideBySideRow> {
    let mut rows = Vec::with_capacity(lines.len());
    let mut i = 0usize;

    while i < lines.len() {
        match lines[i].kind {
            DiffLineKind::Hunk => {
                rows.push(SideBySideRow {
                    is_hunk: true,
                    hunk_text: lines[i].text.clone(),
                    left_line: None,
                    left_text: String::new(),
                    left_kind: DiffLineKind::Hunk,
                    left_spans: Vec::new(),
                    right_line: None,
                    right_text: String::new(),
                    right_kind: DiffLineKind::Hunk,
                    right_spans: Vec::new(),
                });
                i += 1;
            }
            DiffLineKind::Context => {
                rows.push(SideBySideRow {
                    is_hunk: false,
                    hunk_text: String::new(),
                    left_line: lines[i].old_line,
                    left_text: lines[i].text.clone(),
                    left_kind: DiffLineKind::Context,
                    left_spans: Vec::new(),
                    right_line: lines[i].new_line,
                    right_text: lines[i].text.clone(),
                    right_kind: DiffLineKind::Context,
                    right_spans: Vec::new(),
                });
                i += 1;
            }
            DiffLineKind::Removed | DiffLineKind::Added => {
                let mut dels = Vec::new();
                let mut adds = Vec::new();
                while i < lines.len()
                    && matches!(lines[i].kind, DiffLineKind::Removed | DiffLineKind::Added)
                {
                    if lines[i].kind == DiffLineKind::Removed {
                        dels.push(&lines[i]);
                    } else {
                        adds.push(&lines[i]);
                    }
                    i += 1;
                }
                let pair_len = dels.len().max(adds.len());
                for k in 0..pair_len {
                    let l = dels.get(k).copied();
                    let r = adds.get(k).copied();
                    rows.push(SideBySideRow {
                        is_hunk: false,
                        hunk_text: String::new(),
                        left_line: l.and_then(|x| x.old_line),
                        left_text: l.map(|x| x.text.clone()).unwrap_or_default(),
                        left_kind: l.map(|x| x.kind).unwrap_or(DiffLineKind::Context),
                        left_spans: l.map(|x| x.inline_spans.clone()).unwrap_or_default(),
                        right_line: r.and_then(|x| x.new_line),
                        right_text: r.map(|x| x.text.clone()).unwrap_or_default(),
                        right_kind: r.map(|x| x.kind).unwrap_or(DiffLineKind::Context),
                        right_spans: r.map(|x| x.inline_spans.clone()).unwrap_or_default(),
                    });
                }
            }
        }
    }
    rows
}

pub fn build_surgical_fix_prompt(items: &[&RestoreItem]) -> String {
    let mut failures = Vec::new();
    for item in items {
        let disk_lines: Vec<String> = item
            .original_content
            .lines()
            .map(|s| s.to_string())
            .collect();
        let failed_blocks: Vec<&PatchBlockResult> = item
            .block_results
            .iter()
            .filter(|b| {
                b.status == PatchStatus::Failed
                    || b.status == PatchStatus::FailedNoFile
                    || (b.status == PatchStatus::ReviewRequired && !b.enabled)
            })
            .collect();

        if failed_blocks.is_empty() && item.status.is_failed() {
            failures.push(SurgicalFailure {
                hunk_id: format!("{}#H1", item.rel_path),
                file_path: item.rel_path.clone(),
                error_type: if item.status == PatchStatus::FailedNoFile {
                    "file_not_found".into()
                } else {
                    "syntax_violation".into()
                },
                expected_search: None,
                intended_replace: None,
                truncated: false,
                hint: Some(item.note.clone()),
                similar_paths: Vec::new(),
                candidates: Vec::new(),
            });
            continue;
        }

        for b in failed_blocks {
            let candidates = locate_fuzzy_candidates(&disk_lines, &b.raw_search, 2);
            let (exp_s, ts) = truncate_snippet(&b.raw_search);
            let (int_r, tr) = truncate_snippet(&b.raw_replace);
            failures.push(SurgicalFailure {
                hunk_id: format!("{}#H{}", item.rel_path, b.block_index),
                file_path: item.rel_path.clone(),
                error_type: b.error_type.clone().unwrap_or_else(|| "no_match".into()),
                expected_search: Some(exp_s),
                intended_replace: Some(int_r),
                truncated: ts || tr,
                hint: Some(b.detail.clone()),
                similar_paths: Vec::new(),
                candidates,
            });
        }
    }

    let json = serde_json::to_string_pretty(&failures).unwrap_or_else(|_| "[]".into());
    format!(
        "Surgical Patch Fix Request (ONLY re-emit failed hunks below using exact disk context; do NOT include line-number prefixes in SEARCH/REPLACE):\n\n{}\n",
        json
    )
}

fn find_candidate_windows(
    all_lines: &[&str],
    failed_blocks: &[&PatchBlockResult],
) -> Vec<(usize, usize)> {
    let total = all_lines.len();
    let mut raw_windows: Vec<(usize, usize)> = vec![(0, total.min(60))];

    for blk in failed_blocks {
        let anchors: Vec<&str> = blk
            .raw_search
            .lines()
            .map(|l| l.trim())
            .filter(|l| l.len() >= 6)
            .collect();
        let probes: Vec<&str> = if anchors.len() <= 2 {
            anchors
        } else {
            vec![anchors[0], anchors[anchors.len() / 2], *anchors.last().unwrap()]
        };

        for probe in probes {
            for (idx, line) in all_lines.iter().enumerate() {
                if line.trim().contains(probe) {
                    let start = idx.saturating_sub(25);
                    let end = (idx + 30).min(total);
                    raw_windows.push((start, end));
                    break;
                }
            }
        }
    }

    raw_windows.sort_by_key(|w| w.0);
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (s, e) in raw_windows {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 + 5 {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }
    merged
}

pub fn build_ai_fix_prompt(items: &[&RestoreItem]) -> String {
    let sep = concat!("==", "==");
    let mut out = String::new();
    out.push_str(
        "Some PATCH blocks did not match the current source on disk.\n\
         Review the actual numbered file context below and re-emit only the failed files.\n\n",
    );

    for item in items {
        out.push_str(&format!(
            "=== FAILED FILE: {} [{}] ===\nReason: {}\n",
            item.rel_path,
            item.status.badge(),
            item.note
        ));

        let failed_blocks: Vec<&PatchBlockResult> = item
            .block_results
            .iter()
            .filter(|b| {
                b.status == PatchStatus::Failed
                    || b.status == PatchStatus::FailedNoFile
                    || (b.status == PatchStatus::ReviewRequired && !b.enabled)
            })
            .collect();

        if !failed_blocks.is_empty() {
            out.push_str("\nFailed SEARCH blocks:\n");
            for b in &failed_blocks {
                out.push_str(&format!(
                    "- Block #{}: {}\n{f}\n{}\n{f}\n",
                    b.block_index,
                    b.detail,
                    b.raw_search,
                    f = FENCE_STR
                ));
            }
        }

        if !item.original_content.is_empty() {
            let all_lines: Vec<&str> = item.original_content.lines().collect();
            out.push_str(&format!("\nCurrent content on disk:\n{}\n", FENCE_STR));
            if all_lines.len() <= 400 {
                for (idx, line) in all_lines.iter().enumerate() {
                    out.push_str(&format!("{:>4} | {}\n", idx + 1, line));
                }
            } else {
                let windows = find_candidate_windows(&all_lines, &failed_blocks);
                let mut prev_end = 0usize;
                for (ws, we) in windows {
                    if ws > prev_end {
                        out.push_str(&format!(
                            "... (omitted lines {}-{}) ...\n",
                            prev_end + 1,
                            ws
                        ));
                    }
                    for idx in ws..we {
                        out.push_str(&format!("{:>4} | {}\n", idx + 1, all_lines[idx]));
                    }
                    prev_end = we;
                }
                if prev_end < all_lines.len() {
                    out.push_str(&format!(
                        "... (omitted lines {}-{}) ...\n",
                        prev_end + 1,
                        all_lines.len()
                    ));
                }
            }
            out.push_str(&format!("{}\n\n", FENCE_STR));
        } else {
            out.push_str("\n(File does not currently exist or is empty on disk.)\n\n");
        }
    }

    out.push_str(&format!(
        "RESPONSE FORMAT REQUIREMENTS:\n\
         - Do NOT include line-number prefixes inside SEARCH/REPLACE.\n\
         - Use {tp} <relative/path>@@ with blocks:\n\
         {ms}\n\
         [verbatim original lines from disk above]\n\
         {sep}\n\
         [complete replacement code]\n\
         {mr}\n\
         - Or for full file creation/replacement, use {ts} <relative/path>@@ ... {te} <relative/path>@@.\n",
        tp = TAG_PATCH,
        ms = MARKER_SEARCH,
        sep = sep,
        mr = MARKER_REPLACE,
        ts = TAG_START,
        te = TAG_END,
    ));

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn test_parse_exact_and_already_applied() {
        let sep = concat!("==", "==");
        let payload = format!(
            "`{tp} src/demo.rs@@`\n{ms}\nfn a() {{\n    println!(\"old\");\n}}\n{sep}\nfn a() {{\n    println!(\"new\");\n}}\n{mr}\n",
            tp = TAG_PATCH,
            ms = MARKER_SEARCH,
            sep = sep,
            mr = MARKER_REPLACE
        );
        let (ops, fixes) = parse_ai_payload(&payload);
        assert_eq!(fixes, 1);
        assert_eq!(ops.len(), 1);
        if let ParsedOp::Patch { blocks, .. } = &ops[0] {
            let orig = "fn a() {\n    println!(\"old\");\n}\n";
            let (patched, res) = apply_single_patch_block(orig, &blocks[0].0, &blocks[0].1, 1);
            assert_eq!(res.status, PatchStatus::PatchExactReady);
            assert!(patched.contains("println!(\"new\")"));

            let (_, res2) = apply_single_patch_block(&patched, &blocks[0].0, &blocks[0].1, 1);
            assert_eq!(res2.status, PatchStatus::AlreadyApplied);
        } else {
            panic!("Expected Patch op");
        }
    }

    #[test]
    fn test_already_applied_ordering_fix_no_false_positive() {
        // REPLACE text already exists elsewhere in the file, AND SEARCH also still exists
        let orig = "fn first() {\n    return 1;\n}\nfn second() {\n    return 2;\n}\n";
        let search = "fn first() {\n    return 1;\n}";
        let replace = "    return 2;";
        let (next, res) = apply_single_patch_block(orig, search, replace, 1);
        assert_eq!(res.status, PatchStatus::PatchExactReady);
        assert!(!next.contains("return 1;"));
    }

    #[test]
    fn test_sep_marker_collision_with_banner_in_code() {
        let sep = concat!("==", "==");
        let payload = format!(
            "{tp} src/banner.md@@\n{ms}\nTitle\n========\nOld body\n{sep}\nTitle\n========\nNew body\n{mr}\n",
            tp = TAG_PATCH,
            ms = MARKER_SEARCH,
            sep = sep,
            mr = MARKER_REPLACE
        );
        let (ops, _) = parse_ai_payload(&payload);
        assert_eq!(ops.len(), 1);
        if let ParsedOp::Patch { blocks, .. } = &ops[0] {
            assert_eq!(blocks.len(), 1);
            assert!(blocks[0].0.contains("========"));
            assert!(blocks[0].1.contains("New body"));
            let orig = "Title\n========\nOld body\n";
            let (patched, res) = apply_single_patch_block(orig, &blocks[0].0, &blocks[0].1, 1);
            assert_eq!(res.status, PatchStatus::PatchExactReady);
            assert!(patched.contains("New body"));
        } else {
            panic!("Expected Patch op");
        }
    }

    #[test]
    fn test_ambiguous_multi_match_detection() {
        let orig = "export const A = 1;\nreturn null;\nexport const B = 2;\nreturn null;\n";
        let (next, res) = apply_single_patch_block(orig, "return null;", "return 42;", 1);
        assert_eq!(res.status, PatchStatus::ReviewRequired);
        assert_eq!(res.error_type.as_deref(), Some("ambiguous_match"));
        assert!(!res.enabled);
        assert_eq!(next, orig);
    }

    #[test]
    fn test_auto_heal_extended_conflict_markers_and_prose_guard() {
        let raw_patch = format!(
            "{f}plaintext\n{tp}   src/app.ts\n<<<<<<< ORIGINAL\nconst a = 1;\n=======\nconst a = 2;\n>>>>>>> UPDATED\n{f}\n",
            f = FENCE_STR,
            tp = TAG_PATCH
        );
        let (ops, fixes) = parse_ai_payload(&raw_patch);
        assert!(fixes >= 3);
        assert_eq!(ops.len(), 1);
        if let ParsedOp::Patch { blocks, .. } = &ops[0] {
            assert_eq!(blocks.len(), 1);
            assert_eq!(blocks[0].0, "const a = 1;");
            assert_eq!(blocks[0].1, "const a = 2;");
        } else {
            panic!("Expected Patch op");
        }

        let raw_full = format!(
            "{ts} src/new.rs@@\n{f}rust\npub fn ok() {{}}\n{f}\nHere is a short explanation of why this works.\n",
            ts = TAG_START,
            f = FENCE_STR
        );
        let (ops2, fixes2) = parse_ai_payload(&raw_full);
        assert!(fixes2 >= 1);
        if let ParsedOp::Full { content, .. } = &ops2[0] {
            assert_eq!(content, "pub fn ok() {}\n");
        } else {
            panic!("Expected Full op");
        }
    }

    #[test]
    fn test_line_number_stripper_and_unicode_and_elision_guard() {
        let orig = "fn demo() {\n    let msg = \"hello\";\n}\n";
        let (next, res) = apply_single_patch_block(
            orig,
            "  1 | fn demo() {\n  2 |     let msg = \"hello\";",
            "  1 | fn demo() {\n  2 |     let msg = \"world\";",
            1,
        );
        assert_eq!(res.status, PatchStatus::PatchExactReady);
        assert!(next.contains("\"world\""));

        let (_, res_uni) = apply_single_patch_block(
            orig,
            "    let msg = \u{201C}hello\u{201D};",
            "    let msg = \u{201C}hi\u{201D};",
            1,
        );
        assert_eq!(res_uni.status, PatchStatus::ReviewRequired);
        assert_eq!(res_uni.algo_used, 25);

        let dir = tempdir().unwrap();
        let target = dir.path().join("src.rs");
        fs::write(&target, "fn a() {}\n").unwrap();
        let elision_payload = format!(
            "{ts} src.rs@@\nfn a() {{}}\n// ... existing code ...\n{te} src.rs@@\n",
            ts = TAG_START,
            te = TAG_END
        );
        let report = apply_payload_hunk_level(
            dir.path(),
            &elision_payload,
            "test",
            ApplyOptions::default(),
        );
        assert_eq!(report.failed_hunks_count, 1);
        assert_eq!(report.failures[0].error_type, "syntax_violation");
    }

    #[test]
    fn test_hunk_level_partial_apply_updates_post_apply_line_numbers() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("calc.rs");
        let original = "fn top() {\n    let a = 1;\n}\n\nfn bottom() {\n    let b = 2;\n}\n";
        fs::write(&file, original).unwrap();

        let sep = concat!("==", "==");
        let payload = format!(
            "{tp} calc.rs@@\n\
             {ms}\nfn top() {{\n    let a = 1;\n}}\n{sep}\nfn top() {{\n    let x1 = 10;\n    let x2 = 20;\n    let a = 1;\n}}\n{mr}\n\
             {ms}\nfn bottom() {{\n    let b = 999;\n}}\n{sep}\nfn bottom() {{\n    let b = 3;\n}}\n{mr}\n",
            tp = TAG_PATCH,
            ms = MARKER_SEARCH,
            sep = sep,
            mr = MARKER_REPLACE
        );

        let report =
            apply_payload_hunk_level(dir.path(), &payload, "partial", ApplyOptions::default());
        assert_eq!(report.status, "partial_failure");
        assert_eq!(report.applied_hunks, 1);
        assert_eq!(report.failed_hunks_count, 1);
        assert!(report.tx_id.is_some());

        let disk = fs::read_to_string(&file).unwrap();
        assert!(disk.contains("let x2 = 20;"));
        // H1 inserted 2 lines, so fn bottom() shifted from line 5 to line 7
        let cand = &report.failures[0].candidates[0];
        assert!(cand.start_line >= 6 && cand.start_line <= 8);
    }
}
