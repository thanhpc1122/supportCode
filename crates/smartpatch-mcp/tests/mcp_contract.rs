use serde_json::{json, Value};
use smartpatch_core::healer::{MARKER_REPLACE, MARKER_SEARCH, TAG_PATCH};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use tempfile::tempdir;

fn send_and_recv(
    stdin: &mut impl Write,
    reader: &mut BufReader<impl std::io::Read>,
    req: &Value,
) -> Value {
    writeln!(stdin, "{}", serde_json::to_string(req).unwrap()).unwrap();
    stdin.flush().unwrap();
    let mut line = String::new();
    let n = reader.read_line(&mut line).unwrap();
    assert!(n > 0, "MCP server closed stdout unexpectedly");
    serde_json::from_str(line.trim()).expect("valid JSON-RPC response")
}

#[test]
fn test_mcp_stdio_lifecycle_bundle_apply_and_rollback() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.rs"),
        "mod helper;\nfn main() {\n    let x = 1;\n    helper::run(x);\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/helper.rs"),
        "pub fn run(val: i32) {\n    println!(\"{}\", val);\n}\n",
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_smartpatch-mcp");
    let mut child = Command::new(bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn smartpatch-mcp");

    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    // 1. Initialize with 2025-03-26
    let init_resp = send_and_recv(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "test-client", "version": "1.0.0" }
            }
        }),
    );
    assert_eq!(init_resp["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(init_resp["result"]["serverInfo"]["name"], "smartpatch-mcp");

    // 2. Notification must produce NO output
    writeln!(
        stdin,
        "{}",
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
    )
    .unwrap();
    stdin.flush().unwrap();

    // 3. List tools
    let list_resp = send_and_recv(
        &mut stdin,
        &mut reader,
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
    );
    let tools = list_resp["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 7);

    // 4. Suggest outlines from src/main.rs
    let suggest_resp = send_and_recv(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "smartpatch_suggest_outlines",
                "arguments": {
                    "project_root": root.to_str().unwrap(),
                    "full_files": ["src/main.rs"]
                }
            }
        }),
    );
    assert_eq!(suggest_resp["result"]["isError"], false);
    let suggest_body: Value =
        serde_json::from_str(suggest_resp["result"]["content"][0]["text"].as_str().unwrap())
            .unwrap();
    assert_eq!(suggest_body["suggestions"][0]["rel_path"], "src/helper.rs");

    // 5. Bundle (wwtxt default) with auto_suggest_outlines
    let bundle_resp = send_and_recv(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "smartpatch_bundle",
                "arguments": {
                    "project_root": root.to_str().unwrap(),
                    "full_files": ["src/main.rs"],
                    "auto_suggest_outlines": true
                }
            }
        }),
    );
    assert_eq!(bundle_resp["result"]["isError"], false);
    let bundle_body: Value =
        serde_json::from_str(bundle_resp["result"]["content"][0]["text"].as_str().unwrap())
            .unwrap();
    assert_eq!(bundle_body["status"], "ok");
    assert_eq!(bundle_body["file_counts"]["full"], 1);
    assert_eq!(bundle_body["file_counts"]["outline"], 1);
    let tree_text = bundle_body["tree_text"].as_str().unwrap();
    assert!(!tree_text.trim().is_empty());
    let tree_file_path = bundle_body["tree_file_path"].as_str().unwrap();
    assert!(std::path::Path::new(tree_file_path).is_file());
    assert!(tree_file_path.ends_with("BundleTree.txt"));
    let created_files = bundle_body["created_files"].as_array().unwrap();
    assert!(!created_files.iter().any(|v| v.as_str() == Some("BundleTree.txt")));
    let prompt_text = bundle_body["prompt_text"].as_str().unwrap();
    assert!(prompt_text.contains("ELITE SMARTPATCH"));
    let tree_pos = prompt_text.find(tree_text).expect("tree_text in prompt_text");
    let prompt_pos = prompt_text
        .find("ELITE SMARTPATCH")
        .expect("ELITE SMARTPATCH in prompt_text");
    assert!(tree_pos < prompt_pos, "tree_text must appear before ELITE SMARTPATCH");
    let bundle_abs = bundle_body["absolute_file_path"].as_str().unwrap();
    assert!(std::path::Path::new(bundle_abs).is_file());
    let bundled_text = fs::read_to_string(bundle_abs).unwrap();
    assert!(bundled_text.contains("--- OUTLINE: src/helper.rs ---"));

    // 6. Apply patch via inline payload
    let sep = concat!("==", "==");
    let patch_payload = format!(
        "{tp} src/main.rs@@\n{ms}\n    let x = 1;\n{sep}\n    let x = 42;\n{mr}\n",
        tp = TAG_PATCH,
        ms = MARKER_SEARCH,
        sep = sep,
        mr = MARKER_REPLACE
    );
    let apply_resp = send_and_recv(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "smartpatch_apply",
                "arguments": {
                    "project_root": root.to_str().unwrap(),
                    "from_clipboard": false,
                    "payload": patch_payload,
                    "note": "mcp apply test"
                }
            }
        }),
    );
    assert_eq!(apply_resp["result"]["isError"], false);
    let apply_body: Value =
        serde_json::from_str(apply_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(apply_body["status"], "success");
    assert!(fs::read_to_string(root.join("src/main.rs"))
        .unwrap()
        .contains("let x = 42;"));

    // 7. Rollback before #1
    let rb_resp = send_and_recv(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "smartpatch_rollback",
                "arguments": {
                    "project_root": root.to_str().unwrap(),
                    "to": "#1",
                    "before": true
                }
            }
        }),
    );
    assert_eq!(rb_resp["result"]["isError"], false);
    assert!(fs::read_to_string(root.join("src/main.rs"))
        .unwrap()
        .contains("let x = 1;"));

    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success());
}

