use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

pub const OUTLINE_SUPPORTED_EXTS: &[&str] = &[
    ".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs",
    ".vue", ".svelte",
    ".rs",
    ".py", ".pyw",
    ".go", ".java", ".kt", ".cs", ".c", ".cpp", ".h", ".hpp",
    ".php", ".rb", ".swift", ".dart",
];

pub fn is_outline_supported_ext(ext: &str) -> bool {
    let low = ext.to_lowercase();
    OUTLINE_SUPPORTED_EXTS.contains(&low.as_str())
}

pub fn is_outline_supported_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .map(|e| is_outline_supported_ext(&format!(".{}", e.to_string_lossy().to_lowercase())))
        .unwrap_or(false)
}

pub fn extract_file_outline(rel_path: &str, content: &str) -> Option<String> {
    let ext = Path::new(rel_path)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))?;
    if !is_outline_supported_ext(&ext) {
        return None;
    }

    let extracted = match ext.as_str() {
        ".rs" => extract_rust_outline(content),
        ".py" | ".pyw" => extract_python_outline(content),
        ".ts" | ".tsx" | ".js" | ".jsx" | ".mts" | ".cts" | ".mjs" | ".cjs" => {
            extract_ts_js_outline(content, 0)
        }
        ".vue" | ".svelte" => extract_sfc_outline(content),
        ".rb" => extract_ruby_outline(content),
        _ => extract_c_like_outline(content),
    };

    if extracted.trim().is_empty() {
        Some("// (Khong co khai bao ham/class/type noi bat)".to_string())
    } else {
        Some(extracted)
    }
}

fn collapse_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn count_braces_outside_strings(line: &str) -> (i32, i32) {
    let mut open = 0i32;
    let mut close = 0i32;
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut in_backtick = false;

    while i < chars.len() {
        let c = chars[i];
        if !in_single && !in_double && !in_backtick {
            if c == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
                break;
            }
            match c {
                '\'' => in_single = true,
                '"' => in_double = true,
                '`' => in_backtick = true,
                '{' => open += 1,
                '}' => close += 1,
                _ => {}
            }
        } else if c == '\\' {
            i += 1;
        } else if in_single && c == '\'' {
            in_single = false;
        } else if in_double && c == '"' {
            in_double = false;
        } else if in_backtick && c == '`' {
            in_backtick = false;
        }
        i += 1;
    }
    (open, close)
}

fn leading_spaces(line: &str) -> usize {
    let mut count = 0usize;
    for c in line.chars() {
        match c {
            ' ' => count += 1,
            '\t' => count += 4,
            _ => break,
        }
    }
    count
}

fn make_indent(spaces: usize) -> String {
    " ".repeat(spaces.min(16))
}

