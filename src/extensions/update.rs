use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GIT_SHA: &str = env!("VMACS_GIT_SHA");
const COMMIT_TS: &str = env!("VMACS_COMMIT_TS");
const REPO: &str = "dynaroars/vmacs";

pub fn version_string() -> String {
    if GIT_SHA.is_empty() || GIT_SHA == "unknown" {
        format!("vmacs {}", VERSION)
    } else {
        format!("vmacs {} ({})", VERSION, GIT_SHA)
    }
}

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
    let commit_url = format!(
        "https://github.com/{}/releases/download/latest/COMMIT",
        REPO
    );
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "4",
            "-H",
            "User-Agent: vmacs",
            &commit_url,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }

    let body = String::from_utf8_lossy(&out.stdout);
    let (remote_sha, remote_ts) = parse_commit_info(&body)?;
    let local_ts: u64 = COMMIT_TS.parse().unwrap_or(0);
    if !should_update(&remote_sha, remote_ts, GIT_SHA, local_ts) {
        return None;
    }

    let asset = format!("vmacs-{}-{}", env::consts::OS, env::consts::ARCH);
    let dl_url = format!(
        "https://github.com/{}/releases/download/latest/{}",
        REPO, asset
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

    Some(format!("Updated vmacs to {} (restart to use)", remote_sha))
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
        b"\x7fELF" | [0xcf, 0xfa, 0xed, 0xfe] | [0xfe, 0xed, 0xfa, 0xcf] | [0xca, 0xfe, 0xba, 0xbe]
    )
}

fn parse_commit_info(text: &str) -> Option<(String, u64)> {
    let mut parts = text.split_whitespace();
    let sha = parts.next()?;
    let ts: u64 = parts.next()?.parse().ok()?;
    if !(7..=40).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some((sha[..7].to_ascii_lowercase(), ts))
}

fn should_update(remote_sha: &str, remote_ts: u64, local_sha: &str, local_ts: u64) -> bool {
    if remote_sha.eq_ignore_ascii_case(local_sha) {
        return false;
    }
    remote_ts > local_ts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_commit_info() {
        assert_eq!(
            parse_commit_info("0b92643 1796230599\n"),
            Some(("0b92643".to_string(), 1796230599))
        );
        assert_eq!(parse_commit_info("not-a-sha 123"), None);
        assert_eq!(parse_commit_info("0b92643"), None);
    }

    #[test]
    fn test_should_update() {
        assert!(should_update("abcdef1", 200, "1234567", 100));
        assert!(!should_update("1234567", 200, "1234567", 100));
        assert!(!should_update("abcdef1", 100, "1234567", 200));
        assert!(!should_update("abcdef1", 100, "1234567", 100));
    }
}
