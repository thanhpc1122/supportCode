use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::OnceLock;

use crate::encoding::read_file_safely;
use crate::models::{FileEntry, RelatedOutlineSuggestion};
use crate::skeleton::is_outline_supported_ext;

const JS_TS_PROBES: &[&str] = &[
    "",
    ".ts",
    ".tsx",
    ".svelte",
    ".vue",
    ".js",
    ".jsx",
    ".mts",
    ".cts",
    ".mjs",
    ".cjs",
    ".svelte.ts",
    ".svelte.js",
    "/index.ts",
    "/index.tsx",
    "/index.js",
    "/index.jsx",
    "/index.svelte",
];

fn js_import_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?m)(?:(?:import|export)\s+(?:[^'"\n;]*?\s+from\s+)?|require\s*\(\s*|import\s*\(\s*)['"]([^'"\n]+)['"]"#,
        )
        .unwrap()
    })
}

fn rust_mod_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?m)^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;").unwrap()
    })
}

fn rust_use_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?m)^\s*(?:pub(?:\([^)]*\))?\s+)?use\s+([^;\n]+);").unwrap()
    })
}

fn py_from_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?m)^\s*from\s+(\.+[A-Za-z0-9_.]*|[A-Za-z_][A-Za-z0-9_.]*)\s+import\s+([^\n#]+)")
            .unwrap()
    })
}

fn py_import_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?m)^\s*import\s+([A-Za-z_][A-Za-z0-9_.,\s]*)").unwrap()
    })
}

fn c_include_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?m)^\s*#\s*include\s*"([^"\n]+)""#).unwrap())
}

fn parent_dir(rel_path: &str) -> &str {
    match rel_path.rsplit_once('/') {
        Some((dir, _)) => dir,
        None => "",
    }
}

fn file_stem(rel_path: &str) -> &str {
    let fname = rel_path.rsplit_once('/').map(|(_, f)| f).unwrap_or(rel_path);
    fname.rsplit_once('.').map(|(s, _)| s).unwrap_or(fname)
}

fn normalize_join(base_dir: &str, rel_spec: &str) -> Option<String> {
    let normalized_spec = rel_spec.replace('\\', "/");
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').filter(|s| !s.is_empty()).collect()
    };

    for seg in normalized_spec.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.is_empty() {
                    return None;
                }
                parts.pop();
            }
            s => parts.push(s),
        }
    }

    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn find_nearest_src_root(rel_path: &str) -> Option<String> {
    let parts: Vec<&str> = rel_path.split('/').collect();
    for i in (0..parts.len().saturating_sub(1)).rev() {
        if parts[i] == "src" {
            return Some(parts[..=i].join("/"));
        }
    }
    None
}

fn probe_path(
    base_candidate: &str,
    suffixes: &[&str],
    index_by_low: &HashMap<String, usize>,
) -> Option<usize> {
    let clean = base_candidate.trim_start_matches('/').to_lowercase();
    for suffix in suffixes {
        let probe = format!("{}{}", clean, suffix);
        if let Some(&idx) = index_by_low.get(&probe) {
            return Some(idx);
        }
    }
    None
}

fn resolve_js_ts_imports(
    source_rel: &str,
    content: &str,
    index_by_low: &HashMap<String, usize>,
    hits: &mut BTreeSet<usize>,
) {
    let dir = parent_dir(source_rel);
    let src_root = find_nearest_src_root(source_rel).unwrap_or_else(|| "src".to_string());

    for caps in js_import_regex().captures_iter(content) {
        let spec = caps[1].trim();
        if spec.is_empty() {
            continue;
        }

        let mut base_candidates: Vec<String> = Vec::new();
        if spec.starts_with("./") || spec.starts_with("../") {
            if let Some(joined) = normalize_join(dir, spec) {
                base_candidates.push(joined);
            }
        } else if let Some(rest) = spec.strip_prefix("$lib/") {
            if let Some(joined) = normalize_join(&format!("{}/lib", src_root), rest) {
                base_candidates.push(joined);
            }
            if let Some(joined) = normalize_join("src/lib", rest) {
                base_candidates.push(joined);
            }
        } else if let Some(rest) = spec.strip_prefix("@/").or_else(|| spec.strip_prefix("~/")) {
            if let Some(joined) = normalize_join(&src_root, rest) {
                base_candidates.push(joined);
            }
            if let Some(joined) = normalize_join("src", rest) {
                base_candidates.push(joined);
            }
        } else {
            continue;
        }

        for cand in base_candidates {
            if let Some(idx) = probe_path(&cand, JS_TS_PROBES, index_by_low) {
                hits.insert(idx);
                break;
            }
            // Support ESM TypeScript imports written with `.js` / `.mjs` extension
            for esm_ext in [".js", ".mjs", ".cjs"] {
                if let Some(stripped) = cand.strip_suffix(esm_ext) {
                    if let Some(idx) = probe_path(stripped, JS_TS_PROBES, index_by_low) {
                        hits.insert(idx);
                        break;
                    }
                }
            }
        }
    }
}