fn extract_rust_outline(content: &str) -> String {
    static ITEM_RE: OnceLock<Regex> = OnceLock::new();
    let item_re = ITEM_RE.get_or_init(|| {
        Regex::new(
            r"^(?:pub(?:\([^)]*\))?\s+)?(?:default\s+)?(?:unsafe\s+)?(?:async\s+)?(?:const\s+)?(?:extern\s+(?:\x22[^\x22]*\x22\s+)?)?(?:fn|struct|enum|trait|type|const|static|impl|mod)\b",
        )
        .unwrap()
    });

    let lines: Vec<&str> = content.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut doc_buf: Vec<String> = Vec::new();
    let mut i = 0usize;
    let mut brace_depth = 0i32;
    let mut skip_until_depth: Option<i32> = None;

    while i < lines.len() {
        let raw = lines[i];
        let trimmed = raw.trim();
        let (o, c) = count_braces_outside_strings(raw);

        if let Some(target_depth) = skip_until_depth {
            brace_depth += o - c;
            if brace_depth <= target_depth {
                skip_until_depth = None;
            }
            i += 1;
            continue;
        }

        if trimmed.is_empty() {
            doc_buf.clear();
            i += 1;
            continue;
        }

        if trimmed.starts_with("///") {
            if doc_buf.len() < 2 {
                doc_buf.push(trimmed.to_string());
            }
            i += 1;
            continue;
        }

        if trimmed.starts_with("#[") {
            i += 1;
            continue;
        }

        if trimmed.starts_with("pub use ") {
            let indent = make_indent(leading_spaces(raw));
            out.push(format!("L{}: {}{}", i + 1, indent, trimmed));
            doc_buf.clear();
            brace_depth += o - c;
            i += 1;
            continue;
        }

        if item_re.is_match(trimmed) {
            let start_line = i + 1;
            let indent = make_indent(leading_spaces(raw));
            let base_depth = brace_depth;
            let mut sig_parts = vec![trimmed.to_string()];
            let mut cur_o = o;
            let mut cur_c = c;
            let mut j = i;

            while !trimmed_ends_rust_sig(&sig_parts) && j + 1 < lines.len() {
                j += 1;
                let next_raw = lines[j];
                let (no, nc) = count_braces_outside_strings(next_raw);
                cur_o += no;
                cur_c += nc;
                let nt = next_raw.trim();
                if !nt.is_empty() {
                    sig_parts.push(nt.to_string());
                }
            }

            let joined = collapse_whitespace(&sig_parts.join(" "));
            let is_container = joined.starts_with("impl ")
                || joined.starts_with("impl<")
                || joined.starts_with("unsafe impl")
                || joined.contains(" trait ")
                || joined.starts_with("trait ")
                || (joined.contains(" mod ") || joined.starts_with("mod ")) && joined.contains('{');

            for doc in doc_buf.drain(..) {
                out.push(format!("    {}{}", indent, doc));
            }

            if let Some(brace_pos) = joined.find('{') {
                let header = joined[..brace_pos].trim_end();
                if is_container {
                    out.push(format!("L{}: {}{} {{", start_line, indent, header));
                    brace_depth += cur_o - cur_c;
                } else {
                    out.push(format!("L{}: {}{} {{ ... }}", start_line, indent, header));
                    brace_depth += cur_o - cur_c;
                    if brace_depth > base_depth {
                        skip_until_depth = Some(base_depth);
                    }
                }
            } else {
                out.push(format!("L{}: {}{}", start_line, indent, joined));
                brace_depth += cur_o - cur_c;
            }

            i = j + 1;
            continue;
        }

        doc_buf.clear();
        brace_depth += o - c;
        if brace_depth < 0 {
            brace_depth = 0;
        }
        i += 1;
    }

    out.join("\n")
}

fn trimmed_ends_rust_sig(parts: &[String]) -> bool {
    let Some(last) = parts.last() else {
        return true;
    };
    last.contains('{') || last.ends_with(';')
}

