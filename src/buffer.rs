use std::fs;
use std::io;

const UNDO_MAX_COALESCE: usize = 20;

enum UndoKind {
    Insert { len: usize, no_coalesce: bool },
    Delete { data: String },
    Replace { old_data: String, new_len: usize },
}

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
    undo_stack: Vec<UndoEntry>,
    redo_stack: Vec<UndoEntry>,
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
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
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
        let mut p = pt.min(self.text.len()) - 1;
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
        let bytes = fs::read(path)?;
        let content = String::from_utf8_lossy(&bytes).into_owned();
        let len = content.len();
        self.text = content;
        self.modified = false;
        self.undo_stack.clear();
        self.redo_stack.clear();
        Ok(len)
    }

    pub fn save_file(&mut self, path: &str) -> io::Result<usize> {
        fs::write(path, self.text.as_bytes())?;
        self.modified = false;
        for u in &mut self.undo_stack {
            u.was_modified = true;
        }
        for r in &mut self.redo_stack {
            r.was_modified = true;
        }
        Ok(self.text.len())
    }

    pub fn insert_char(&mut self, pt: usize, ch: char) -> (usize, isize) {
        let pt = self.clamp_boundary(pt);
        let new_len = ch.len_utf8();
        let coalesced = if ch != '\n' {
            if let Some(top) = self.undo_stack.last_mut() {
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
            self.undo_stack.push(UndoEntry {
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
        self.redo_stack.clear();
        (pt + new_len, new_len as isize)
    }

    pub fn insert_str(&mut self, pt: usize, s: &str, record_undo: bool) -> (usize, isize) {
        let pt = self.clamp_boundary(pt);
        if s.is_empty() {
            return (pt, 0);
        }
        if record_undo {
            self.undo_stack.push(UndoEntry {
                point: pt,
                cursor: pt,
                was_modified: self.modified,
                kind: UndoKind::Insert {
                    len: s.len(),
                    no_coalesce: true,
                },
            });
            self.modified = true;
            self.redo_stack.clear();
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
        self.undo_stack.push(UndoEntry {
            point: start,
            cursor,
            was_modified: self.modified,
            kind: UndoKind::Delete {
                data: removed.clone(),
            },
        });
        self.text.drain(start..end);
        self.modified = true;
        self.redo_stack.clear();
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
        self.undo_stack.push(UndoEntry {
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
        self.redo_stack.clear();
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

    pub fn undo(&mut self, current_cursor: usize) -> Option<(usize, usize, isize)> {
        let entry = self.undo_stack.pop()?;
        let (rev, new_cursor, pt, delta) = self.apply_history(entry, current_cursor);
        self.redo_stack.push(rev);
        Some((new_cursor, pt, delta))
    }

    pub fn redo(&mut self, current_cursor: usize) -> Option<(usize, usize, isize)> {
        let entry = self.redo_stack.pop()?;
        let (rev, new_cursor, pt, delta) = self.apply_history(entry, current_cursor);
        self.undo_stack.push(rev);
        Some((new_cursor, pt, delta))
    }

    pub fn search_forward(&self, start: usize, needle: &str) -> Option<usize> {
        if needle.is_empty() {
            return Some(start);
        }
        let start = self.clamp_boundary(start);
        self.text[start..].find(needle).map(|i| start + i + needle.len())
    }

    pub fn search_backward(&self, start: usize, needle: &str) -> Option<usize> {
        if needle.is_empty() {
            return Some(start);
        }
        let end = self.clamp_boundary(start);
        self.text[..end].rfind(needle)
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
