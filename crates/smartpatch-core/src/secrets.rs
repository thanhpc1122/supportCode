use regex::{Regex, RegexSet};
use std::collections::HashSet;
use std::sync::OnceLock;

use crate::encoding::read_file_safely;
use crate::models::{FileEntry, SecretFinding};

struct HighPrecisionRule {
    id: &'static str,
    description: &'static str,
    pattern: &'static str,
}

const LAYER1_RULES: &[HighPrecisionRule] = &[
    HighPrecisionRule {
        id: "pem_private_key",
        description: "PEM Private Key header",
        pattern: r"-----BEGIN (?:RSA |EC |OPENSSH |DSA |PGP )?PRIVATE KEY-----",
    },
    HighPrecisionRule {
        id: "aws_access_key",
        description: "AWS Access Key ID",
        pattern: r"\bAKIA[0-9A-Z]{16}\b",
    },
    HighPrecisionRule {
        id: "github_token",
        description: "GitHub Personal Access Token",
        pattern: r"\b(?:gh[pousr]_[A-Za-z0-9_]{36,255}|github_pat_[A-Za-z0-9_]{82})\b",
    },
    HighPrecisionRule {
        id: "anthropic_api_key",
        description: "Anthropic API Key",
        pattern: r"\bsk-ant-api03-[A-Za-z0-9_-]{40,}\b",
    },
    HighPrecisionRule {
        id: "stripe_live_key",
        description: "Stripe Live Secret Key",
        pattern: r"\bsk_live_[0-9a-zA-Z]{24,}\b",
    },
    HighPrecisionRule {
        id: "openai_api_key",
        description: "OpenAI API Key",
        pattern: r"\bsk-(?:proj-|live-|svcacct-)?[A-Za-z0-9_-]{24,}\b",
    },
    HighPrecisionRule {
        id: "google_api_key",
        description: "Google API Key",
        pattern: r"\bAIza[0-9A-Za-z\-_]{35}\b",
    },
    HighPrecisionRule {
        id: "slack_token",
        description: "Slack API Token",
        pattern: r"\bxox[baprs]-[0-9a-zA-Z-]{10,}\b",
    },
    HighPrecisionRule {
        id: "jwt_token",
        description: "JSON Web Token (3-part)",
        pattern: r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b",
    },
    HighPrecisionRule {
        id: "db_uri_credentials",
        description: "Database URI with embedded credentials",
        pattern: r"\b(?:postgres(?:ql)?|mysql|mongodb\+srv|mongodb|redis)://[^:\s/]+:[^@\s/]+@[^\s]+",
    },
];

const PLACEHOLDER_TOKENS: &[&str] = &[
    "example",
    "changeme",
    "placeholder",
    "your_api_key",
    "your-api-key",
    "your_secret",
    "your_token",
    "dummy",
    "fake_",
    "mock_",
    "sample_",
    "test_",
    "localhost",
    "redacted",
    "xxxxxxxx",
    "00000000",
    "12345678",
];

const NON_SECRET_VAR_HINTS: &[&str] = &[
    "fake",
    "mock",
    "dummy",
    "example",
    "sample",
    "placeholder",
    "redacted",
];

fn layer1_compiled() -> &'static (RegexSet, Vec<Regex>) {
    static COMPILED: OnceLock<(RegexSet, Vec<Regex>)> = OnceLock::new();
    COMPILED.get_or_init(|| {
        let patterns: Vec<&str> = LAYER1_RULES.iter().map(|r| r.pattern).collect();
        let set = RegexSet::new(&patterns).expect("valid layer1 secret regex set");
        let list = patterns
            .iter()
            .map(|p| Regex::new(p).expect("valid layer1 secret regex"))
            .collect();
        (set, list)
    })
}

fn layer2_assignment_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?i)\b([a-z0-9_]*(?:api_key|secret|token|password|private_key)[a-z0-9_]*)\s*(?::=|=|:)\s*["']([^"'\s]{16,})["']"#,
        )
        .unwrap()
    })
}

