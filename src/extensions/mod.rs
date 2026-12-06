use std::env;
use std::path::PathBuf;

pub mod ai;
pub mod clipboard;
pub mod doc;
pub mod hilite;
pub mod recent;
pub mod todo;
pub mod update;

pub(crate) fn state_path(name: &str) -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_STATE_HOME") {
        if !xdg.is_empty() {
            return Some(PathBuf::from(xdg).join("vmacs").join(name));
        }
    }
    let home = env::var("HOME").ok()?;
    if home.is_empty() {
        return None;
    }
    Some(
        PathBuf::from(home)
            .join(".local")
            .join("state")
            .join("vmacs")
            .join(name),
    )
}
