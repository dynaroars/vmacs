use crate::display::{Overlay, OverlayRow, lnstart};
use crate::key::{Key, read_key};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoItem {
    pub line_num: usize,
    pub line_start: usize,
    pub done: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnterAction {
    Insert(String),
    ClearLine(usize),
}

fn parse_checkbox(line: &str) -> Option<(usize, char, bool, usize)> {
    let bytes = line.as_bytes();
    let indent = bytes
        .iter()
        .take_while(|&&b| b == b' ' || b == b'\t')
        .count();
    let rest = &bytes[indent..];
    if rest.len() < 5 {
        return None;
    }
    let bullet = rest[0];
    if !matches!(bullet, b'-' | b'*' | b'+')
        || rest[1] != b' '
        || rest[2] != b'['
        || rest[4] != b']'
    {
        return None;
    }
    let done = match rest[3] {
        b' ' => false,
        b'x' | b'X' => true,
        _ => return None,
    };
    if rest.len() > 5 && rest[5] != b' ' && rest[5] != b'\t' {
        return None;
    }
    let after_box = indent + if rest.len() > 5 { 6 } else { 5 };
    Some((indent, bullet as char, done, after_box))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeadingState {
    Todo,
    Done,
    Drop,
}

fn parse_heading_todo(line: &str) -> Option<(usize, usize, Option<HeadingState>)> {
    let bytes = line.as_bytes();
    let indent = bytes
        .iter()
        .take_while(|&&b| b == b' ' || b == b'\t')
        .count();
    let rest = &line[indent..];
    let hashes = rest.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let after_hashes = &rest[hashes..];
    if !after_hashes.is_empty() && !after_hashes.starts_with(' ') {
        return None;
    }
    let body = after_hashes.strip_prefix(' ').unwrap_or("");
    let state = if body == "TODO" || body.starts_with("TODO ") {
        Some(HeadingState::Todo)
    } else if body == "DONE" || body.starts_with("DONE ") {
        Some(HeadingState::Done)
    } else if body == "DROP" || body.starts_with("DROP ") {
        Some(HeadingState::Drop)
    } else {
        None
    };
    Some((indent, hashes, state))
}

pub(crate) fn today_date() -> String {
    let mut t: libc::time_t = 0;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::time(&mut t);
        libc::localtime_r(&t, &mut tm);
    }
    format!(
        "{:04}-{:02}-{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    )
}

fn strip_done_date(s: &str) -> &str {
    let b = s.as_bytes();
    if b.len() >= 13
        && &b[b.len() - 13..b.len() - 11] == b" ["
        && b[b.len() - 1] == b']'
        && b[b.len() - 7] == b'-'
        && b[b.len() - 4] == b'-'
        && b[b.len() - 11..b.len() - 7]
            .iter()
            .all(|c| c.is_ascii_digit())
        && b[b.len() - 6..b.len() - 4]
            .iter()
            .all(|c| c.is_ascii_digit())
        && b[b.len() - 3..b.len() - 1]
            .iter()
            .all(|c| c.is_ascii_digit())
    {
        &s[..b.len() - 13]
    } else {
        s
    }
}

/// Toggle/cycle TODO state on a single Markdown line (without trailing newline):
/// - Checkbox: `- [ ] foo` -> `- [x] foo [YYYY-MM-DD]` -> `- [ ] foo`
/// - Heading:  `## foo` -> `## TODO foo` -> `## DONE foo [YYYY-MM-DD]` -> `## foo`
/// - Bullet:   `- foo` -> `- [ ] foo`
/// - Plain:    `foo` -> `- [ ] foo`
pub fn toggle_line(line: &str) -> String {
    toggle_line_with_date(line, &today_date())
}

fn toggle_line_with_date(line: &str, date: &str) -> String {
    if let Some((indent, bullet, done, _)) = parse_checkbox(line) {
        let rest = &line[indent + 5..];
        let mut out = String::with_capacity(line.len() + 14);
        out.push_str(&line[..indent]);
        out.push(bullet);
        if done {
            out.push_str(" [ ]");
            out.push_str(strip_done_date(rest));
        } else {
            out.push_str(" [x]");
            let cleaned = strip_done_date(rest).trim_end();
            out.push_str(cleaned);
            out.push_str(" [");
            out.push_str(date);
            out.push(']');
        }
        return out;
    }

    if let Some((indent, hashes, state)) = parse_heading_todo(line) {
        let prefix = &line[..indent + hashes];
        let body = line[indent + hashes..].strip_prefix(' ').unwrap_or("");
        return match state {
            None => {
                if body.is_empty() {
                    format!("{} TODO ", prefix)
                } else {
                    format!("{} TODO {}", prefix, body)
                }
            }
            Some(HeadingState::Todo) => {
                let rest = strip_done_date(body.strip_prefix("TODO").unwrap_or(body)).trim_end();
                format!("{} DONE{} [{}]", prefix, rest, date)
            }
            Some(HeadingState::Done) => {
                let rest = strip_done_date(body.strip_prefix("DONE").unwrap_or(body)).trim_end();
                format!("{} DROP{} [{}]", prefix, rest, date)
            }
            Some(HeadingState::Drop) => {
                let rest = strip_done_date(
                    body.strip_prefix("DROP ")
                        .or_else(|| body.strip_prefix("DROP"))
                        .unwrap_or(body),
                );
                if rest.is_empty() {
                    format!("{} ", prefix)
                } else {
                    format!("{} {}", prefix, rest)
                }
            }
        };
    }

    let indent = line
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    let rest = &line[indent..];
    if rest.starts_with("- ") || rest.starts_with("* ") || rest.starts_with("+ ") {
        return format!("{}{} [ ] {}", &line[..indent], &rest[..1], &rest[2..]);
    }
    if rest.is_empty() {
        format!("{}- [ ] ", &line[..indent])
    } else {
        format!("{}- [ ] {}", &line[..indent], rest)
    }
}

/// Smart Enter continuation for Markdown checkbox lines.
pub fn smart_enter(before_cursor: &str, full_line: &str) -> Option<EnterAction> {
    let (indent, bullet, _done, after_box) = parse_checkbox(full_line)?;
    if before_cursor.len() < indent + 5 {
        return None;
    }
    if full_line[after_box..].trim().is_empty() {
        Some(EnterAction::ClearLine(full_line.len()))
    } else {
        Some(EnterAction::Insert(format!(
            "\n{}{} [ ] ",
            &full_line[..indent],
            bullet
        )))
    }
}

/// Scan a Markdown buffer for all checkbox and heading TODO/DONE items, skipping fenced code blocks.
pub fn scan_todos(text: &str) -> Vec<TodoItem> {
    let mut items = Vec::new();
    let mut in_fence = false;
    let mut offset = 0;

    for (idx, raw_line) in text.split('\n').enumerate() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        } else if !in_fence {
            if let Some((_, _, done, _)) = parse_checkbox(line) {
                items.push(TodoItem {
                    line_num: idx + 1,
                    line_start: offset,
                    done,
                    text: trimmed.to_string(),
                });
            } else if let Some((_, _, Some(state))) = parse_heading_todo(line) {
                items.push(TodoItem {
                    line_num: idx + 1,
                    line_start: offset,
                    done: !matches!(state, HeadingState::Todo),
                    text: trimmed.to_string(),
                });
            }
        }
        offset += raw_line.len() + 1;
    }
    items
}