fn probe_rust_module(
    base_dir: &str,
    segments: &[&str],
    index_by_low: &HashMap<String, usize>,
    hits: &mut BTreeSet<usize>,
) {
    let mut prefix = base_dir.to_string();
    for seg in segments {
        let clean = seg.trim();
        if clean.is_empty()
            || clean == "*"
            || clean.starts_with(|c: char| c.is_uppercase())
            || clean.contains(' ')
        {
            break;
        }
        let next = if prefix.is_empty() {
            clean.to_string()
        } else {
            format!("{}/{}", prefix, clean)
        };
        if let Some(idx) = probe_path(&next, &[".rs", "/mod.rs"], index_by_low) {
            hits.insert(idx);
        }
        prefix = next;
    }
}

fn expand_rust_use_targets(raw_use: &str) -> Vec<String> {
    let trimmed = raw_use.trim();
    if let (Some(open), Some(close)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if open < close {
            let prefix = trimmed[..open].trim().trim_end_matches("::");
            let inner = &trimmed[open + 1..close];
            let mut out = Vec::new();
            if !prefix.is_empty() {
                out.push(prefix.to_string());
            }
            for item in inner.split(',') {
                let piece = item
                    .split(" as ")
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_matches(|c| matches!(c, '{' | '}' | ' '));
                if !piece.is_empty() && piece != "self" && piece != "*" {
                    if prefix.is_empty() {
                        out.push(piece.to_string());
                    } else {
                        out.push(format!("{}::{}", prefix, piece));
                    }
                }
            }
            return out;
        }
    }
    let single = trimmed.split(" as ").next().unwrap_or(trimmed).trim();
    if single.is_empty() {
        Vec::new()
    } else {
        vec![single.to_string()]
    }
}

fn resolve_rust_imports(
    source_rel: &str,
    content: &str,
    index_by_low: &HashMap<String, usize>,
    hits: &mut BTreeSet<usize>,
) {
    let dir = parent_dir(source_rel);
    let stem = file_stem(source_rel);
    let src_root = find_nearest_src_root(source_rel).unwrap_or_else(|| "src".to_string());

    for caps in rust_mod_regex().captures_iter(content) {
        let mod_name = &caps[1];
        probe_rust_module(dir, &[mod_name], index_by_low, hits);
        if stem != "mod" && stem != "lib" && stem != "main" {
            let child_dir = if dir.is_empty() {
                stem.to_string()
            } else {
                format!("{}/{}", dir, stem)
            };
            probe_rust_module(&child_dir, &[mod_name], index_by_low, hits);
        }
    }

    for caps in rust_use_regex().captures_iter(content) {
        for expr in expand_rust_use_targets(&caps[1]) {
            let segs: Vec<&str> = expr.split("::").map(|s| s.trim()).collect();
            if segs.is_empty() {
                continue;
            }
            match segs[0] {
                "crate" => {
                    probe_rust_module(&src_root, &segs[1..], index_by_low, hits);
                }
                "self" => {
                    probe_rust_module(dir, &segs[1..], index_by_low, hits);
                }
                "super" => {
                    let mut up_dir = dir.to_string();
                    let mut idx_seg = 0usize;
                    while idx_seg < segs.len() && segs[idx_seg] == "super" {
                        if idx_seg == 0 && stem != "mod" && stem != "lib" && stem != "main" {
                            // `super::sibling` inside `src/foo.rs` points to `src/sibling.rs`
                        } else {
                            up_dir = parent_dir(&up_dir).to_string();
                        }
                        idx_seg += 1;
                    }
                    probe_rust_module(&up_dir, &segs[idx_seg..], index_by_low, hits);
                }
                "std" | "alloc" => {}
                crate_ident => {
                    // Resolve workspace crates (e.g. `smartpatch_core` -> `crates/smartpatch-core/src`)
                    let kebab = crate_ident.replace('_', "-");
                    for crate_base in [
                        format!("crates/{}/src", kebab),
                        format!("crates/{}/src", crate_ident),
                        format!("packages/{}/src", kebab),
                    ] {
                        if segs.len() > 1 {
                            probe_rust_module(&crate_base, &segs[1..], index_by_low, hits);
                        } else if let Some(idx) =
                            probe_path(&format!("{}/lib.rs", crate_base), &[""], index_by_low)
                        {
                            hits.insert(idx);
                        }
                    }
                }
            }
        }
    }
}

