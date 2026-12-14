use similar::{ChangeTag, TextDiff};
use std::collections::BTreeMap;
use std::path::Path;

use super::healer::{
    auto_heal_protocol, clean_invisible_chars, is_exact_sep_marker, is_replace_marker,
    is_search_marker, is_sep_marker, read_file_safely, validate_code_sanity, MARKER_REPLACE,
    MARKER_SEARCH, TAG_END, TAG_PATCH, TAG_START,
};
use super::history::{compute_text_sha256, resolve_safe_subpath};
pub use super::models::{DiffLine, DiffLineKind, DiffStats, SideBySideRow};
use super::models::{PatchBlockResult, PatchStatus, RestoreItem};

#[derive(Debug, Clone)]
pub enum ParsedOp {
    Full {
        rel_path: String,
        content: String,
    },
    Patch {
        rel_path: String,
        blocks: Vec<(String, String)>,
    },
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
        && slice.first().is_some_and(|l| l.trim().starts_with("```"))
        && slice.last().is_some_and(|l| l.trim().starts_with("```"))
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

fn parse_search_replace_blocks(lines: &[String]) -> Vec<(String, String)> {
    let mut blocks = Vec::new();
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
                    // Prefer exact "====" over longer banners like "========" inside code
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
                    None
                };

                if let Some(sep_pos) = chosen_sep {
                    let s_slice = strip_wrapping_fences(&body[..sep_pos]);
                    let r_slice = strip_wrapping_fences(&body[sep_pos + 1..]);
                    blocks.push((s_slice.join("\n"), r_slice.join("\n")));
                }
                i = rep_idx + 1;
                continue;
            }
        }
        i += 1;
    }
    blocks
}

pub fn parse_ai_payload(raw_text: &str) -> (Vec<ParsedOp>, usize) {
    let (healed, fix_count) = auto_heal_protocol(raw_text);
    let lines: Vec<String> = healed.lines().map(|s| s.to_string()).collect();

    enum Mode {
        Idle,
        Full { rel_path: String, buf: Vec<String> },
        Patch { rel_path: String, buf: Vec<String> },
    }

    let mut ops = Vec::new();
    let mut mode = Mode::Idle;

    let flush = |m: Mode, ops: &mut Vec<ParsedOp>| match m {
        Mode::Idle => {}
        Mode::Full { rel_path, buf } => ops.push(ParsedOp::Full {
            rel_path,
            content: sanitize_full_content(&buf),
        }),
        Mode::Patch { rel_path, buf } => ops.push(ParsedOp::Patch {
            rel_path,
            blocks: parse_search_replace_blocks(&buf),
        }),
    };

    for line in lines {
        let trimmed = line.trim();
        if let Some(path) = extract_tag_path(trimmed, TAG_START) {
            flush(mode, &mut ops);
            mode = Mode::Full {
                rel_path: path,
                buf: Vec::new(),
            };
            continue;
        }
        if let Some(path) = extract_tag_path(trimmed, TAG_PATCH) {
            flush(mode, &mut ops);
            mode = Mode::Patch {
                rel_path: path,
                buf: Vec::new(),
            };
            continue;
        }
        if trimmed.starts_with(TAG_END) && trimmed.ends_with("@@") {
            if matches!(mode, Mode::Full { .. }) {
                flush(mode, &mut ops);
                mode = Mode::Idle;
                continue;
            }
        }

        match &mut mode {
            Mode::Idle => {}
            Mode::Full { buf, .. } | Mode::Patch { buf, .. } => buf.push(line),
        }
    }
    flush(mode, &mut ops);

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

fn normalize_syntax_tolerant(line: &str) -> String {
    line.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, ',' | ';'))
        .map(|c| if matches!(c, '\'' | '`') { '"' } else { c })
        .collect()
}