impl crate::editor::Editor {
    pub(crate) fn toggle_todo(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let ls = lnstart(self.buf(id), pt);
        self.toggle_todo_at_line(id, ls);
    }

    fn toggle_todo_at_line(&mut self, id: usize, line_start: usize) {
        let cur_pt = self.windows[self.cur_win].point;
        let (line_end, new_line) = {
            let b = self.buf(id);
            let line_end = match b.text[line_start..].find('\n') {
                Some(rel) => line_start + rel,
                None => b.len(),
            };
            let old_line = &b.text[line_start..line_end];
            (line_end, toggle_line(old_line))
        };
        if new_line == self.buf(id).text[line_start..line_end] {
            return;
        }
        let delta = self
            .buf_mut(id)
            .replace_range(line_start, line_end, &new_line, cur_pt);
        let new_end = line_start + new_line.len();
        if self.windows[self.cur_win].buf_id == id {
            let pt = self.windows[self.cur_win].point;
            if pt >= line_start && pt <= line_end {
                let shifted = if delta >= 0 {
                    pt.saturating_add(delta as usize)
                } else {
                    pt.saturating_sub((-delta) as usize)
                };
                let b = self.buf(id);
                self.windows[self.cur_win].point =
                    b.clamp_boundary(shifted.clamp(line_start, new_end));
            } else if pt > line_end {
                let shifted = if delta >= 0 {
                    pt.saturating_add(delta as usize)
                } else {
                    pt.saturating_sub((-delta) as usize)
                };
                let b = self.buf(id);
                self.windows[self.cur_win].point = b.clamp_boundary(shifted);
            }
        }
        self.adjust_other_windows(id, line_start, delta);
    }