fn extract_python_outline(content: &str) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut decorators: Vec<(usize, String)> = Vec::new();
    let mut import_count = 0usize;
    let mut i = 0usize;

    while i < lines.len() {
        let raw = lines[i];
        let trimmed = raw.trim();
        let indent_n = leading_spaces(raw);

        if trimmed.is_empty() || trimmed.starts_with('#') {
            i += 1;
            continue;
        }

        if indent_n == 0
            && (trimmed.starts_with("import ") || trimmed.starts_with("from "))
            && import_count < 15
        {
            out.push(format!("L{}: {}", i + 1, trimmed));
            import_count += 1;
            decorators.clear();
            i += 1;
            continue;
        }

        if trimmed.starts_with('@') {
            decorators.push((i + 1, format!("{}{}", make_indent(indent_n), trimmed)));
            i += 1;
            continue;
        }

        if trimmed.starts_with("class ")
            || trimmed.starts_with("def ")
            || trimmed.starts_with("async def ")
        {
            let start_line = i + 1;
            let indent = make_indent(indent_n);
            let is_class = trimmed.starts_with("class ");

            let mut sig_parts = vec![trimmed.to_string()];
            let mut paren_balance = count_parens(trimmed);
            let mut j = i;
            while (paren_balance > 0 || !sig_parts.last().map(|s| s.ends_with(':')).unwrap_or(true))
                && j + 1 < lines.len()
            {
                j += 1;
                let nt = lines[j].trim();
                if !nt.is_empty() {
                    paren_balance += count_parens(nt);
                    sig_parts.push(nt.to_string());
                }
            }

            for (dl, dec) in decorators.drain(..) {
                out.push(format!("L{}: {}", dl, dec));
            }

            let joined = collapse_whitespace(&sig_parts.join(" "));
            if is_class {
                out.push(format!("L{}: {}{}", start_line, indent, joined));
            } else {
                out.push(format!("L{}: {}{} ...", start_line, indent, joined));
            }

            if let Some(next_raw) = lines.get(j + 1) {
                let next_indent = leading_spaces(next_raw);
                let nt = next_raw.trim();
                if next_indent > indent_n
                    && ((nt.starts_with("\"\"\"") && nt.ends_with("\"\"\"") && nt.len() >= 6)
                        || (nt.starts_with("'''") && nt.ends_with("'''") && nt.len() >= 6))
                {
                    let doc = if nt.chars().count() > 100 {
                        let truncated: String = nt.chars().take(96).collect();
                        format!("{}...\"", truncated)
                    } else {
                        nt.to_string()
                    };
                    out.push(format!("    {}{}", make_indent(indent_n + 4), doc));
                }
            }

            i = j + 1;
            continue;
        }

        decorators.clear();
        i += 1;
    }

    out.join("\n")
}

fn count_parens(s: &str) -> i32 {
    let mut bal = 0i32;
    for c in s.chars() {
        match c {
            '(' | '[' => bal += 1,
            ')' | ']' => bal -= 1,
            _ => {}
        }
    }
    bal
}

fn extract_sfc_outline(content: &str) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let mut sections: Vec<String> = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let low = lines[i].trim().to_lowercase();
        if low.starts_with("<script") {
            let script_start = i + 1;
            let mut j = script_start;
            while j < lines.len() && !lines[j].to_lowercase().contains("</script>") {
                j += 1;
            }
            if j > script_start {
                let block = lines[script_start..j].join("\n");
                let extracted = extract_ts_js_outline(&block, script_start);
                if !extracted.trim().is_empty() {
                    sections.push(extracted);
                }
            }
            i = j + 1;
            continue;
        }
        i += 1;
    }

    sections.join("\n")
}