#[test]
fn test_mcp_bundle_with_visual_pdf() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("plots")).unwrap();
    fs::write(root.join("src/train.py"), "def train():\n    return 0.01\n").unwrap();

    let img_path = root.join("plots/loss.png");
    let img = image::RgbImage::from_pixel(64, 48, image::Rgb([30, 140, 220]));
    image::DynamicImage::ImageRgb8(img)
        .save_with_format(&img_path, image::ImageFormat::Png)
        .unwrap();

    let bin = env!("CARGO_BIN_EXE_smartpatch-mcp");
    let mut child = Command::new(bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn smartpatch-mcp");

    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    let _ = send_and_recv(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "test-client", "version": "1.0.0" }
            }
        }),
    );

    let bundle_resp = send_and_recv(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "smartpatch_bundle",
                "arguments": {
                    "project_root": root.to_str().unwrap(),
                    "full_files": ["src/train.py"],
                    "images": [
                        { "path": "plots/loss.png", "note": "Epoch 10 validation loss" }
                    ]
                }
            }
        }),
    );
    assert_eq!(bundle_resp["result"]["isError"], false);
    let body: Value =
        serde_json::from_str(bundle_resp["result"]["content"][0]["text"].as_str().unwrap())
            .unwrap();
    assert_eq!(body["status"], "ok");
    assert_eq!(body["file_counts"]["full"], 1);
    assert_eq!(body["file_counts"]["images"], 1);
    assert_eq!(body["visual_image_count"], 1);

    let pdf_path = body["visual_pdf_path"].as_str().unwrap();
    let pdf_bytes = fs::read(pdf_path).unwrap();
    assert!(pdf_bytes.starts_with(b"%PDF-"));

    let code_bundle_path = body["absolute_file_path"].as_str().unwrap();
    let code_text = fs::read_to_string(code_bundle_path).unwrap();
    assert!(code_text.contains("ATTACHED IMAGES (VISUAL BUNDLE: VisualBundle.pdf)"));
    assert!(code_text.contains("[Image 1/1] Path: plots/loss.png"));

    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success());
}

