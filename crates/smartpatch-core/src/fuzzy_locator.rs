use similar::TextDiff;
use strsim::{jaro_winkler, normalized_levenshtein};

use crate::models::FuzzyCandidate;

const MAX_SNIPPET_LINES: usize = 20;
const CONTEXT_RADIUS: usize = 5;
const MIN_SIMILARITY: f64 = 0.45;
const MAX_ANCHOR_CENTERS: usize = 15;

pub fn truncate_snippet(text: &str) -> (String, bool) {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= MAX_SNIPPET_LINES {
        return (text.to_string(), false);
    }
    let head = lines[..MAX_SNIPPET_LINES].join("\n");
    (head, true)
}

pub fn format_numbered_context(disk_lines: &[String], start_0: usize, end_0: usize) -> (usize, String) {
    let total = disk_lines.len();
    if total == 0 {
        return (1, String::new());
    }
    let ctx_start = start_0.saturating_sub(CONTEXT_RADIUS);
    let ctx_end = (end_0 + CONTEXT_RADIUS).min(total);
    let mut rows = Vec::with_capacity(ctx_end.saturating_sub(ctx_start));
    for idx in ctx_start..ctx_end {
        rows.push(format!("{}|{}", idx + 1, disk_lines[idx]));
    }
    (ctx_start + 1, rows.join("\n"))
}

fn pick_anchors(search_lines: &[&str]) -> Vec<(usize, String)> {
    let non_empty: Vec<(usize, String)> = search_lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let t = l.trim();
            if t.is_empty() {
                None
            } else {
                Some((i, t.to_string()))
            }
        })
        .collect();
    if non_empty.len() <= 3 {
        return non_empty;
    }
    let first = non_empty[0].clone();
    let last = non_empty[non_empty.len() - 1].clone();
    let mid = non_empty[1..non_empty.len() - 1]
        .iter()
        .max_by_key(|(_, s)| s.len())
        .cloned()
        .unwrap_or_else(|| non_empty[non_empty.len() / 2].clone());
    vec![first, mid, last]
}

fn score_window(search_trimmed: &str, window_lines: &[String]) -> f64 {
    let win_trimmed: String = window_lines
        .iter()
        .map(|l| l.trim())
        .collect::<Vec<_>>()
        .join("\n");
    let line_ratio = TextDiff::from_lines(search_trimmed, &win_trimmed).ratio() as f64;
    let lev_ratio = normalized_levenshtein(search_trimmed, &win_trimmed);
    0.6 * line_ratio + 0.4 * lev_ratio
}

fn overlap_ratio(a: (usize, usize), b: (usize, usize)) -> f64 {
    let inter_start = a.0.max(b.0);
    let inter_end = a.1.min(b.1);
    if inter_end <= inter_start {
        return 0.0;
    }
    let inter = (inter_end - inter_start) as f64;
    let min_len = (a.1 - a.0).min(b.1 - b.0).max(1) as f64;
    inter / min_len
}

pub fn locate_fuzzy_candidates(
    post_apply_disk_lines: &[String],
    expected_search: &str,
    max_candidates: usize,
) -> Vec<FuzzyCandidate> {
    if post_apply_disk_lines.is_empty() || expected_search.trim().is_empty() || max_candidates == 0
    {
        return Vec::new();
    }

    let search_lines: Vec<&str> = expected_search.lines().collect();
    let search_len = search_lines.len().max(1);
    let search_trimmed: String = search_lines
        .iter()
        .map(|l| l.trim())
        .collect::<Vec<_>>()
        .join("\n");
    let anchors = pick_anchors(&search_lines);
    if anchors.is_empty() {
        return Vec::new();
    }

    // Step 1: linear anchor scan with normalized_levenshtein >= 0.45
    let mut center_scores: Vec<(usize, f64)> = Vec::new();
    for (disk_idx, disk_line) in post_apply_disk_lines.iter().enumerate() {
        let dt = disk_line.trim();
        if dt.is_empty() {
            continue;
        }
        let mut best_for_line = 0.0f64;
        let mut est_start = disk_idx;
        for (anchor_offset, anchor_text) in &anchors {
            let s = normalized_levenshtein(anchor_text, dt);
            if s > best_for_line {
                best_for_line = s;
                est_start = disk_idx.saturating_sub(*anchor_offset);
            }
        }
        if best_for_line >= MIN_SIMILARITY {
            center_scores.push((est_start, best_for_line));
        }
    }

    center_scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut centers: Vec<usize> = Vec::new();
    for (c, _) in center_scores {
        if !centers.iter().any(|&ex| ex.abs_diff(c) <= 2) {
            centers.push(c);
            if centers.len() >= MAX_ANCHOR_CENTERS {
                break;
            }
        }
    }

    if centers.is_empty() {
        return Vec::new();
    }

    // Step 2: sliding window evaluation around centers (len-2 ..= len+2)
    let min_w = search_len.saturating_sub(2).max(1);
    let max_w = (search_len + 2).min(post_apply_disk_lines.len());
    let mut scored_windows: Vec<(usize, usize, f64)> = Vec::new();

    for center in centers {
        let start_min = center.saturating_sub(2);
        let start_max = (center + 2).min(post_apply_disk_lines.len().saturating_sub(1));
        for start in start_min..=start_max {
            for win_len in min_w..=max_w {
                let end = start + win_len;
                if end > post_apply_disk_lines.len() {
                    break;
                }
                let score = score_window(&search_trimmed, &post_apply_disk_lines[start..end]);
                if score >= MIN_SIMILARITY {
                    scored_windows.push((start, end, score));
                }
            }
        }
    }

    scored_windows.sort_by(|a, b| b.2.total_cmp(&a.2));

    // Step 3: 30% overlap Non-Maximum Suppression
    let mut chosen: Vec<(usize, usize, f64)> = Vec::new();
    for cand in scored_windows {
        let overlaps = chosen
            .iter()
            .any(|ex| overlap_ratio((ex.0, ex.1), (cand.0, cand.1)) > 0.30);
        if !overlaps {
            chosen.push(cand);
            if chosen.len() >= max_candidates {
                break;
            }
        }
    }

    chosen
        .into_iter()
        .enumerate()
        .map(|(i, (start, end, sim))| {
            let (context_start_line, context) =
                format_numbered_context(post_apply_disk_lines, start, end);
            FuzzyCandidate {
                rank: i + 1,
                start_line: start + 1,
                end_line: end,
                similarity: (sim * 100.0).round() / 100.0,
                context_start_line,
                context,
            }
        })
        .collect()
}

