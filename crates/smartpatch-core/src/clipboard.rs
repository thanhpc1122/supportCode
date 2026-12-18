use std::io::{self, IsTerminal, Read};
use std::path::Path;
use std::thread;
use std::time::Duration;
use thiserror::Error;

const WIN_BACKOFF_MS: [u64; 6] = [15, 30, 60, 100, 150, 200];

#[derive(Debug, Error)]
pub enum ClipboardError {
    #[error("Clipboard is empty")]
    Empty,
    #[error("Clipboard does not contain plain text")]
    NonText,
    #[error("Clipboard read timed out")]
    Timeout,
    #[error("Clipboard busy or occupied: {0}")]
    Occupied(String),
    #[error("Failed spawning clipboard helper: {0}")]
    SpawnFailed(#[from] io::Error),
    #[error("Clipboard helper exited with code {0}")]
    NonZeroExit(i32),
    #[error("Clipboard error: {0}")]
    Backend(String),
}

impl ClipboardError {
    pub fn error_code(&self) -> &'static str {
        match self {
            ClipboardError::Empty => "clipboard_empty",
            ClipboardError::NonText => "clipboard_non_text",
            ClipboardError::Timeout => "clipboard_timeout",
            ClipboardError::Occupied(_) => "clipboard_occupied",
            _ => "clipboard_error",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardMode {
    Cli,
    Gui,
}

fn read_arboard_with_retry() -> Result<String, ClipboardError> {
    let mut last_err = String::new();
    for (idx, delay) in WIN_BACKOFF_MS.iter().enumerate() {
        match arboard::Clipboard::new().and_then(|mut cb| cb.get_text()) {
            Ok(txt) => {
                if txt.trim().is_empty() {
                    return Err(ClipboardError::Empty);
                }
                return Ok(txt);
            }
            Err(arboard::Error::ContentNotAvailable) => return Err(ClipboardError::Empty),
            Err(arboard::Error::ClipboardOccupied) => {
                last_err = "ClipboardOccupied".to_string();
                if idx + 1 < WIN_BACKOFF_MS.len() {
                    thread::sleep(Duration::from_millis(*delay));
                    continue;
                }
                return Err(ClipboardError::Occupied(last_err));
            }
            Err(e) => {
                last_err = e.to_string();
                if idx + 1 < WIN_BACKOFF_MS.len() {
                    thread::sleep(Duration::from_millis(*delay));
                    continue;
                }
            }
        }
    }
    Err(ClipboardError::Backend(last_err))
}

fn write_arboard_with_retry(text: &str) -> Result<(), ClipboardError> {
    let mut last_err = String::new();
    for (idx, delay) in WIN_BACKOFF_MS.iter().enumerate() {
        match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text.to_string())) {
            Ok(()) => return Ok(()),
            Err(arboard::Error::ClipboardOccupied) => {
                last_err = "ClipboardOccupied".to_string();
                if idx + 1 < WIN_BACKOFF_MS.len() {
                    thread::sleep(Duration::from_millis(*delay));
                    continue;
                }
                return Err(ClipboardError::Occupied(last_err));
            }
            Err(e) => {
                last_err = e.to_string();
                if idx + 1 < WIN_BACKOFF_MS.len() {
                    thread::sleep(Duration::from_millis(*delay));
                    continue;
                }
            }
        }
    }
    Err(ClipboardError::Backend(last_err))
}

#[cfg(target_os = "linux")]
fn run_command_with_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<(i32, Vec<u8>, Vec<u8>), ClipboardError> {
    use std::process::{Command, Stdio};
    use std::time::Instant;

    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let start = Instant::now();
    loop {
        match child.try_wait()? {
            Some(status) => {
                let mut stdout_buf = Vec::new();
                let mut stderr_buf = Vec::new();
                if let Some(mut so) = child.stdout.take() {
                    let _ = so.read_to_end(&mut stdout_buf);
                }
                if let Some(mut se) = child.stderr.take() {
                    let _ = se.read_to_end(&mut stderr_buf);
                }
                return Ok((status.code().unwrap_or(-1), stdout_buf, stderr_buf));
            }
            None => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ClipboardError::Timeout);
                }
                thread::sleep(Duration::from_millis(15));
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn read_via_wl_paste() -> Result<String, ClipboardError> {
    let timeout = Duration::from_secs(3);
    let (code, stdout, stderr) = run_command_with_timeout(
        "wl-paste",
        &["--no-newline", "--type", "text/plain;charset=utf-8"],
        timeout,
    )?;
    if code == 0 {
        let s = String::from_utf8_lossy(&stdout).into_owned();
        if s.trim().is_empty() {
            return Err(ClipboardError::Empty);
        }
        return Ok(s);
    }

    let err_low = String::from_utf8_lossy(&stderr).to_lowercase();
    if err_low.contains("nothing is copied") || err_low.contains("no selection") {
        return Err(ClipboardError::Empty);
    }

    // Fallback to plain wl-paste --no-newline (some apps only advertise text/plain)
    let (code2, stdout2, stderr2) =
        run_command_with_timeout("wl-paste", &["--no-newline"], timeout)?;
    if code2 == 0 {
        if stdout2.contains(&0) {
            return Err(ClipboardError::NonText);
        }
        let s = String::from_utf8_lossy(&stdout2).into_owned();
        if s.trim().is_empty() {
            return Err(ClipboardError::Empty);
        }
        return Ok(s);
    }
    let err2_low = String::from_utf8_lossy(&stderr2).to_lowercase();
    if err2_low.contains("nothing is copied") || err2_low.contains("no selection") {
        return Err(ClipboardError::Empty);
    }
    if err2_low.contains("no suitable type") || err2_low.contains("image/") {
        return Err(ClipboardError::NonText);
    }
    Err(ClipboardError::NonZeroExit(code2))
}

#[cfg(target_os = "linux")]
fn write_via_wl_copy(text: &str, exclude_history: bool) -> Result<(), ClipboardError> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let mut cmd = Command::new("wl-copy");
    cmd.args(["--type", "text/plain;charset=utf-8"]);
    if exclude_history {
        cmd.arg("--sensitive");
    }
    // Critical: stdout and stderr MUST be null so the forked wl-copy daemon never hangs pipes
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes())?;
    }
    let status = child.wait()?;
    if status.success() {
        Ok(())
    } else {
        Err(ClipboardError::NonZeroExit(status.code().unwrap_or(-1)))
    }
}