    pub(crate) fn list_todos(&mut self) {
        let id = self.cur_buf_id();
        let cur_pt = self.windows[self.cur_win].point;
        let mut items = scan_todos(&self.buf(id).text);
        if items.is_empty() {
            self.set_msg("No TODO items in buffer");
            return;
        }
        let mut selected = items
            .iter()
            .rposition(|it| it.line_start <= cur_pt)
            .unwrap_or(0);
        let mut pending_key: Option<Key> = None;

        loop {
            if items.is_empty() {
                break;
            }
            selected = selected.min(items.len() - 1);
            let open = items.iter().filter(|it| !it.done).count();
            let rows = items
                .iter()
                .map(|it| OverlayRow {
                    left: format!(" L{:<4} {}", it.line_num, it.text),
                    right: String::new(),
                    dim: it.done,
                })
                .collect();
            self.overlay = Some(Overlay {
                header: format!(
                    " *TODOs* ({} open / {}) — RET: jump  t/SPC: toggle  q: quit ",
                    open,
                    items.len()
                ),
                rows,
                selected,
            });
            let prompt = "TODO list: C-n/C-p move, C-s/C-r search, RET jump, t/SPC toggle, q quit";
            self.render(Some((prompt, prompt.len())));

            let Some(k) = pending_key.take().or_else(|| read_key(&self.term)) else {
                break;
            };
            match k {
                Key::Ctrl(b'n') | Key::Down => {
                    if selected + 1 < items.len() {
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
                    let target = items[selected].line_start;
                    self.overlay = None;
                    let w = &mut self.windows[self.cur_win];
                    w.point = target;
                    w.mark = None;
                    w.reframe = true;
                    return;
                }
                Key::Char('t' | 'T' | ' ') => {
                    let target = items[selected].line_start;
                    self.toggle_todo_at_line(id, target);
                    items = scan_todos(&self.buf(id).text);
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
    fn toggle_checkboxes_bullets_and_plain() {
        let d = "2026-12-06";
        assert_eq!(
            toggle_line_with_date("  - [ ] buy milk", d),
            "  - [x] buy milk [2026-12-06]"
        );
        assert_eq!(
            toggle_line_with_date("  - [x] buy milk [2026-12-06]", d),
            "  - [ ] buy milk"
        );
        assert_eq!(toggle_line_with_date("* [X] done", d), "* [ ] done");
        assert_eq!(
            toggle_line_with_date("- plain bullet", d),
            "- [ ] plain bullet"
        );
        assert_eq!(
            toggle_line_with_date("  plain line", d),
            "  - [ ] plain line"
        );
        assert_eq!(toggle_line_with_date("  ", d), "  - [ ] ");
    }

    #[test]
    fn toggle_heading_cycles_todo_done_none() {
        let d = "2026-12-06";
        assert_eq!(
            toggle_line_with_date("## Write draft", d),
            "## TODO Write draft"
        );
        assert_eq!(
            toggle_line_with_date("## TODO Write draft", d),
            "## DONE Write draft [2026-12-06]"
        );
        assert_eq!(
            toggle_line_with_date("## DONE Write draft [2026-12-06]", d),
            "## DROP Write draft [2026-12-06]"
        );
        assert_eq!(
            toggle_line_with_date("## DROP Write draft [2026-12-06]", d),
            "## Write draft"
        );
    }

    #[test]
    fn smart_enter_continues_or_clears_checkbox() {
        assert_eq!(
            smart_enter("  - [ ] task", "  - [ ] task"),
            Some(EnterAction::Insert("\n  - [ ] ".to_string()))
        );
        assert_eq!(
            smart_enter("  - [x] done", "  - [x] done"),
            Some(EnterAction::Insert("\n  - [ ] ".to_string()))
        );
        assert_eq!(
            smart_enter("  - [ ] ", "  - [ ] "),
            Some(EnterAction::ClearLine(8))
        );
        assert_eq!(smart_enter("plain", "plain"), None);
    }

    #[test]
    fn scan_todos_finds_items_and_skips_code_fences() {
        let doc = "# Notes\n- [ ] first\n```\n- [ ] inside fence\n## TODO also fence\n```\n## TODO second\n## DONE third\n  * [x] fourth\n";
        let items = scan_todos(doc);
        assert_eq!(items.len(), 4);
        assert_eq!((items[0].line_num, items[0].done), (2, false));
        assert_eq!((items[1].line_num, items[1].done), (7, false));
        assert_eq!((items[2].line_num, items[2].done), (8, true));
        assert_eq!((items[3].line_num, items[3].done), (9, true));
    }
}
