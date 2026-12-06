#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::io::Write;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::process::{Command, Stdio};

#[cfg(target_os = "linux")]
fn has_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn pipe_to_cmd(program: &str, args: &[&str], text: &str) {
    let Ok(mut child) = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    let _ = child.wait();
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn read_from_cmd(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

pub fn copy(text: &str) {
    #[cfg(target_os = "macos")]
    {
        pipe_to_cmd("pbcopy", &[], text);
    }
    #[cfg(target_os = "linux")]
    {
        if has_wayland() {
            pipe_to_cmd("wl-copy", &[], text);
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = text;
    }
}

pub fn paste() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        return read_from_cmd("pbpaste", &[]);
    }
    #[cfg(target_os = "linux")]
    {
        if has_wayland() {
            return read_from_cmd("wl-paste", &["--no-newline"]);
        }
        return None;
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}