#[cfg(target_os = "linux")]
fn write_via_xclip(text: &str) -> Result<(), ClipboardError> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let mut child = Command::new("xclip")
        .args(["-i", "-selection", "clipboard"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes())?;
    }
    let status = child.wait()?;
    if status.success() {
        Ok(())
    } else {
        Err(ClipboardError::NonZeroExit(status.code().unwrap_or(-1)))
    }
}

#[cfg(target_os = "linux")]
fn spawn_detached_clipboard_server(text: &str) -> Result<(), ClipboardError> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let exe = std::env::current_exe()?;
    let mut child = Command::new(exe)
        .arg("__serve-clipboard")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes())?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn serve_clipboard_from_stdin() -> Result<(), ClipboardError> {
    use arboard::SetExtLinux;

    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    let mut cb = arboard::Clipboard::new().map_err(|e| ClipboardError::Backend(e.to_string()))?;
    cb.set()
        .wait()
        .text(buf)
        .map_err(|e| ClipboardError::Backend(e.to_string()))
}

#[cfg(not(target_os = "linux"))]
pub fn serve_clipboard_from_stdin() -> Result<(), ClipboardError> {
    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    write_arboard_with_retry(&buf)
}

pub fn read_clipboard_text(mode: ClipboardMode) -> Result<String, ClipboardError> {
    #[cfg(target_os = "linux")]
    {
        let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        if mode == ClipboardMode::Cli && is_wayland && which::which("wl-paste").is_ok() {
            match read_via_wl_paste() {
                Ok(txt) => return Ok(txt),
                Err(ClipboardError::Empty) => return Err(ClipboardError::Empty),
                Err(ClipboardError::NonText) => return Err(ClipboardError::NonText),
                Err(_) => return read_arboard_with_retry(),
            }
        }
        if mode == ClipboardMode::Gui {
            match read_arboard_with_retry() {
                Ok(txt) => return Ok(txt),
                Err(_) if is_wayland && which::which("wl-paste").is_ok() => {
                    return read_via_wl_paste();
                }
                Err(e) => return Err(e),
            }
        }
        if !is_wayland && which::which("xclip").is_ok() {
            if let Ok((0, out, _)) = run_command_with_timeout(
                "xclip",
                &["-o", "-selection", "clipboard"],
                Duration::from_secs(3),
            ) {
                let s = String::from_utf8_lossy(&out).into_owned();
                if s.trim().is_empty() {
                    return Err(ClipboardError::Empty);
                }
                return Ok(s);
            }
        }
    }

    let _ = mode;
    read_arboard_with_retry()
}

pub fn write_clipboard_text(
    text: &str,
    mode: ClipboardMode,
    exclude_from_history: bool,
) -> Result<(), ClipboardError> {
    #[cfg(target_os = "linux")]
    {
        let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        if is_wayland && which::which("wl-copy").is_ok() {
            if mode == ClipboardMode::Cli || exclude_from_history {
                return write_via_wl_copy(text, exclude_from_history);
            }
            if write_arboard_with_retry(text).is_ok() {
                return Ok(());
            }
            return write_via_wl_copy(text, exclude_from_history);
        }
        if mode == ClipboardMode::Cli {
            if !is_wayland && which::which("xclip").is_ok() {
                return write_via_xclip(text);
            }
            return spawn_detached_clipboard_server(text);
        }
    }

    let _ = (mode, exclude_from_history);
    write_arboard_with_retry(text)
}

pub fn read_payload_from_file_or_stdin(path_arg: &str) -> Result<String, String> {
    if path_arg == "-" {
        if io::stdin().is_terminal() {
            return Err(
                "Refusing to read payload from interactive terminal stdin (pipe data into stdin)."
                    .into(),
            );
        }
        let mut buf = String::new();
        io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("Failed reading stdin: {}", e))?;
        if buf.trim().is_empty() {
            return Err("Stdin payload is empty.".into());
        }
        return Ok(buf);
    }

    let path = Path::new(path_arg);
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("Failed reading payload file {}: {}", path.display(), e))?;
    if content.trim().is_empty() {
        return Err(format!("Payload file {} is empty.", path.display()));
    }
    Ok(content)
}
