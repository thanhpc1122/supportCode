use serde::Serialize;
use std::io::{self, Write};
use std::process::ExitCode;

pub const EXIT_SUCCESS: u8 = 0;
pub const EXIT_FATAL: u8 = 1;
pub const EXIT_RECOVERABLE: u8 = 2;

#[derive(Debug, Serialize)]
pub struct FatalErrorPayload {
    pub schema_version: u32,
    pub status: &'static str,
    pub error: FatalErrorDetail,
}

#[derive(Debug, Serialize)]
pub struct FatalErrorDetail {
    pub code: String,
    pub message: String,
}

pub fn write_stdout_line(line: &str) -> ExitCode {
    let mut out = io::stdout().lock();
    match writeln!(out, "{}", line) {
        Ok(()) => ExitCode::from(EXIT_SUCCESS),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::from(EXIT_SUCCESS),
        Err(_) => ExitCode::from(EXIT_FATAL),
    }
}

pub fn emit_json<T: Serialize>(value: &T, pretty: bool, exit_code: u8) -> ExitCode {
    let rendered = if pretty {
        serde_json::to_string_pretty(value)
    } else {
        serde_json::to_string(value)
    };
    match rendered {
        Ok(s) => {
            let mut out = io::stdout().lock();
            if let Err(e) = writeln!(out, "{}", s) {
                if e.kind() == io::ErrorKind::BrokenPipe {
                    return ExitCode::from(exit_code);
                }
                return ExitCode::from(EXIT_FATAL);
            }
            ExitCode::from(exit_code)
        }
        Err(e) => emit_fatal("serialization_error", &e.to_string(), true, pretty),
    }
}

pub fn emit_fatal(code: &str, message: &str, json: bool, pretty: bool) -> ExitCode {
    if json {
        let payload = FatalErrorPayload {
            schema_version: 1,
            status: "fatal_error",
            error: FatalErrorDetail {
                code: code.to_string(),
                message: message.to_string(),
            },
        };
        let _ = emit_json(&payload, pretty, EXIT_FATAL);
    } else {
        let _ = writeln!(io::stderr(), "error [{}]: {}", code, message);
    }
    ExitCode::from(EXIT_FATAL)
}