fn resolve_python_imports(
    source_rel: &str,
    content: &str,
    index_by_low: &HashMap<String, usize>,
    hits: &mut BTreeSet<usize>,
) {
    let dir = parent_dir(source_rel);
    let src_root = find_nearest_src_root(source_rel);

    for caps in py_from_regex().captures_iter(content) {
        let mod_spec = caps[1].trim();
        let imported_names = caps[2].trim();

        let dot_count = mod_spec.chars().take_while(|&c| c == '.').count();
        let rest = &mod_spec[dot_count..];
        let rest_path = rest.replace('.', "/");

        let mut base_dirs: Vec<String> = Vec::new();
        if dot_count > 0 {
            let mut cur = dir.to_string();
            for _ in 1..dot_count {
                cur = parent_dir(&cur).to_string();
            }
            if rest_path.is_empty() {
                base_dirs.push(cur);
            } else if let Some(joined) = normalize_join(&cur, &rest_path) {
                base_dirs.push(joined);
            }
        } else {
            base_dirs.push(rest_path.clone());
            if let Some(ref sr) = src_root {
                if let Some(joined) = normalize_join(sr, &rest_path) {
                    base_dirs.push(joined);
                }
            }
        }

        for base in &base_dirs {
            if !base.is_empty() {
                if let Some(idx) = probe_path(base, &[".py", "/__init__.py"], index_by_low) {
                    hits.insert(idx);
                }
            }
            for item in imported_names.split(',') {
                let sym = item
                    .split(" as ")
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_matches(|c| matches!(c, '(' | ')' | ' '));
                if sym.is_empty() || sym == "*" {
                    continue;
                }
                let child = if base.is_empty() {
                    sym.to_string()
                } else {
                    format!("{}/{}", base, sym)
                };
                if let Some(idx) = probe_path(&child, &[".py", "/__init__.py"], index_by_low) {
                    hits.insert(idx);
                }
            }
        }
    }

    for caps in py_import_regex().captures_iter(content) {
        for raw_item in caps[1].split(',') {
            let mod_name = raw_item.split(" as ").next().unwrap_or("").trim();
            if mod_name.is_empty() {
                continue;
            }
            let rel = mod_name.replace('.', "/");
            if let Some(idx) = probe_path(&rel, &[".py", "/__init__.py"], index_by_low) {
                hits.insert(idx);
            }
            if let Some(ref sr) = src_root {
                if let Some(joined) = normalize_join(sr, &rel) {
                    if let Some(idx) = probe_path(&joined, &[".py", "/__init__.py"], index_by_low) {
                        hits.insert(idx);
                    }
                }
            }
        }
    }
}

fn resolve_c_includes(
    source_rel: &str,
    content: &str,
    index_by_low: &HashMap<String, usize>,
    hits: &mut BTreeSet<usize>,
) {
    let dir = parent_dir(source_rel);
    for caps in c_include_regex().captures_iter(content) {
        let spec = caps[1].trim();
        if let Some(joined) = normalize_join(dir, spec) {
            if let Some(idx) = probe_path(&joined, &[""], index_by_low) {
                hits.insert(idx);
                continue;
            }
        }
        if let Some(idx) = probe_path(spec, &[""], index_by_low) {
            hits.insert(idx);
        }
    }
}

