use std::fs;
use std::io;
use std::time::SystemTime;

const UNDO_MAX_COALESCE: usize = 20;

#[derive(Clone)]
enum UndoKind {
    Insert { len: usize, no_coalesce: bool },
    Delete { data: String },
    Replace { old_data: String, new_len: usize },
}

#[derive(Clone)]
struct UndoEntry {
    point: usize,
    cursor: usize,
    was_modified: bool,
    kind: UndoKind,
}

pub struct Buffer {
    pub id: usize,
    pub name: String,
    pub fname: Option<String>,
    pub text: String,
    pub modified: bool,
    pub saved_point: usize,
    pub saved_page: usize,
    pub saved_mark: Option<usize>,
    pub disk_mtime: Option<SystemTime>,
    undo_ring: Vec<UndoEntry>,
    undo_cursor: Option<usize>,
}

impl Buffer {
    pub fn new(id: usize, name: String, fname: Option<String>) -> Self {
        Self {
            id,
            name,
            fname,
            text: String::new(),
            modified: false,
            saved_point: 0,
            saved_page: 0,
            saved_mark: None,
            disk_mtime: None,
            undo_ring: Vec::new(),
            undo_cursor: None,
        }
    }

    pub fn display_name(&self) -> &str {
        self.fname.as_deref().unwrap_or(&self.name)
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn char_at(&self, pt: usize) -> Option<char> {
        self.text.get(pt..)?.chars().next()
    }

    pub fn prev_char_boundary(&self, pt: usize) -> usize {
        if pt == 0 {
            return 0;
        }
        let mut p = pt.min(self.text.len()).saturating_sub(1);
        while p > 0 && !self.text.is_char_boundary(p) {
            p -= 1;
        }
        p
    }

    pub fn next_char_boundary(&self, pt: usize) -> usize {
        if pt >= self.text.len() {
            return self.text.len();
        }
        let ch = self.char_at(pt).unwrap();
        pt + ch.len_utf8()
    }

    pub fn clamp_boundary(&self, pt: usize) -> usize {
        let mut p = pt.min(self.text.len());
        while p > 0 && !self.text.is_char_boundary(p) {
            p -= 1;
        }
        p
    }

    pub fn load_file(&mut self, path: &str) -> io::Result<usize> {
        let content = fs::read_to_string(path)?;
        let len = content.len();
        self.text = content;
        self.modified = false;
        self.disk_mtime = file_mtime(path);
        self.undo_ring.clear();
        self.undo_cursor = None;
        Ok(len)
    }

    pub fn save_file(&mut self, path: &str) -> io::Result<usize> {
        let add_newline = !self.text.is_empty() && !self.text.ends_with('\n');
        if add_newline {
            self.text.push('\n');
        }
        if let Err(err) = fs::write(path, self.text.as_bytes()) {
            if add_newline {
                self.text.pop();
            }
            return Err(err);
        }
        self.modified = false;
        self.disk_mtime = file_mtime(path);
        for u in &mut self.undo_ring {
            u.was_modified = true;
        }
        Ok(self.text.len())
    }

    pub fn changed_on_disk(&self) -> bool {
        let Some(path) = self.fname.as_deref() else {
            return false;
        };
        file_mtime(path) != self.disk_mtime
    }

    pub fn insert_char(&mut self, pt: usize, ch: char) -> (usize, isize) {
        let pt = self.clamp_boundary(pt);
        let new_len = ch.len_utf8();
        let coalesced = if self.modified && ch != '\n' && self.undo_cursor.is_none() {
            if let Some(top) = self.undo_ring.last_mut() {
                if let UndoKind::Insert {
                    ref mut len,
                    no_coalesce: false,
                } = top.kind
                {
                    if top.point + *len == pt && *len < UNDO_MAX_COALESCE {
                        *len += new_len;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        };

        if !coalesced {
            self.undo_ring.push(UndoEntry {
                point: pt,
                cursor: pt,
                was_modified: self.modified,
                kind: UndoKind::Insert {
                    len: new_len,
                    no_coalesce: ch == '\n',
                },
            });
        }

        self.text.insert(pt, ch);
        self.modified = true;
        self.undo_cursor = None;
        (pt + new_len, new_len as isize)
    }

    pub fn insert_str(&mut self, pt: usize, s: &str, record_undo: bool) -> (usize, isize) {
        let pt = self.clamp_boundary(pt);
        if s.is_empty() {
            return (pt, 0);
        }
        if record_undo {
            self.undo_ring.push(UndoEntry {
                point: pt,
                cursor: pt,
                was_modified: self.modified,
                kind: UndoKind::Insert {
                    len: s.len(),
                    no_coalesce: true,
                },
            });
            self.modified = true;
            self.undo_cursor = None;
        }
        self.text.insert_str(pt, s);
        (pt + s.len(), s.len() as isize)
    }

    pub fn delete_range(&mut self, start: usize, end: usize, cursor: usize) -> (String, isize) {
        let start = self.clamp_boundary(start);
        let end = self.clamp_boundary(end);
        if start >= end {
            return (String::new(), 0);
        }
        let removed = self.text[start..end].to_string();
        self.undo_ring.push(UndoEntry {
            point: start,
            cursor,
            was_modified: self.modified,
            kind: UndoKind::Delete {
                data: removed.clone(),
            },
        });
        self.text.drain(start..end);
        self.modified = true;
        self.undo_cursor = None;
        let delta = -(removed.len() as isize);
        (removed, delta)
    }

    pub fn replace_range(
        &mut self,
        start: usize,
        end: usize,
        replacement: &str,
        cursor: usize,
    ) -> isize {
        let start = self.clamp_boundary(start);
        let end = self.clamp_boundary(end);
        let old_data = self.text[start..end].to_string();
        let old_len = old_data.len();
        self.undo_ring.push(UndoEntry {
            point: start,
            cursor,
            was_modified: self.modified,
            kind: UndoKind::Replace {
                old_data,
                new_len: replacement.len(),
            },
        });
        self.text.replace_range(start..end, replacement);
        self.modified = true;
        self.undo_cursor = None;
        replacement.len() as isize - old_len as isize
    }

    fn apply_history(
        &mut self,
        entry: UndoEntry,
        current_cursor: usize,
    ) -> (UndoEntry, usize, usize, isize) {
        let pt = self.clamp_boundary(entry.point);
        let prev_modified = self.modified;
        let (reverse_kind, delta) = match entry.kind {
            UndoKind::Insert { len, .. } => {
                let end = self.clamp_boundary(pt.saturating_add(len));
                let removed = self.text[pt..end].to_string();
                let removed_len = removed.len();
                self.text.drain(pt..end);
                (UndoKind::Delete { data: removed }, -(removed_len as isize))
            }
            UndoKind::Delete { data } => {
                let added = data.len();
                self.text.insert_str(pt, &data);
                (
                    UndoKind::Insert {
                        len: added,
                        no_coalesce: true,
                    },
                    added as isize,
                )
            }
            UndoKind::Replace { old_data, new_len } => {
                let end = self.clamp_boundary(pt.saturating_add(new_len));
                let current_slice = self.text[pt..end].to_string();
                let removed = current_slice.len();
                let added = old_data.len();
                self.text.replace_range(pt..end, &old_data);
                (
                    UndoKind::Replace {
                        old_data: current_slice,
                        new_len: added,
                    },
                    added as isize - removed as isize,
                )
            }
        };

        self.modified = entry.was_modified;
        let new_cursor = self.clamp_boundary(entry.cursor);
        let reverse_entry = UndoEntry {
            point: pt,
            cursor: current_cursor,
            was_modified: prev_modified,
            kind: reverse_kind,
        };
        (reverse_entry, new_cursor, pt, delta)
    }

    pub fn break_undo_chain(&mut self) {
        self.undo_cursor = None;
    }

    pub fn undo(&mut self, current_cursor: usize) -> Option<(usize, usize, isize)> {
        let idx = match self.undo_cursor {
            Some(0) => return None,
            Some(i) => i - 1,
            None => self.undo_ring.len().checked_sub(1)?,
        };
        let entry = self.undo_ring[idx].clone();
        let (rev, new_cursor, pt, delta) = self.apply_history(entry, current_cursor);
        self.undo_ring.push(rev);
        self.undo_cursor = Some(idx);
        Some((new_cursor, pt, delta))
    }

    pub fn search_forward(&self, start: usize, needle: &str) -> Option<(usize, usize)> {
        let start = self.clamp_boundary(start);
        if needle.is_empty() {
            return Some((start, start));
        }
        let case_sensitive = needle.chars().any(|c| c.is_uppercase());
        if case_sensitive {
            return self.text[start..]
                .find(needle)
                .map(|i| (start + i, start + i + needle.len()));
        }
        if needle.is_ascii() {
            let hay = &self.text.as_bytes()[start..];
            let nb = needle.as_bytes();
            return hay
                .windows(nb.len())
                .position(|w| w.eq_ignore_ascii_case(nb))
                .map(|i| (start + i, start + i + nb.len()));
        }
        let hay = &self.text[start..];
        for (i, _) in hay.char_indices() {
            if let Some(len) = match_case_insensitive_prefix(&hay[i..], needle) {
                return Some((start + i, start + i + len));
            }
        }
        None
    }

    pub fn search_backward(&self, start: usize, needle: &str) -> Option<(usize, usize)> {
        let end = self.clamp_boundary(start);
        if needle.is_empty() {
            return Some((end, end));
        }
        let case_sensitive = needle.chars().any(|c| c.is_uppercase());
        if case_sensitive {
            return self.text[..end]
                .rfind(needle)
                .map(|i| (i, i + needle.len()));
        }
        if needle.is_ascii() {
            let hay = &self.text.as_bytes()[..end];
            let nb = needle.as_bytes();
            return hay
                .windows(nb.len())
                .rposition(|w| w.eq_ignore_ascii_case(nb))
                .map(|i| (i, i + nb.len()));
        }
        let hay = &self.text[..end];
        let mut last = None;
        for (i, _) in hay.char_indices() {
            if let Some(len) = match_case_insensitive_prefix(&hay[i..], needle)
                && i + len <= end
            {
                last = Some((i, i + len));
            }
        }
        last
    }

    pub fn line_to_point(&self, target_line: usize) -> Option<usize> {
        if target_line == 0 {
            return None;
        }
        if target_line == 1 {
            return Some(0);
        }
        let mut line = 1;
        for (idx, b) in self.text.bytes().enumerate() {
            if b == b'\n' {
                line += 1;
                if line == target_line {
                    return Some(idx + 1);
                }
            }
        }
        None
    }
}

fn match_case_insensitive_prefix(hay: &str, needle: &str) -> Option<usize> {
    let mut hay_chars = hay.chars();
    let mut matched_bytes = 0;
    for nc in needle.chars() {
        let hc = hay_chars.next()?;
        if !hc.to_lowercase().eq(nc.to_lowercase()) {
            return None;
        }
        matched_bytes += hc.len_utf8();
    }
    Some(matched_bytes)
}

fn file_mtime(path: &str) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn detects_external_change_on_disk() {
        let path = std::env::temp_dir().join(format!("vmacs_mtime_test_{}", std::process::id()));
        let path_str = path.to_str().unwrap();
        fs::write(&path, "v1").unwrap();

        let mut buf = Buffer::new(1, path_str.to_string(), Some(path_str.to_string()));
        buf.load_file(path_str).unwrap();
        assert!(!buf.changed_on_disk());

        // Simulate an external change by shifting stored mtime backwards
        buf.disk_mtime = buf.disk_mtime.map(|t| t - Duration::from_secs(2));
        assert!(buf.changed_on_disk());

        buf.save_file(path_str).unwrap();
        assert!(!buf.changed_on_disk());

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn smart_case_search_forward_and_backward() {
        let mut buf = Buffer::new(1, "t".into(), None);
        buf.text = "Hello world HELLO café CAFÉ".to_string();

        // Lowercase needle -> case-insensitive
        assert_eq!(buf.search_forward(0, "hello"), Some((0, 5)));
        assert_eq!(buf.search_forward(1, "hello"), Some((12, 17)));
        assert_eq!(buf.search_backward(buf.len(), "hello"), Some((12, 17)));

        // Uppercase in needle -> case-sensitive
        assert_eq!(buf.search_forward(0, "HELLO"), Some((12, 17)));
        assert_eq!(buf.search_backward(buf.len(), "Hello"), Some((0, 5)));

        // Non-ASCII lowercase needle -> case-insensitive
        assert_eq!(buf.search_forward(0, "café"), Some((18, 23)));
        assert_eq!(buf.search_forward(19, "café"), Some((24, 29)));
        assert_eq!(buf.search_backward(buf.len(), "café"), Some((24, 29)));
        assert_eq!(buf.search_forward(0, "CAFÉ"), Some((24, 29)));
    }

    #[test]
    fn emacs_undo_ring_reverses_and_preserves_branches() {
        let mut buf = Buffer::new(1, "t".into(), None);
        buf.insert_str(0, "a", true);
        buf.insert_str(1, "b", true);
        buf.insert_str(2, "c", true);
        assert_eq!(buf.text, "abc");

        // Undo twice: "abc" -> "ab" -> "a"
        buf.undo(3).unwrap();
        assert_eq!(buf.text, "ab");
        buf.undo(2).unwrap();
        assert_eq!(buf.text, "a");

        // Break undo chain (e.g. C-g or cursor move): next C-_ redoes!
        buf.break_undo_chain();
        buf.undo(1).unwrap();
        assert_eq!(buf.text, "ab");
        buf.undo(2).unwrap();
        assert_eq!(buf.text, "abc");

        // Undo once ("ab"), then make a new edit ("abx") — old "c" is still recoverable!
        buf.break_undo_chain();
        buf.undo(3).unwrap();
        assert_eq!(buf.text, "ab");
        buf.insert_str(2, "x", true);
        assert_eq!(buf.text, "abx");

        buf.undo(3).unwrap();
        assert_eq!(buf.text, "ab");
        buf.undo(2).unwrap();
        assert_eq!(buf.text, "abc");
    }

    #[test]
    fn save_file_ensures_final_newline() {
        let dir = std::env::temp_dir().join(format!("vmacs_nl_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("sample.txt");
        let path_str = path.to_string_lossy().into_owned();

        let mut buf = Buffer::new(1, path_str.clone(), Some(path_str.clone()));
        buf.text = "hello".to_string();
        buf.save_file(&path_str).unwrap();
        assert_eq!(buf.text, "hello\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), "hello\n");

        // Empty buffer remains empty
        buf.text.clear();
        buf.save_file(&path_str).unwrap();
        assert_eq!(buf.text, "");
        assert_eq!(fs::read_to_string(&path).unwrap(), "");

        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn failed_io_preserves_buffer_and_detects_external_creation() {
        let path = std::env::temp_dir().join(format!("vmacs_io_{}", std::process::id()));
        let name = path.to_str().unwrap();
        let mut buf = Buffer::new(1, name.into(), Some(name.into()));
        buf.insert_char(0, 'é');
        fs::write(&path, [0xff]).unwrap();
        assert!(buf.changed_on_disk());
        assert_eq!(
            buf.load_file(name).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(
            buf.save_file(path.parent().unwrap().to_str().unwrap())
                .is_err()
        );
        assert_eq!(buf.text, "é");
        assert!(buf.modified);
        assert_eq!(fs::read(&path).unwrap(), [0xff]);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn undo_stops_at_save_boundary() {
        let path = std::env::temp_dir().join(format!("vmacs_save_{}", std::process::id()));
        let name = path.to_str().unwrap();
        let mut buf = Buffer::new(1, name.into(), Some(name.into()));
        buf.insert_char(0, 'a');
        buf.save_file(name).unwrap();
        buf.insert_char(1, 'b');
        buf.undo(2).unwrap();
        assert_eq!(buf.text, "a\n");
        assert!(!buf.modified);
        fs::remove_file(path).unwrap();
        assert!(buf.changed_on_disk());
    }
}
