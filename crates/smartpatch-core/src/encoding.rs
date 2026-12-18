use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};
use std::fs;
use std::path::Path;

use crate::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    Crlf,
    Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileEncodingMeta {
    pub line_ending: LineEnding,
    pub has_utf8_bom: bool,
    pub encoding: &'static Encoding,
}

impl Default for FileEncodingMeta {
    fn default() -> Self {
        Self {
            line_ending: LineEnding::Lf,
            has_utf8_bom: false,
            encoding: UTF_8,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LoadedFile {
    pub text_lf: String,
    pub meta: FileEncodingMeta,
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

pub fn normalize_line_endings_lf(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_string();
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn detect_line_ending(raw_text: &str) -> LineEnding {
    let bytes = raw_text.as_bytes();
    let mut crlf_count = 0usize;
    let mut lf_only_count = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
            crlf_count += 1;
            i += 2;
            continue;
        }
        if bytes[i] == b'\n' {
            lf_only_count += 1;
        }
        i += 1;
    }
    match (crlf_count, lf_only_count) {
        (0, _) => LineEnding::Lf,
        (_, 0) => LineEnding::Crlf,
        _ => LineEnding::Mixed,
    }
}

pub fn load_file_preserving(path: &Path) -> Result<LoadedFile, CoreError> {
    let bytes = fs::read(path)?;
    let (encoding, has_utf8_bom, raw_decoded) = if let Some((enc, bom_len)) = Encoding::for_bom(&bytes)
    {
        let (cow, _) = enc.decode_without_bom_handling(&bytes[bom_len..]);
        let utf8_bom = enc == UTF_8 && bom_len == 3;
        (enc, utf8_bom, cow.into_owned())
    } else if let Ok(s) = std::str::from_utf8(&bytes) {
        (UTF_8, false, s.to_string())
    } else {
        let (cow, _, _) = WINDOWS_1252.decode(&bytes);
        (WINDOWS_1252, false, cow.into_owned())
    };

    let line_ending = detect_line_ending(&raw_decoded);
    let text_lf = normalize_line_endings_lf(&raw_decoded);

    Ok(LoadedFile {
        text_lf,
        meta: FileEncodingMeta {
            line_ending,
            has_utf8_bom,
            encoding,
        },
    })
}

pub fn read_file_safely(path: &Path) -> Option<String> {
    load_file_preserving(path).ok().map(|f| f.text_lf)
}

pub fn serialize_preserving_encoding(text_lf: &str, meta: &FileEncodingMeta) -> Vec<u8> {
    let normalized = normalize_line_endings_lf(text_lf);
    let with_le = match meta.line_ending {
        LineEnding::Crlf => normalized.replace('\n', "\r\n"),
        LineEnding::Lf | LineEnding::Mixed => normalized,
    };

    let mut out = Vec::with_capacity(with_le.len() + 3);
    if meta.has_utf8_bom && meta.encoding == UTF_8 {
        out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    }
    if meta.encoding == UTF_8 {
        out.extend_from_slice(with_le.as_bytes());
    } else {
        let (encoded, _, _) = meta.encoding.encode(&with_le);
        out.extend_from_slice(&encoded);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_crlf_utf8_bom_roundtrip() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("win.cs");
        let mut raw = vec![0xEF, 0xBB, 0xBF];
        raw.extend_from_slice(b"namespace Demo;\r\npublic class A {}\r\n");
        fs::write(&file, &raw).unwrap();

        let loaded = load_file_preserving(&file).unwrap();
        assert!(loaded.meta.has_utf8_bom);
        assert_eq!(loaded.meta.line_ending, LineEnding::Crlf);
        assert_eq!(loaded.text_lf, "namespace Demo;\npublic class A {}\n");

        let updated = loaded.text_lf.replace("class A", "class B");
        let serialized = serialize_preserving_encoding(&updated, &loaded.meta);
        assert!(serialized.starts_with(&[0xEF, 0xBB, 0xBF]));
        assert_eq!(
            &serialized[3..],
            b"namespace Demo;\r\npublic class B {}\r\n"
        );
    }

    #[test]
    fn test_windows_1252_roundtrip() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("legacy.txt");
        // "café\r\n" in Windows-1252 (0xE9 = é)
        let raw = vec![b'c', b'a', b'f', 0xE9, b'\r', b'\n'];
        fs::write(&file, &raw).unwrap();

        let loaded = load_file_preserving(&file).unwrap();
        assert_eq!(loaded.meta.encoding, WINDOWS_1252);
        assert_eq!(loaded.meta.line_ending, LineEnding::Crlf);
        assert_eq!(loaded.text_lf, "café\n");

        let serialized = serialize_preserving_encoding(&loaded.text_lf, &loaded.meta);
        assert_eq!(serialized, raw);
    }
}