fn find_all_tolerant_matches(orig: &[String], search: &[String]) -> Vec<(usize, usize)> {
    let s_ne: Vec<String> = search
        .iter()
        .map(|l| normalize_syntax_tolerant(l))
        .filter(|l| !l.is_empty())
        .collect();
    if s_ne.is_empty() {
        return Vec::new();
    }
    let o_ne: Vec<(usize, String)> = orig
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let n = normalize_syntax_tolerant(l);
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
                detail: "Khối SEARCH rỗng.".into(),
                raw_search: search_clean,
                raw_replace: replace_clean,
                enabled: false,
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
                    detail: format!("Đã đồng bộ sẵn tại dòng {}-{}.", rs + 1, re),
                    raw_search: search_clean,
                    raw_replace: replace_clean,
                    enabled: false,
                },
            );
        }
    }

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
                    "Mơ hồ: khối SEARCH khớp {} vị trí (dòng {}). Không tự vá để tránh sửa nhầm.",
                    strict_hits.len(),
                    locs
                ),
                raw_search: search_clean,
                raw_replace: replace_clean,
                enabled: false,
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
                detail: format!("Khớp chính xác (Algo 1) tại dòng {}-{}.", ms + 1, me),
                raw_search: search_clean,
                raw_replace: replace_clean,
                enabled: true,
            },
        );
    }

    let tol_hits = find_all_tolerant_matches(&orig_lines, &search_lines);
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
                    "Mơ hồ (Algo 2): khớp {} vị trí (dòng {}). Không tự vá để tránh sửa nhầm.",
                    tol_hits.len(),
                    locs
                ),
                raw_search: search_clean,
                raw_replace: replace_clean,
                enabled: false,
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
                    "Khớp linh hoạt khoảng trắng/dấu câu (Algo 2) tại dòng {}-{}. Hãy kiểm tra Diff.",
                    ms + 1,
                    me
                ),
                raw_search: search_clean,
                raw_replace: replace_clean,
                enabled: true,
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
            detail: "Không tìm thấy khối SEARCH tương ứng trên đĩa.".into(),
            raw_search: search_clean,
            raw_replace: replace_clean,
            enabled: false,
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
            warnings.push(format!("Từ chối đường dẫn không an toàn: {}", rel));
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
                if let Some(err) = validate_code_sanity(&item.rel_path, &item.final_content) {
                    item.status = PatchStatus::Failed;
                    item.note = err;
                } else if exists
                    && item.original_content.trim() == item.final_content.trim()
                    && !item.ambiguous_sequence
                {
                    item.status = PatchStatus::AlreadyApplied;
                    item.note = "File trên đĩa đã giống hệt nội dung AI trả về.".into();
                } else if item.ambiguous_sequence {
                    item.status = PatchStatus::ReviewRequired;
                    item.note = "Nhiều thao tác chồng nhau trên cùng 1 file — hãy xem Diff.".into();
                } else {
                    item.status = PatchStatus::FullFileReady;
                    item.note = if item.is_new_file {
                        "Tạo file mới".into()
                    } else {
                        "Ghi đè toàn bộ file".into()
                    };
                }
            }
            ParsedOp::Patch { blocks, .. } => {
                item.is_patch = true;
                if !exists && item.final_content.is_empty() {
                    item.status = PatchStatus::FailedNoFile;
                    item.note = "Không thể vá vì file chưa tồn tại trên đĩa.".into();
                    continue;
                }
                if blocks.is_empty() {
                    item.status = PatchStatus::Failed;
                    item.note = "Không tìm thấy khối SEARCH/REPLACE hợp lệ.".into();
                    continue;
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
    if let Some(err) = validate_code_sanity(&item.rel_path, &item.final_content) {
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
        item.note = format!("Lỗi {}/{} khối không khớp.", failed, total);
    } else if (synced == total
        || enabled_total == 0
        || (exists && item.original_content.trim() == item.final_content.trim()))
        && !item.ambiguous_sequence
        && review == 0
    {
        item.status = PatchStatus::AlreadyApplied;
        item.note = if enabled_total == 0 && synced < total {
            "Đã tắt tất cả các khối vá cho file này.".into()
        } else {
            format!("Đã đồng bộ sẵn ({}/{} khối).", synced, total)
        };
    } else if review > 0 || item.ambiguous_sequence {
        item.status = PatchStatus::ReviewRequired;
        item.note = format!(
            "{} khối cần xem kỹ (khớp linh hoạt hoặc trùng nhiều vị trí).",
            review.max(1)
        );
    } else {
        item.status = PatchStatus::PatchExactReady;
        item.note = format!("Khớp chính xác {}/{} khối.", exact_enabled, total);
    }
}

pub fn generate_unified_diff(rel_path: &str, old: &str, new: &str) -> String {
    let diff = TextDiff::from_lines(old, new);
    diff.unified_diff()
        .context_radius(4)
        .header(
            &format!("a/{} (Hiện tại trên đĩa)", rel_path),
            &format!("b/{} (Sau khi áp dụng AI)", rel_path),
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
            });
        }

        for op in &group {
            for change in diff.iter_changes(op) {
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
                lines.push(DiffLine {
                    kind,
                    old_line: change.old_index().map(|i| i + 1),
                    new_line: change.new_index().map(|i| i + 1),
                    text: change.value().trim_end_matches(['\n', '\r']).to_string(),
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
                    right_line: None,
                    right_text: String::new(),
                    right_kind: DiffLineKind::Hunk,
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
                    right_line: lines[i].new_line,
                    right_text: lines[i].text.clone(),
                    right_kind: DiffLineKind::Context,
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
                        right_line: r.and_then(|x| x.new_line),
                        right_text: r.map(|x| x.text.clone()).unwrap_or_default(),
                        right_kind: r.map(|x| x.kind).unwrap_or(DiffLineKind::Context),
                    });
                }
            }
        }
    }
    rows
}