#[test]
fn test_mcp_web_execute_schema_and_mock_bridge() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("WWtxt")).unwrap();
    fs::write(root.join("WWtxt/CodeBundle_Merged.txt"), "bundle content\n").unwrap();
    let fixture_tree = ".\n└── src\n    └── main.rs";
    fs::write(root.join("WWtxt/BundleTree.txt"), format!("{}\n", fixture_tree)).unwrap();

    let sep = concat!("==", "==");
    let mock_patch = format!(
        "{tp} src/main.rs@@\\n{ms}\\nlet x = 1;\\n{sep}\\nlet x = 99;\\n{mr}",
        tp = TAG_PATCH,
        ms = MARKER_SEARCH,
        sep = sep,
        mr = MARKER_REPLACE
    );
    let captured_prompt_path = root.join("captured_prompt.txt");
    let captured_prompt_js = captured_prompt_path.to_string_lossy().replace('\\', "\\\\");
    let mock_script = root.join("mock_bridge.mjs");
    fs::write(
        &mock_script,
        format!(
            "import fs from 'node:fs';\n\
             let data = '';\n\
             process.stdin.on('data', (c) => (data += c));\n\
             process.stdin.on('end', () => {{\n\
               const req = JSON.parse(data);\n\
               fs.writeFileSync('{captured_path}', req.prompt || '', 'utf8');\n\
               process.stderr.write('mock bridge received provider=' + req.provider + '\\n');\n\
               const patch = \"{patch}\";\n\
               process.stdout.write(JSON.stringify({{\n\
                 status: 'ok',\n\
                 provider: req.provider,\n\
                 provider_url: 'https://gemini.google.com/app/mock-session',\n\
                 profile_dir: 'C:\\\\ChromeDevData',\n\
                 summary: 'Summary: Modified 1 files, created 0 files across 1 code blocks.',\n\
                 patch_text: patch,\n\
                 char_count: patch.length\n\
               }}) + '\\n');\n\
             }});\n",
            captured_path = captured_prompt_js,
            patch = mock_patch
        ),
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_smartpatch-mcp");
    let mut child = Command::new(bin)
        .env("SMARTPATCH_BRIDGE_SCRIPT", &mock_script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn smartpatch-mcp");

    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    let _ = send_and_recv(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "test-client", "version": "1.0.0" }
            }
        }),
    );

    let list_resp = send_and_recv(
        &mut stdin,
        &mut reader,
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
    );
    let tools = list_resp["result"]["tools"].as_array().unwrap();
    let web_tool = tools
        .iter()
        .find(|t| t["name"] == "smartpatch_web_execute")
        .expect("smartpatch_web_execute in tools/list");
    let props = web_tool["inputSchema"]["properties"].as_object().unwrap();
    for expected_key in [
        "project_root",
        "provider",
        "files",
        "prompt",
        "include_elite_prompt",
        "include_tree",
        "model",
        "timeout_sec",
        "login_only",
        "new_chat",
        "auto_write_clipboard",
    ] {
        assert!(
            props.contains_key(expected_key),
            "Missing schema property: {}",
            expected_key
        );
    }

    let exec_resp = send_and_recv(
        &mut stdin,
        &mut reader,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "smartpatch_web_execute",
                "arguments": {
                    "project_root": root.to_str().unwrap(),
                    "provider": "gemini",
                    "prompt": "Update x to 99",
                    "auto_write_clipboard": false
                }
            }
        }),
    );
    assert_eq!(exec_resp["result"]["isError"], false);
    let body: Value =
        serde_json::from_str(exec_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["status"], "ok");
    assert!(body.get("patch_text").is_none());
    assert!(body["patch_bytes"].as_u64().unwrap() > 10);
    assert_eq!(body["attached_files_count"], 1);
    assert_eq!(body["tree_included"], true);
    assert_eq!(body["profile_dir"], "C:\\ChromeDevData");
    let captured_prompt = fs::read_to_string(&captured_prompt_path).unwrap();
    assert!(captured_prompt.starts_with(fixture_tree));
    let tree_idx = captured_prompt.find(fixture_tree).unwrap();
    let elite_idx = captured_prompt.find("ELITE SMARTPATCH").unwrap();
    let work_idx = captured_prompt.find("Update x to 99").unwrap();
    assert!(tree_idx < elite_idx && elite_idx < work_idx);
    assert_eq!(
        body["summary"],
        "Summary: Modified 1 files, created 0 files across 1 code blocks."
    );

    let last_patch_path = body["last_patch_path"].as_str().unwrap();
    let saved_patch = fs::read_to_string(last_patch_path).unwrap();
    assert!(saved_patch.contains("let x = 99;"));
    assert!(saved_patch.contains(TAG_PATCH));

    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success());
}