pub fn suggest_related_outlines(files: &[FileEntry]) -> Vec<RelatedOutlineSuggestion> {
    let index_by_low: HashMap<String, usize> = files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.rel_path.to_lowercase(), i))
        .collect();

    let mut refs_by_target: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();

    for (src_idx, f) in files.iter().enumerate() {
        if !f.selected {
            continue;
        }
        let Some(content) = read_file_safely(&f.abs_path) else {
            continue;
        };

        let mut hits: BTreeSet<usize> = BTreeSet::new();
        match f.extension.as_str() {
            ".ts" | ".tsx" | ".js" | ".jsx" | ".mts" | ".cts" | ".mjs" | ".cjs" | ".svelte"
            | ".vue" => {
                resolve_js_ts_imports(&f.rel_path, &content, &index_by_low, &mut hits);
            }
            ".rs" => {
                resolve_rust_imports(&f.rel_path, &content, &index_by_low, &mut hits);
            }
            ".py" | ".pyw" => {
                resolve_python_imports(&f.rel_path, &content, &index_by_low, &mut hits);
            }
            ".c" | ".cpp" | ".h" | ".hpp" => {
                resolve_c_includes(&f.rel_path, &content, &index_by_low, &mut hits);
            }
            _ => {}
        }

        for target_idx in hits {
            if target_idx == src_idx {
                continue;
            }
            let target = &files[target_idx];
            if target.selected || target.outline_selected {
                continue;
            }
            if !is_outline_supported_ext(&target.extension) {
                continue;
            }
            refs_by_target
                .entry(target_idx)
                .or_default()
                .insert(f.rel_path.clone());
        }
    }

    let mut suggestions: Vec<RelatedOutlineSuggestion> = refs_by_target
        .into_iter()
        .map(|(idx, sources)| RelatedOutlineSuggestion {
            rel_path: files[idx].rel_path.clone(),
            size: files[idx].size,
            imported_by: sources.into_iter().collect(),
        })
        .collect();

    suggestions.sort_by(|a, b| {
        b.imported_by
            .len()
            .cmp(&a.imported_by.len())
            .then_with(|| a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase()))
    });
    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ProjectRuleConfig;
    use crate::scanner::scan_project_files;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn test_suggest_related_outlines_for_ts_svelte_and_rust_monorepo() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        fs::create_dir_all(root.join("apps/ui/src/components")).unwrap();
        fs::create_dir_all(root.join("apps/ui/src/lib")).unwrap();
        fs::create_dir_all(root.join("crates/core/src")).unwrap();
        fs::create_dir_all(root.join("crates/app/src")).unwrap();

        fs::write(
            root.join("apps/ui/src/components/Panel.svelte"),
            "<script lang=\"ts\">\nimport { helper } from '../lib/utils';\nimport { store } from '../lib/state.svelte';\n</script>\n",
        )
        .unwrap();
        fs::write(root.join("apps/ui/src/lib/utils.ts"), "export const helper = () => 1;\n")
            .unwrap();
        fs::write(
            root.join("apps/ui/src/lib/state.svelte.ts"),
            "export const store = { ok: true };\n",
        )
        .unwrap();
        fs::write(
            root.join("crates/app/src/main.rs"),
            "mod local;\nuse core::engine::run;\nfn main() {}\n",
        )
        .unwrap();
        fs::write(root.join("crates/app/src/local.rs"), "pub fn ping() {}\n").unwrap();
        fs::write(root.join("crates/core/src/engine.rs"), "pub fn run() {}\n").unwrap();

        let mut files = scan_project_files(root, &ProjectRuleConfig::default());
        for f in &mut files {
            f.selected = f.rel_path == "apps/ui/src/components/Panel.svelte"
                || f.rel_path == "crates/app/src/main.rs";
            f.outline_selected = false;
        }

        let suggestions = suggest_related_outlines(&files);
        let rels: Vec<&str> = suggestions.iter().map(|s| s.rel_path.as_str()).collect();
        assert!(rels.contains(&"apps/ui/src/lib/utils.ts"));
        assert!(rels.contains(&"apps/ui/src/lib/state.svelte.ts"));
        assert!(rels.contains(&"crates/app/src/local.rs"));
        assert!(rels.contains(&"crates/core/src/engine.rs"));
        assert!(!rels.contains(&"apps/ui/src/components/Panel.svelte"));
    }
}
