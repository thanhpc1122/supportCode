use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::models::{DetectedStack, FileEntry, LanguageStat, ProjectProfile, SubprojectInfo};

fn read_small_text(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn ext_to_language(ext: &str) -> &'static str {
    match ext {
        ".rs" => "Rust",
        ".ts" | ".tsx" | ".mts" | ".cts" => "TypeScript",
        ".js" | ".jsx" | ".mjs" | ".cjs" => "JavaScript",
        ".svelte" => "Svelte",
        ".vue" => "Vue",
        ".py" | ".pyw" => "Python",
        ".go" => "Go",
        ".dart" => "Dart",
        ".java" => "Java",
        ".kt" | ".kts" => "Kotlin",
        ".cs" | ".xaml" | ".csproj" | ".sln" => "C# / .NET",
        ".c" | ".cpp" | ".h" | ".hpp" | ".cmake" => "C / C++",
        ".css" | ".scss" | ".sass" | ".less" => "CSS",
        ".html" => "HTML",
        ".json" | ".yaml" | ".yml" | ".toml" | ".xml" => "Config",
        ".md" | ".mdx" => "Markdown",
        ".sql" | ".prisma" | ".graphql" => "Data / Schema",
        ".sh" | ".ps1" | ".bat" | ".cmd" => "Shell",
        _ => "Other",
    }
}

