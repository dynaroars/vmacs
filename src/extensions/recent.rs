use std::env;
use std::fs;
use std::path::Path;

use crate::display::{Overlay, OverlayRow};
use crate::key::{Key, read_key};

const MAX_RECENT: usize = 50;
const MAX_PLACES: usize = 200;

fn state_file_path() -> Option<std::path::PathBuf> {
    super::state_path("recent")
}

fn places_file_path() -> Option<std::path::PathBuf> {
    super::state_path("places")
}

fn resolve_abs_path(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let p = Path::new(path);
    if p.is_dir() {
        return None;
    }
    let abs = if let Ok(canon) = fs::canonicalize(p) {
        canon
    } else if p.is_absolute() {
        p.to_path_buf()
    } else {
        env::current_dir().ok()?.join(p)
    };
    Some(abs.to_string_lossy().into_owned())
}

fn read_list(store: &Path) -> Vec<String> {
    let Ok(content) = fs::read_to_string(store) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in content.lines() {
        let line = line.trim();
        if !line.is_empty() && !out.iter().any(|s| s == line) {
            out.push(line.to_string());
        }
    }
    out
}

fn write_list(store: &Path, items: &[String]) {
    if let Some(parent) = store.parent() {
        if fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let mut data = String::new();
    for item in items.iter().take(MAX_RECENT) {
        data.push_str(item);
        data.push('\n');
    }
    let _ = fs::write(store, data);
}

fn record_in(store: &Path, abs_path: &str) {
    let mut items = read_list(store);
    items.retain(|p| p != abs_path);
    items.insert(0, abs_path.to_string());
    items.truncate(MAX_RECENT);
    write_list(store, &items);
}

fn remove_in(store: &Path, path: &str) {
    let mut items = read_list(store);
    let before = items.len();
    items.retain(|p| p != path);
    if items.len() != before {
        write_list(store, &items);
    }
}

pub fn load() -> Vec<String> {
    let Some(store) = state_file_path() else {
        return Vec::new();
    };
    read_list(&store)
        .into_iter()
        .filter(|p| Path::new(p).is_file())
        .collect()
}

pub fn record(path: &str) {
    let Some(store) = state_file_path() else {
        return;
    };
    let Some(abs) = resolve_abs_path(path) else {
        return;
    };
    record_in(&store, &abs);
}

pub fn remove(path: &str) {
    let Some(store) = state_file_path() else {
        return;
    };
    remove_in(&store, path);
}

fn read_places(store: &Path) -> Vec<(String, usize)> {
    let Ok(content) = fs::read_to_string(store) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in content.lines() {
        if let Some((pt_str, path)) = line.split_once('\t') {
            if let Ok(pt) = pt_str.trim().parse::<usize>() {
                let path = path.trim();
                if !path.is_empty() && !out.iter().any(|(p, _)| p == path) {
                    out.push((path.to_string(), pt));
                }
            }
        }
    }
    out
}

fn save_place_in(store: &Path, abs_path: &str, point: usize) {
    let mut places = read_places(store);
    places.retain(|(p, _)| p != abs_path);
    places.insert(0, (abs_path.to_string(), point));
    places.truncate(MAX_PLACES);
    if let Some(parent) = store.parent() {
        if fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let mut data = String::new();
    for (p, pt) in &places {
        data.push_str(&format!("{}\t{}\n", pt, p));
    }
    let _ = fs::write(store, data);
}

fn load_place_in(store: &Path, abs_path: &str) -> Option<usize> {
    read_places(store)
        .into_iter()
        .find(|(p, _)| p == abs_path)
        .map(|(_, pt)| pt)
}

pub fn save_place(path: &str, point: usize) {
    let Some(store) = places_file_path() else {
        return;
    };
    let Some(abs) = resolve_abs_path(path) else {
        return;
    };
    save_place_in(&store, &abs, point);
}

pub fn load_place(path: &str) -> Option<usize> {
    let store = places_file_path()?;
    let abs = resolve_abs_path(path)?;
    load_place_in(&store, &abs)
}

pub fn display_path(path: &str) -> String {
    if let Ok(home) = env::var("HOME") {
        if !home.is_empty() {
            let prefix = format!("{}/", home.trim_end_matches('/'));
            if let Some(rest) = path.strip_prefix(&prefix) {
                return format!("~/{}", rest);
            }
        }
    }
    path.to_string()
}

impl crate::editor::Editor {
    pub(crate) fn recent_files(&mut self) {
        let mut files = load();
        if files.is_empty() {
            self.set_msg("No recent files");
            return;
        }
        let mut selected = 0usize;
        let mut pending_key: Option<Key> = None;

        loop {
            if files.is_empty() {
                break;
            }
            selected = selected.min(files.len() - 1);
            let rows = files
                .iter()
                .map(|p| OverlayRow::plain(format!("  {}", display_path(p))))
                .collect();
            self.overlay = Some(Overlay {
                header: format!(
                    " *Recent Files* ({}) — RET: open  d: remove  q: quit ",
                    files.len()
                ),
                rows,
                selected,
            });
            let prompt = "Recent files: C-n/C-p move, C-s/C-r search, RET open, d remove, q quit";
            self.render(Some((prompt, prompt.len())));

            let Some(k) = pending_key.take().or_else(|| read_key(&self.term)) else {
                break;
            };
            match k {
                Key::Ctrl(b'n') | Key::Down => {
                    if selected + 1 < files.len() {
                        selected += 1;
                    }
                }
                Key::Ctrl(b'p') | Key::Up => {
                    selected = selected.saturating_sub(1);
                }
                Key::Ctrl(b's') => {
                    pending_key = self.overlay_isearch(&mut selected, true);
                }
                Key::Ctrl(b'r') => {
                    pending_key = self.overlay_isearch(&mut selected, false);
                }
                Key::Enter => {
                    let path = files[selected].clone();
                    self.overlay = None;
                    self.open_file(&path);
                    return;
                }
                Key::Char('d' | 'D' | 'k' | 'K') => {
                    let removed = files.remove(selected);
                    remove(&removed);
                }
                Key::Char('q' | 'Q') | Key::Ctrl(b'g') | Key::Esc => {
                    break;
                }
                Key::Resize => self.resize(),
                _ => {}
            }
        }
        self.overlay = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_deduplicates_moves_to_front_and_removes() {
        let dir = env::temp_dir().join(format!("vmacs_recent_test_{}", std::process::id()));
        let store = dir.join("recent");
        let _ = fs::remove_dir_all(&dir);

        record_in(&store, "/tmp/a.txt");
        record_in(&store, "/tmp/b.txt");
        record_in(&store, "/tmp/a.txt");
        assert_eq!(read_list(&store), vec!["/tmp/a.txt", "/tmp/b.txt"]);

        remove_in(&store, "/tmp/a.txt");
        assert_eq!(read_list(&store), vec!["/tmp/b.txt"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_and_load_place_roundtrip() {
        let dir = env::temp_dir().join(format!("vmacs_places_test_{}", std::process::id()));
        let store = dir.join("places");
        let _ = fs::remove_dir_all(&dir);

        save_place_in(&store, "/tmp/a.txt", 42);
        save_place_in(&store, "/tmp/b.txt", 128);
        save_place_in(&store, "/tmp/a.txt", 99);
        assert_eq!(load_place_in(&store, "/tmp/a.txt"), Some(99));
        assert_eq!(load_place_in(&store, "/tmp/b.txt"), Some(128));
        assert_eq!(load_place_in(&store, "/tmp/missing.txt"), None);

        let _ = fs::remove_dir_all(&dir);
    }
}
