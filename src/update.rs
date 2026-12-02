use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "dynaroars/vmacs";

pub struct Updater {
    rx: Option<Receiver<String>>,
}

impl Updater {
    pub fn spawn() -> Self {
        if env::var("VMACS_NO_AUTOUPDATE").is_ok_and(|v| v == "1") {
            return Self { rx: None };
        }
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            if let Some(msg) = check_and_update() {
                let _ = tx.send(msg);
            }
        });
        Self { rx: Some(rx) }
    }

    pub fn is_active(&self) -> bool {
        self.rx.is_some()
    }

    pub fn poll(&mut self) -> Option<String> {
        let rx = self.rx.as_ref()?;
        match rx.try_recv() {
            Ok(msg) => {
                self.rx = None;
                Some(msg)
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.rx = None;
                None
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }
}

fn check_and_update() -> Option<String> {
    let api_url = format!("https://api.github.com/repos/{}/releases/latest", REPO);
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "4",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: vmacs",
            &api_url,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }

    let body = String::from_utf8_lossy(&out.stdout);
    let tag = extract_tag_name(&body)?;
    if !is_newer(&tag, VERSION) {
        return None;
    }

    let asset = format!("vmacs-{}-{}", env::consts::OS, env::consts::ARCH);
    let dl_url = format!(
        "https://github.com/{}/releases/download/{}/{}",
        REPO, tag, asset
    );

    let exe_path = env::current_exe().ok()?.canonicalize().ok()?;
    let parent = exe_path.parent()?;
    let tmp_path = parent.join(format!(".vmacs.update.{}", std::process::id()));

    let status = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "15",
            "-H",
            "User-Agent: vmacs",
            "-o",
            tmp_path.to_str()?,
            &dl_url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;

    if !status.success() || !is_valid_binary(&tmp_path) {
        let _ = fs::remove_file(&tmp_path);
        return None;
    }

    if fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o755)).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return None;
    }

    if fs::rename(&tmp_path, &exe_path).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return None;
    }

    Some(format!("Updated vmacs to {} (restart to use)", tag))
}

fn is_valid_binary(path: &Path) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    if bytes.len() < 4 {
        return false;
    }
    // ELF (\x7fELF) or Mach-O (64-bit / universal)
    matches!(
        &bytes[..4],
        b"\x7fELF"
            | [0xcf, 0xfa, 0xed, 0xfe]
            | [0xfe, 0xed, 0xfa, 0xcf]
            | [0xca, 0xfe, 0xba, 0xbe]
    )
}

fn parse_semver(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.trim().strip_prefix('v').unwrap_or(s.trim());
    let s = s.split('-').next()?;
    let mut parts = s.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

fn is_newer(remote_tag: &str, current: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

fn extract_tag_name(json: &str) -> Option<String> {
    let key = "\"tag_name\"";
    let pos = json.find(key)? + key.len();
    let rest = &json[pos..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start().strip_prefix('"')?;
    let end = after.find('"')?;
    Some(after[..end].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_compare() {
        assert!(is_newer("v0.2.1", "0.2.0"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(!is_newer("v0.2.0", "0.2.0"));
        assert!(!is_newer("v0.1.9", "0.2.0"));
    }

    #[test]
    fn test_extract_tag() {
        let sample = r#"{"id": 1, "tag_name": "v0.3.0", "name": "Release"}"#;
        assert_eq!(extract_tag_name(sample).as_deref(), Some("v0.3.0"));
    }
}