fn inspect_directory_markers(
    dir: &Path,
    rel_prefix: &str,
    stacks_map: &mut BTreeMap<String, (String, BTreeSet<String>, BTreeSet<String>)>,
    subprojects: &mut Vec<SubprojectInfo>,
    is_monorepo: &mut bool,
) {
    let mut record = |id: &str, label: &str, marker: &str, fws: &[&str]| {
        let entry = stacks_map
            .entry(id.to_string())
            .or_insert_with(|| (label.to_string(), BTreeSet::new(), BTreeSet::new()));
        for fw in fws {
            entry.1.insert((*fw).to_string());
        }
        let marker_rel = if rel_prefix.is_empty() {
            marker.to_string()
        } else {
            format!("{}/{}", rel_prefix, marker)
        };
        entry.2.insert(marker_rel);
        if !rel_prefix.is_empty() {
            subprojects.push(SubprojectInfo {
                rel_path: rel_prefix.to_string(),
                stack: label.to_string(),
                marker: marker.to_string(),
            });
        }
    };

    let cargo_toml = dir.join("Cargo.toml");
    if cargo_toml.is_file() {
        let txt = read_small_text(&cargo_toml);
        let mut fws = Vec::new();
        if txt.contains("[workspace]") {
            *is_monorepo = true;
        }
        if txt.contains("tauri") {
            fws.push("Tauri");
        }
        if txt.contains("axum") {
            fws.push("Axum");
        }
        if txt.contains("tokio") {
            fws.push("Tokio");
        }
        if txt.contains("eframe") {
            fws.push("eframe");
        }
        record("rust", "Rust", "Cargo.toml", &fws);
    }

    let pkg_json = dir.join("package.json");
    if pkg_json.is_file() {
        let txt = read_small_text(&pkg_json);
        let low = txt.to_lowercase();
        let mut fws = Vec::new();
        if low.contains("\"workspaces\"") {
            *is_monorepo = true;
        }
        if low.contains("\"svelte\"") {
            fws.push("Svelte");
        }
        if low.contains("\"react\"") {
            fws.push("React");
        }
        if low.contains("\"vue\"") {
            fws.push("Vue");
        }
        if low.contains("\"next\"") {
            fws.push("Next.js");
        }
        if low.contains("\"electron\"") {
            fws.push("Electron");
        }
        if low.contains("\"vite\"") {
            fws.push("Vite");
        }
        let label = if dir.join("tsconfig.json").is_file() || low.contains("\"typescript\"") {
            "TypeScript"
        } else {
            "JavaScript"
        };
        record("web", label, "package.json", &fws);
    }

    for mono_marker in ["pnpm-workspace.yaml", "turbo.json", "nx.json", "melos.yaml"] {
        if dir.join(mono_marker).is_file() {
            *is_monorepo = true;
        }
    }

    let pyproject = dir.join("pyproject.toml");
    if pyproject.is_file() || dir.join("requirements.txt").is_file() || dir.join("setup.py").is_file()
    {
        let marker = if pyproject.is_file() {
            "pyproject.toml"
        } else if dir.join("requirements.txt").is_file() {
            "requirements.txt"
        } else {
            "setup.py"
        };
        let txt = read_small_text(&dir.join(marker)).to_lowercase();
        let mut fws = Vec::new();
        if txt.contains("[tool.uv.workspace]") {
            *is_monorepo = true;
        }
        if txt.contains("fastapi") {
            fws.push("FastAPI");
        }
        if txt.contains("django") {
            fws.push("Django");
        }
        if txt.contains("torch") || txt.contains("pytorch") {
            fws.push("PyTorch");
        }
        record("python", "Python", marker, &fws);
    }

    if dir.join("go.mod").is_file() || dir.join("go.work").is_file() {
        if dir.join("go.work").is_file() {
            *is_monorepo = true;
        }
        record(
            "go",
            "Go",
            if dir.join("go.work").is_file() {
                "go.work"
            } else {
                "go.mod"
            },
            &[],
        );
    }

    let pubspec = dir.join("pubspec.yaml");
    if pubspec.is_file() {
        let txt = read_small_text(&pubspec);
        let fws: &[&str] = if txt.contains("flutter:") {
            &["Flutter"]
        } else {
            &[]
        };
        record("dart", "Dart", "pubspec.yaml", fws);
    }

    if dir.join("pom.xml").is_file()
        || dir.join("build.gradle").is_file()
        || dir.join("build.gradle.kts").is_file()
    {
        let marker = if dir.join("pom.xml").is_file() {
            "pom.xml"
        } else if dir.join("build.gradle.kts").is_file() {
            "build.gradle.kts"
        } else {
            "build.gradle"
        };
        if dir.join("settings.gradle").is_file() || dir.join("settings.gradle.kts").is_file() {
            *is_monorepo = true;
        }
        record("jvm", "Java/Kotlin", marker, &[]);
    }

    if dir.join("CMakeLists.txt").is_file() || dir.join("meson.build").is_file() {
        let marker = if dir.join("CMakeLists.txt").is_file() {
            "CMakeLists.txt"
        } else {
            "meson.build"
        };
        record("cpp", "C/C++", marker, &[]);
    }

    if let Ok(rd) = fs::read_dir(dir) {
        let mut csproj_count = 0usize;
        let mut has_sln = false;
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.ends_with(".sln") {
                has_sln = true;
            } else if name.ends_with(".csproj") {
                csproj_count += 1;
            }
        }
        if has_sln || csproj_count > 0 {
            if csproj_count > 1 {
                *is_monorepo = true;
            }
            record(
                "dotnet",
                "C#/.NET",
                if has_sln { "*.sln" } else { "*.csproj" },
                &[],
            );
        }
    }
}

fn walk_markers_depth3(
    root: &Path,
    dir: &Path,
    depth: usize,
    stacks_map: &mut BTreeMap<String, (String, BTreeSet<String>, BTreeSet<String>)>,
    subprojects: &mut Vec<SubprojectInfo>,
    is_monorepo: &mut bool,
) {
    let rel_prefix = dir
        .strip_prefix(root)
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();

    inspect_directory_markers(dir, &rel_prefix, stacks_map, subprojects, is_monorepo);

    if depth >= 3 {
        return;
    }

    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if matches!(
            name.as_str(),
            "node_modules"
                | "target"
                | ".git"
                | "dist"
                | "build"
                | "out"
                | "WWtxt"
                | ".venv"
                | "venv"
                | "__pycache__"
                | ".next"
                | ".nuxt"
                | ".svelte-kit"
                | "coverage"
        ) || name.starts_with('.')
        {
            continue;
        }
        subdirs.push((name, path));
    }
    subdirs.sort_by(|a, b| a.0.cmp(&b.0));

    for (name, path) in subdirs {
        if depth == 0 && matches!(name.as_str(), "apps" | "crates" | "packages" | "services") {
            *is_monorepo = true;
        }
        walk_markers_depth3(root, &path, depth + 1, stacks_map, subprojects, is_monorepo);
    }
}