pub fn build_ambiguous_candidates(
    post_apply_disk_lines: &[String],
    matches: &[(usize, usize)],
) -> Vec<FuzzyCandidate> {
    matches
        .iter()
        .take(2)
        .enumerate()
        .map(|(i, &(s, e))| {
            let (context_start_line, context) = format_numbered_context(post_apply_disk_lines, s, e);
            FuzzyCandidate {
                rank: i + 1,
                start_line: s + 1,
                end_line: e,
                similarity: 1.0,
                context_start_line,
                context,
            }
        })
        .collect()
}

pub fn find_similar_paths(target_rel: &str, project_paths: &[String], top_k: usize) -> Vec<String> {
    let target_low = target_rel.to_lowercase();
    let mut scored: Vec<(String, f64)> = project_paths
        .iter()
        .map(|p| (p.clone(), jaro_winkler(&target_low, &p.to_lowercase())))
        .filter(|(_, s)| *s >= 0.55)
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.into_iter().take(top_k).map(|(p, _)| p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{estimate_tokens, ApplyReport, SurgicalFailure};

    #[test]
    fn test_surgical_json_single_hunk_within_320_token_budget() {
        let mut disk_lines = Vec::new();
        for i in 1..=500 {
            disk_lines.push(format!("    let line_var_{} = compute_value({});", i, i));
        }
        disk_lines[482] = "    if total == 0 || failed > 0 {".into();
        disk_lines[483] = "        item.status = PatchStatus::Failed;".into();
        disk_lines[484] = "        item.note = format!(\"Failed {}/{}\", failed, total);".into();
        disk_lines[485] = "    }".into();

        let expected_search = "if total == 0 || failed > 0 {\n    item.status = PatchStatus::Failed;\n}";
        let intended_replace = "if total == 0 || (failed > 0 && exact == 0) {\n    item.status = PatchStatus::Failed;\n}";

        let candidates = locate_fuzzy_candidates(&disk_lines, expected_search, 1);
        assert_eq!(candidates.len(), 1);
        assert!(candidates[0].similarity >= 0.6);

        let report = ApplyReport {
            schema_version: 1,
            status: "partial_failure".into(),
            tx_id: Some("20261215-225001-0042".into()),
            applied_files: 2,
            applied_hunks: 4,
            already_applied_hunks: 0,
            failed_hunks_count: 1,
            auto_healed_fixes: 0,
            applied_file_paths: Vec::new(),
            failures: vec![SurgicalFailure {
                hunk_id: "src/core/patch_engine.rs#H3".into(),
                file_path: "src/core/patch_engine.rs".into(),
                error_type: "no_match".into(),
                expected_search: Some(expected_search.into()),
                intended_replace: Some(intended_replace.into()),
                truncated: false,
                hint: None,
                similar_paths: Vec::new(),
                candidates,
            }],
        };

        let compact_json = serde_json::to_string(&report).unwrap();
        let tokens = estimate_tokens(compact_json.len() as u64);
        assert!(
            tokens <= 320,
            "Expected <= 320 tokens for single failed hunk, got {} tokens ({} bytes): {}",
            tokens,
            compact_json.len(),
            compact_json
        );
    }
}