fn find_candidate_windows(all_lines: &[&str], failed_blocks: &[&PatchBlockResult]) -> Vec<(usize, usize)> {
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
    let mut out = String::new();
    out.push_str(
        "Một số khối PATCH trước đó không khớp với mã nguồn hiện tại trên đĩa.\n\
         Hãy xem lại nội dung thực tế (có đánh số dòng) bên dưới và gửi lại bản sửa chính xác (chỉ gửi các file bị lỗi).\n\n",
    );

    for item in items {
        out.push_str(&format!(
            "=== FILE LỖI: {} [{}] ===\nLý do: {}\n",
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
            out.push_str("\nCác khối SEARCH cần sửa:\n");
            for b in &failed_blocks {
                out.push_str(&format!(
                    "- Block #{}: {}\n```\n{}\n```\n",
                    b.block_index, b.detail, b.raw_search
                ));
            }
        }

        if !item.original_content.is_empty() {
            let all_lines: Vec<&str> = item.original_content.lines().collect();
            out.push_str("\nNội dung hiện tại trên đĩa:\n```\n");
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
                            "... (bỏ qua dòng {}-{}) ...\n",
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
                        "... (bỏ qua dòng {}-{}) ...\n",
                        prev_end + 1,
                        all_lines.len()
                    ));
                }
            }
            out.push_str("```\n\n");
        } else {
            out.push_str("\n(File hiện chưa tồn tại hoặc đang rỗng trên đĩa.)\n\n");
        }
    }

    out.push_str(&format!(
        "YÊU CẦU ĐỊNH DẠNG TRẢ VỀ:\n\
         - KHÔNG chèn số dòng vào trong khối SEARCH/REPLACE.\n\
         - Dùng {tp} <relative/path>@@ kèm các khối:\n\
         {ms}\n\
         [trích chính xác 100% từ nội dung hiện tại trên đĩa ở trên]\n\
         ====\n\
         [mã nguồn thay thế hoàn chỉnh]\n\
         {mr}\n\
         - Hoặc nếu cần tạo mới/ghi toàn file, dùng {ts} <relative/path>@@ ... {te} <relative/path>@@.\n",
        tp = TAG_PATCH,
        ms = MARKER_SEARCH,
        mr = MARKER_REPLACE,
        ts = TAG_START,
        te = TAG_END,
    ));

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_exact_and_already_applied() {
        let payload = format!(
            "`{} src/demo.rs@@`\n{}\nfn a() {{\n    println!(\"old\");\n}}\n====\nfn a() {{\n    println!(\"new\");\n}}\n{}\n",
            TAG_PATCH, MARKER_SEARCH, MARKER_REPLACE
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
    fn test_sep_marker_collision_with_banner_in_code() {
        let payload = format!(
            "{tp} src/banner.md@@\n{ms}\nTitle\n========\nOld body\n====\nTitle\n========\nNew body\n{mr}\n",
            tp = TAG_PATCH,
            ms = MARKER_SEARCH,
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
        assert!(!res.enabled);
        assert_eq!(next, orig);
        assert!(res.detail.contains("2 vị trí"));
    }

    #[test]
    fn test_auto_heal_missing_trailing_at_and_fences() {
        let raw = format!(
            "```plaintext\n{tp}   src/app.ts\n{ms}\nconst a = 1;\n====\nconst a = 2;\n{mr}\n```\n",
            tp = TAG_PATCH,
            ms = MARKER_SEARCH,
            mr = MARKER_REPLACE
        );
        let (ops, fixes) = parse_ai_payload(&raw);
        assert!(fixes >= 2);
        assert_eq!(ops.len(), 1);
    }
}