pub fn detect_project_profile(project_root: &Path, scanned_files: &[FileEntry]) -> ProjectProfile {
    let mut stacks_map: BTreeMap<String, (String, BTreeSet<String>, BTreeSet<String>)> =
        BTreeMap::new();
    let mut subprojects: Vec<SubprojectInfo> = Vec::new();
    let mut is_monorepo = false;

    walk_markers_depth3(
        project_root,
        project_root,
        0,
        &mut stacks_map,
        &mut subprojects,
        &mut is_monorepo,
    );

    if subprojects.len() >= 2 {
        is_monorepo = true;
    }

    let mut lang_totals: BTreeMap<&'static str, (usize, u64)> = BTreeMap::new();
    let mut total_bytes = 0u64;
    for f in scanned_files {
        let lang = ext_to_language(&f.extension);
        let entry = lang_totals.entry(lang).or_insert((0, 0));
        entry.0 += 1;
        entry.1 += f.size;
        total_bytes += f.size;
    }

    let mut languages: Vec<LanguageStat> = lang_totals
        .into_iter()
        .map(|(language, (file_count, bytes))| {
            let share_pct = if total_bytes > 0 {
                ((bytes as f64 / total_bytes as f64) * 1000.0).round() / 10.0
            } else {
                0.0
            };
            LanguageStat {
                language: language.to_string(),
                file_count,
                bytes,
                share_pct,
            }
        })
        .collect();
    languages.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.language.cmp(&b.language)));

    let stacks: Vec<DetectedStack> = stacks_map
        .into_iter()
        .map(|(id, (label, fws, markers))| DetectedStack {
            id,
            label,
            frameworks: fws.into_iter().collect(),
            markers: markers.into_iter().collect(),
        })
        .collect();

    let primary_stack = stacks
        .first()
        .map(|s| s.label.clone())
        .or_else(|| {
            languages
                .iter()
                .find(|l| l.language != "Config" && l.language != "Markdown" && l.language != "Other")
                .map(|l| l.language.clone())
        })
        .unwrap_or_else(|| "Generic".to_string());

    ProjectProfile {
        primary_stack,
        stacks,
        is_monorepo,
        subprojects,
        languages,
        total_files: scanned_files.len(),
        total_bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ProjectRuleConfig;
    use crate::scanner::scan_project_files;
    use tempfile::tempdir;

    #[test]
    fn test_detects_polyglot_monorepo() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("crates/core/src")).unwrap();
        fs::create_dir_all(root.join("apps/web/src")).unwrap();
        fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = [\"crates/core\"]\n").unwrap();
        fs::write(root.join("crates/core/Cargo.toml"), "[package]\nname = \"core\"\n").unwrap();
        fs::write(root.join("crates/core/src/lib.rs"), "pub fn hi() {}\n").unwrap();
        fs::write(
            root.join("apps/web/package.json"),
            r#"{"dependencies":{"svelte":"^5.0.0","vite":"^6.0.0"}}"#,
        )
        .unwrap();
        fs::write(root.join("apps/web/tsconfig.json"), "{}").unwrap();
        fs::write(root.join("apps/web/src/App.svelte"), "<script>let x = 1;</script>\n").unwrap();

        let files = scan_project_files(root, &ProjectRuleConfig::default());
        let profile = detect_project_profile(root, &files);
        assert!(profile.is_monorepo);
        assert!(profile.stacks.iter().any(|s| s.label == "Rust"));
        assert!(profile
            .stacks
            .iter()
            .any(|s| s.label == "TypeScript" && s.frameworks.contains(&"Svelte".to_string())));
        assert!(!profile.languages.is_empty());
    }
}