fn extract_ts_js_outline(content: &str, line_offset: usize) -> String {
    static TOP_DECL_RE: OnceLock<Regex> = OnceLock::new();
    static ARROW_DECL_RE: OnceLock<Regex> = OnceLock::new();
    static METHOD_RE: OnceLock<Regex> = OnceLock::new();
    static IPC_RE: OnceLock<Regex> = OnceLock::new();

    let top_decl_re = TOP_DECL_RE.get_or_init(|| {
        Regex::new(
            r"^(?:export\s+(?:default\s+)?)?(?:declare\s+)?(?:abstract\s+)?(?:async\s+)?(?:interface|type|enum|class|function)\s+[A-Za-z_$][\w$]*",
        )
        .unwrap()
    });
    let arrow_decl_re = ARROW_DECL_RE.get_or_init(|| {
        Regex::new(
            r"^(?:export\s+(?:default\s+)?)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)\b.*(?:=>|function\s*\()",
        )
        .unwrap()
    });
    let method_re = METHOD_RE.get_or_init(|| {
        Regex::new(
            r"^(?:(?:public|private|protected|static|readonly|override|async|get|set)\s+)*([A-Za-z_$][\w$]*)\s*(?:<[^>]*>)?\s*\([^)]*\)",
        )
        .unwrap()
    });
    let ipc_re = IPC_RE.get_or_init(|| {
        Regex::new(
            r"\b(?:ipcMain\.(?:handle|on)|ipcRenderer\.invoke|contextBridge\.exposeInMainWorld)\s*\(",
        )
        .unwrap()
    });

    let lines: Vec<&str> = content.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut brace_depth = 0i32;
    let mut class_depths: Vec<i32> = Vec::new();
    let mut skip_fn_until_depth: Option<i32> = None;
    let mut i = 0usize;

    while i < lines.len() {
        let raw = lines[i];
        let trimmed = raw.trim();
        let (o, c) = count_braces_outside_strings(raw);
        let line_no = i + 1 + line_offset;

        if ipc_re.is_match(trimmed) {
            let compact = compact_ipc_line(trimmed);
            let indent = make_indent(leading_spaces(raw));
            out.push(format!("L{}: {}{}", line_no, indent, compact));
            brace_depth += o - c;
            if let Some(target) = skip_fn_until_depth {
                if brace_depth <= target {
                    skip_fn_until_depth = None;
                }
            }
            while class_depths.last().is_some_and(|&d| brace_depth <= d) {
                class_depths.pop();
            }
            i += 1;
            continue;
        }

        if let Some(target) = skip_fn_until_depth {
            brace_depth += o - c;
            if brace_depth <= target {
                skip_fn_until_depth = None;
            }
            while class_depths.last().is_some_and(|&d| brace_depth <= d) {
                class_depths.pop();
            }
            i += 1;
            continue;
        }

        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with("/*")
            || trimmed.starts_with('*')
        {
            brace_depth += o - c;
            i += 1;
            continue;
        }

        let in_class_body = class_depths.last().is_some_and(|&d| brace_depth == d + 1);

        if top_decl_re.is_match(trimmed) {
            let base_depth = brace_depth;
            let indent = make_indent(leading_spaces(raw));
            let mut sig_parts = vec![trimmed.to_string()];
            let mut cur_o = o;
            let mut cur_c = c;
            let mut j = i;

            while !sig_parts
                .last()
                .map(|s| s.contains('{') || s.ends_with(';'))
                .unwrap_or(true)
                && j + 1 < lines.len()
            {
                j += 1;
                let nr = lines[j];
                let (no, nc) = count_braces_outside_strings(nr);
                cur_o += no;
                cur_c += nc;
                let nt = nr.trim();
                if !nt.is_empty() {
                    sig_parts.push(nt.to_string());
                }
            }

            let joined = collapse_whitespace(&sig_parts.join(" "));
            let is_class = joined.contains("class ") && !joined.contains("function ");

            if let Some(bp) = joined.find('{') {
                let header = joined[..bp].trim_end();
                if is_class {
                    out.push(format!("L{}: {}{} {{", line_no, indent, header));
                    brace_depth += cur_o - cur_c;
                    if brace_depth > base_depth {
                        class_depths.push(base_depth);
                    }
                } else {
                    out.push(format!("L{}: {}{} {{ ... }}", line_no, indent, header));
                    brace_depth += cur_o - cur_c;
                    if brace_depth > base_depth {
                        skip_fn_until_depth = Some(base_depth);
                    }
                }
            } else {
                out.push(format!("L{}: {}{}", line_no, indent, joined));
                brace_depth += cur_o - cur_c;
            }

            i = j + 1;
            continue;
        }

        if brace_depth == 0 {
            if let Some(caps) = arrow_decl_re.captures(trimmed) {
                let name = &caps[1];
                let is_exported = trimmed.starts_with("export ");
                let is_hook_or_component = name.starts_with("use")
                    || name
                        .chars()
                        .next()
                        .map(|ch| ch.is_uppercase())
                        .unwrap_or(false);
                if is_exported || is_hook_or_component {
                    let base_depth = brace_depth;
                    let indent = make_indent(leading_spaces(raw));
                    let sig = if let Some(arrow_pos) = trimmed.find("=>") {
                        let left = trimmed[..arrow_pos + 2].trim_end();
                        format!("{} {{ ... }}", left)
                    } else if let Some(bp) = trimmed.find('{') {
                        format!("{} {{ ... }}", trimmed[..bp].trim_end())
                    } else {
                        trimmed.to_string()
                    };
                    out.push(format!("L{}: {}{}", line_no, indent, sig));
                    brace_depth += o - c;
                    if brace_depth > base_depth {
                        skip_fn_until_depth = Some(base_depth);
                    }
                    i += 1;
                    continue;
                }
            }
        }

        if in_class_body {
            if let Some(caps) = method_re.captures(trimmed) {
                let name = &caps[1];
                if !matches!(
                    name,
                    "if" | "for"
                        | "while"
                        | "switch"
                        | "catch"
                        | "return"
                        | "new"
                        | "super"
                        | "typeof"
                ) {
                    let base_depth = brace_depth;
                    let indent = make_indent(leading_spaces(raw).max(2));
                    let header = if let Some(bp) = trimmed.find('{') {
                        format!("{} {{ ... }}", trimmed[..bp].trim_end())
                    } else {
                        trimmed.to_string()
                    };
                    out.push(format!("L{}: {}{}", line_no, indent, header));
                    brace_depth += o - c;
                    if brace_depth > base_depth {
                        skip_fn_until_depth = Some(base_depth);
                    }
                    i += 1;
                    continue;
                }
            }
        }

        brace_depth += o - c;
        if brace_depth < 0 {
            brace_depth = 0;
        }
        while class_depths.last().is_some_and(|&d| brace_depth <= d) {
            class_depths.pop();
        }
        i += 1;
    }

    out.join("\n")
}

