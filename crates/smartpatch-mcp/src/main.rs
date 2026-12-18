mod tools;

use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

const PROTOCOL_LATEST: &str = "2025-03-26";
const PROTOCOL_FALLBACK: &str = "2024-11-05";

fn init_tracing_stderr() {
    let _ = tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .try_init();
}

fn negotiate_protocol_version(params: &Value) -> &'static str {
    match params.get("protocolVersion").and_then(|v| v.as_str()) {
        Some(PROTOCOL_FALLBACK) => PROTOCOL_FALLBACK,
        _ => PROTOCOL_LATEST,
    }
}

fn make_result_response(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn make_error_response(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn handle_request(msg: &Value) -> Option<Value> {
    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let id = msg.get("id").cloned();

    // JSON-RPC notifications (no `id`) MUST NOT produce a response
    let Some(req_id) = id else {
        tracing::debug!("Received notification: {}", method);
        return None;
    };

    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

    let resp = match method {
        "initialize" => {
            let negotiated = negotiate_protocol_version(&params);
            make_result_response(
                req_id,
                json!({
                    "protocolVersion": negotiated,
                    "capabilities": {
                        "tools": {
                            "listChanged": false
                        }
                    },
                    "serverInfo": {
                        "name": "smartpatch-mcp",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "instructions": "SmartPatch MCP server for two-slot (Full + Outline) AI context bundling, opt-in Image-to-PDF visual bundling, automated persistent-Chrome Web AI execution, Secret Shield protection, and deterministic SHA-256 transactional patching."
                }),
            )
        }
        "ping" => make_result_response(req_id, json!({})),
        "tools/list" => make_result_response(
            req_id,
            json!({
                "tools": tools::tool_definitions()
            }),
        ),
        "tools/call" => {
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if tool_name.is_empty() {
                make_error_response(req_id, -32602, "Missing required parameter: name")
            } else {
                let outcome = tools::dispatch_tool_call(tool_name, &args);
                let text = serde_json::to_string(&outcome.payload)
                    .unwrap_or_else(|e| format!("{{\"error\":\"{}\"}}", e));
                make_result_response(
                    req_id,
                    json!({
                        "content": [
                            {
                                "type": "text",
                                "text": text
                            }
                        ],
                        "isError": outcome.is_error
                    }),
                )
            }
        }
        _ => make_error_response(req_id, -32601, &format!("Method not found: {}", method)),
    };

    Some(resp)
}

fn write_json_line<W: Write>(out: &mut W, value: &Value) -> io::Result<()> {
    let serialized = serde_json::to_string(value)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    writeln!(out, "{}", serialized)?;
    out.flush()
}

fn main() {
    init_tracing_stderr();

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut writer = io::BufWriter::new(stdout.lock());
    let mut line = String::new();

    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match serde_json::from_str::<Value>(trimmed) {
                    Ok(msg) => {
                        if let Some(resp) = handle_request(&msg) {
                            if let Err(e) = write_json_line(&mut writer, &resp) {
                                tracing::error!("Failed writing MCP response: {}", e);
                                break;
                            }
                        }
                    }
                    Err(e) => {
                        let err_resp =
                            make_error_response(Value::Null, -32700, &format!("Parse error: {}", e));
                        if write_json_line(&mut writer, &err_resp).is_err() {
                            break;
                        }
                    }
                }
            }
            Err(e) => {
                tracing::error!("Failed reading stdin: {}", e);
                break;
            }
        }
    }
}