pub fn shannon_entropy(s: &str) -> f64 {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return 0.0;
    }
    let mut freq = [0usize; 256];
    for &b in bytes {
        freq[b as usize] += 1;
    }
    let len = bytes.len() as f64;
    let mut entropy = 0.0f64;
    for &count in &freq {
        if count > 0 {
            let p = count as f64 / len;
            entropy -= p * p.log2();
        }
    }
    entropy
}

fn is_placeholder_value(val: &str) -> bool {
    let low = val.to_lowercase();
    PLACEHOLDER_TOKENS.iter().any(|p| low.contains(p))
}

fn is_non_secret_var_name(name: &str) -> bool {
    let low = name.to_lowercase();
    NON_SECRET_VAR_HINTS.iter().any(|h| low.contains(h))
}

fn has_inline_ignore(line: &str) -> bool {
    let low = line.to_lowercase();
    low.contains("smartpatch:ignore-secret") || low.contains("secret-shield:ignore")
}

fn is_regex_rule_line(line: &str) -> bool {
    line.contains("Regex::new(")
        || line.contains("RegexSet::new(")
        || (line.contains("pattern:") && line.contains("r\""))
}

fn has_base64_key_chunk(s: &str) -> bool {
    let mut run = 0usize;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '+' | '/' | '=') {
            run += 1;
            if run >= 24 {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

fn has_real_pem_body(lines: &[&str], header_idx: usize, match_end: usize) -> bool {
    let tail = &lines[header_idx][match_end..];
    let cleaned_tail = tail.replace("\\n", " ").replace("\\r", " ");
    if has_base64_key_chunk(&cleaned_tail) {
        return true;
    }

    let mut checked = 0usize;
    for &next_line in lines.iter().skip(header_idx + 1) {
        let trimmed = next_line
            .trim()
            .trim_start_matches(['#', '/', '*', '"', '\''])
            .trim();
        if trimmed.is_empty() {
            continue;
        }
        checked += 1;
        if trimmed.starts_with("Proc-Type:") || trimmed.starts_with("DEK-Info:") {
            return true;
        }
        if has_base64_key_chunk(trimmed) {
            return true;
        }
        if checked >= 3 {
            break;
        }
    }

    false
}

pub fn mask_secret_preview(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() <= 10 {
        return "***".to_string();
    }
    let prefix: String = chars.iter().take(7).collect();
    let suffix: String = chars.iter().skip(chars.len() - 4).collect();
    format!("{}...{}", prefix, suffix)
}

pub fn scan_text_for_secrets(rel_path: &str, text: &str) -> Vec<SecretFinding> {
    let (set, regexes) = layer1_compiled();
    let assign_re = layer2_assignment_regex();
    let lines: Vec<&str> = text.lines().collect();
    let mut findings = Vec::new();
    let mut seen: HashSet<(usize, String)> = HashSet::new();

    for (idx, &line) in lines.iter().enumerate() {
        if has_inline_ignore(line) || is_regex_rule_line(line) {
            continue;
        }
        let line_no = idx + 1;

        // Layer 1: High-precision pattern match
        let matches = set.matches(line);
        for rule_idx in matches.into_iter() {
            let rule = &LAYER1_RULES[rule_idx];
            for m in regexes[rule_idx].find_iter(line) {
                let raw = m.as_str();
                if is_placeholder_value(raw) {
                    continue;
                }
                if rule.id == "pem_private_key" && !has_real_pem_body(&lines, idx, m.end()) {
                    continue;
                }
                if seen.insert((line_no, raw.to_string())) {
                    findings.push(SecretFinding {
                        rel_path: rel_path.to_string(),
                        line: line_no,
                        rule_id: rule.id.to_string(),
                        description: rule.description.to_string(),
                        masked_preview: mask_secret_preview(raw),
                        entropy: None,
                        raw_secret: raw.to_string(),
                    });
                }
            }
        }

        // Layer 2: Generic secret assignments filtered by Shannon entropy >= 3.5 bits/byte
        for caps in assign_re.captures_iter(line) {
            let var_name = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            if is_non_secret_var_name(var_name) {
                continue;
            }
            if let Some(val_m) = caps.get(2) {
                let raw = val_m.as_str();
                if is_placeholder_value(raw) {
                    continue;
                }
                let ent = shannon_entropy(raw);
                if ent >= 3.5 && seen.insert((line_no, raw.to_string())) {
                    findings.push(SecretFinding {
                        rel_path: rel_path.to_string(),
                        line: line_no,
                        rule_id: "generic_high_entropy_secret".to_string(),
                        description: "High-entropy credential assignment".to_string(),
                        masked_preview: mask_secret_preview(raw),
                        entropy: Some((ent * 100.0).round() / 100.0),
                        raw_secret: raw.to_string(),
                    });
                }
            }
        }
    }

    findings
}

pub fn scan_files_for_secrets(files: &[&FileEntry]) -> Vec<SecretFinding> {
    let mut all = Vec::new();
    for f in files {
        if let Some(text) = read_file_safely(&f.abs_path) {
            all.extend(scan_text_for_secrets(&f.rel_path, &text));
        }
    }
    all
}

pub fn redact_secrets_in_text(rel_path: &str, text: &str) -> (String, Vec<SecretFinding>) {
    let findings = scan_text_for_secrets(rel_path, text);
    if findings.is_empty() {
        return (text.to_string(), findings);
    }
    let mut redacted = text.to_string();
    let mut sorted = findings.clone();
    sorted.sort_by(|a, b| b.raw_secret.len().cmp(&a.raw_secret.len()));
    for f in &sorted {
        let replacement = format!("[REDACTED:{}]", f.rule_id.to_uppercase());
        redacted = redacted.replace(&f.raw_secret, &replacement);
    }
    (redacted, findings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detects_and_redacts_layer1_and_layer2_secrets() {
        let fake_aws = format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE1");
        let fake_aws_clean = &fake_aws[..20];
        let fake_gh = format!("ghp_{}", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8");
        let sample = format!(
            "const aws = \"{}\";\nconst gh = \"{}\";\nconst api_key = \"q9X7mP2kL8vN4zR1wT6yB3cF5\";\nconst safe = \"your_api_key_placeholder\";\n",
            fake_aws_clean, fake_gh
        );

        let findings = scan_text_for_secrets("src/config.ts", &sample);
        assert!(findings.iter().any(|f| f.rule_id == "github_token"));
        assert!(findings
            .iter()
            .any(|f| f.rule_id == "generic_high_entropy_secret"));
        assert!(!findings
            .iter()
            .any(|f| f.raw_secret.contains("placeholder")));

        let (redacted, _) = redact_secrets_in_text("src/config.ts", &sample);
        assert!(redacted.contains("[REDACTED:GITHUB_TOKEN]"));
        assert!(redacted.contains("[REDACTED:GENERIC_HIGH_ENTROPY_SECRET]"));
        assert!(!redacted.contains(&fake_gh));
    }

    #[test]
    fn test_ignores_bare_pem_header_fixture_but_catches_real_pem_block() {
        let fixture = "fs::write(root.join(\"private.pem\"), \"-----BEGIN PRIVATE KEY-----\\n\").unwrap();\n";
        assert!(scan_text_for_secrets("crates/smartpatch-core/src/scanner.rs", fixture).is_empty());

        let real_pem = "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7\n-----END PRIVATE KEY-----\n";
        let findings = scan_text_for_secrets("config/server.pem", real_pem);
        assert!(findings.iter().any(|f| f.rule_id == "pem_private_key"));

        let suppressed = "const api_key = \"q9X7mP2kL8vN4zR1wT6yB3cF5\"; // smartpatch:ignore-secret\n";
        assert!(scan_text_for_secrets("src/config.ts", suppressed).is_empty());
    }
}