fn compact_ipc_line(trimmed: &str) -> String {
    if let Some(bp) = trimmed.find('{') {
        format!("{} {{ ... }})", trimmed[..bp].trim_end())
    } else if trimmed.chars().count() > 110 {
        let truncated: String = trimmed.chars().take(106).collect();
        format!("{}...", truncated)
    } else {
        trimmed.to_string()
    }
}

fn extract_ruby_outline(content: &str) -> String {
    let mut out = Vec::new();
    for (idx, raw) in content.lines().enumerate() {
        let trimmed = raw.trim();
        if trimmed.starts_with("module ")
            || trimmed.starts_with("class ")
            || trimmed.starts_with("def ")
        {
            let indent = make_indent(leading_spaces(raw));
            out.push(format!("L{}: {}{}", idx + 1, indent, trimmed));
        }
    }
    out.join("\n")
}

fn extract_c_like_outline(content: &str) -> String {
    static DECL_RE: OnceLock<Regex> = OnceLock::new();
    let decl_re = DECL_RE.get_or_init(|| {
        Regex::new(
            r"^(?:package\s+|namespace\s+|(?:(?:public|private|protected|internal|export|static|final|abstract|virtual|override|async|inline|extern|sealed|open|suspend|data)\s+)*(?:class|struct|interface|trait|enum|protocol|extension|record|func|fun|function|void|int|bool|string|auto|Task|Future|[A-Z][\w<>\[\], ?]*)\s+[A-Za-z_][\w:<>\.]*\s*(?:\([^)]*\))?)",
        )
        .unwrap()
    });

    let mut out = Vec::new();
    let mut brace_depth = 0i32;
    let mut skip_until_depth: Option<i32> = None;

    for (idx, raw) in content.lines().enumerate() {
        let trimmed = raw.trim();
        let (o, c) = count_braces_outside_strings(raw);

        if let Some(target) = skip_until_depth {
            brace_depth += o - c;
            if brace_depth <= target {
                skip_until_depth = None;
            }
            continue;
        }

        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with("/*")
            || trimmed.starts_with('*')
            || trimmed.starts_with('#')
        {
            brace_depth += o - c;
            continue;
        }

        if decl_re.is_match(trimmed) {
            let first_word = trimmed.split_whitespace().next().unwrap_or("");
            if matches!(
                first_word,
                "if" | "for" | "while" | "switch" | "catch" | "return" | "else" | "case" | "new"
            ) {
                brace_depth += o - c;
                continue;
            }

            let indent = make_indent(leading_spaces(raw));
            let base_depth = brace_depth;
            let is_type_container = trimmed.contains("class ")
                || trimmed.contains("struct ")
                || trimmed.contains("interface ")
                || trimmed.contains("trait ")
                || trimmed.contains("namespace ")
                || trimmed.contains("protocol ")
                || trimmed.contains("extension ");

            if let Some(bp) = trimmed.find('{') {
                let header = trimmed[..bp].trim_end();
                if is_type_container {
                    out.push(format!("L{}: {}{} {{", idx + 1, indent, header));
                    brace_depth += o - c;
                } else {
                    out.push(format!("L{}: {}{} {{ ... }}", idx + 1, indent, header));
                    brace_depth += o - c;
                    if brace_depth > base_depth {
                        skip_until_depth = Some(base_depth);
                    }
                }
            } else {
                out.push(format!("L{}: {}{}", idx + 1, indent, trimmed));
                brace_depth += o - c;
            }
            continue;
        }

        brace_depth += o - c;
        if brace_depth < 0 {
            brace_depth = 0;
        }
    }

    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rejects_non_code_extensions() {
        assert!(!is_outline_supported_ext(".json"));
        assert!(!is_outline_supported_ext(".log"));
        assert!(!is_outline_supported_ext(".md"));
        assert!(!is_outline_supported_ext(".vbs"));
        assert!(extract_file_outline("config.json", "{\"a\":1}").is_none());
        assert!(extract_file_outline("app.log", "INFO started").is_none());
        assert!(extract_file_outline("README.md", "# Title").is_none());
    }

    #[test]
    fn test_rust_outline_extraction() {
        let src = r#"
pub use crate::models::Item;

/// Main service
pub struct Service {
    pub id: u64,
}

pub trait Runner {
    fn run(&self) -> bool;
}

impl Service {
    /// Execute work
    pub async fn execute(
        &self,
        input: &str,
    ) -> Result<String, String> {
        let secret = "implementation detail";
        Ok(format!("{}: {}", secret, input))
    }
}
"#;
        let out = extract_file_outline("src/service.rs", src).unwrap();
        assert!(out.contains("pub use crate::models::Item;"));
        assert!(out.contains("pub struct Service { ... }"));
        assert!(out.contains("pub trait Runner {"));
        assert!(out.contains("impl Service {"));
        assert!(out.contains(
            "pub async fn execute( &self, input: &str, ) -> Result<String, String> { ... }"
        ));
        assert!(!out.contains("implementation detail"));
    }

    #[test]
    fn test_python_outline_extraction() {
        let src = r#"
import os
from typing import List

class DataProcessor:
    """Process records"""

    @staticmethod
    def clean(items: List[str]) -> List[str]:
        result = [x.strip() for x in items]
        return result

    async def fetch(
        self,
        url: str
    ) -> dict:
        secret_body = 12345
        return {"ok": secret_body}
"#;
        let out = extract_file_outline("app/processor.py", src).unwrap();
        assert!(out.contains("import os"));
        assert!(out.contains("class DataProcessor:"));
        assert!(out.contains("@staticmethod"));
        assert!(out.contains("def clean(items: List[str]) -> List[str]: ..."));
        assert!(out.contains("async def fetch( self, url: str ) -> dict: ..."));
        assert!(!out.contains("secret_body"));
    }

    #[test]
    fn test_ts_react_electron_outline_extraction() {
        let src = r#"
export interface UserProfile {
    id: string;
    name: string;
}

export function registerIpc() {
    ipcMain.handle('user:get', async (_e, id: string) => {
        const internal = "hidden";
        return { id, internal };
    });
}

export const useUserData = (id: string) => {
    const localState = 42;
    return localState;
};
"#;
        let out = extract_file_outline("src/main/ipc.tsx", src).unwrap();
        assert!(out.contains("export interface UserProfile { ... }"));
        assert!(out.contains("export function registerIpc() { ... }"));
        assert!(out.contains("ipcMain.handle('user:get'"));
        assert!(out.contains("export const useUserData = (id: string) => { ... }"));
        assert!(!out.contains("localState = 42"));
    }
}
