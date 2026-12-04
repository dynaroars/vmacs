use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::buffer::Buffer;
use crate::display::{
    Window, char_width, dndn, lncolumn, lnstart, render_buffer_list, render_completions,
    render_msgline, render_window, segstart, upup,
};
use crate::extensions::doc::{DocKind, DocRunner, clean_latex_aux, open_pdf, resolve_root};
use crate::extensions::hilite::{Lang, TabConfig};
use crate::extensions::suggest::Suggester;
use crate::extensions::update::Updater;
use crate::key::{Key, read_key, read_key_timeout};
use crate::term::Terminal;

pub struct Editor {
    term: Terminal,
    rows: usize,
    cols: usize,
    buffers: Vec<Buffer>,
    next_buf_id: usize,
    windows: Vec<Window>,
    cur_win: usize,
    last_buf_id: Option<usize>,
    scrap: String,
    last_was_kill: bool,
    goal_col: Option<usize>,
    recenter_state: u8,
    completions: Vec<String>,
    buffer_list_sel: Option<usize>,
    msg: Option<String>,
    search_text: String,
    suggester: Suggester,
    updater: Updater,
    doc: DocRunner,
    last_mtime_check: Instant,
    done: bool,
}

impl Editor {
    pub fn new(initial_file: Option<&str>) -> std::io::Result<Self> {
        let term = Terminal::new()?;
        let (rows, cols) = term.size();

        let mut ed = Self {
            term,
            rows,
            cols,
            buffers: Vec::new(),
            next_buf_id: 1,
            windows: Vec::new(),
            cur_win: 0,
            last_buf_id: None,
            scrap: String::new(),
            last_was_kill: false,
            goal_col: None,
            recenter_state: 0,
            completions: Vec::new(),
            buffer_list_sel: None,
            msg: None,
            search_text: String::new(),
            suggester: Suggester::new(),
            updater: Updater::spawn(),
            doc: DocRunner::new(),
            last_mtime_check: Instant::now(),
            done: false,
        };

        let buf_id = if let Some(path) = initial_file {
            let id = ed.create_buffer(path.to_string(), Some(path.to_string()));
            match ed.buf_mut(id).load_file(path) {
                Ok(n) => ed.set_msg(format!("File \"{}\" {} bytes read.", path, n)),
                Err(_) => ed.set_msg(format!("New file {}", path)),
            }
            id
        } else {
            ed.create_buffer("*scratch*".to_string(), None)
        };

        ed.windows
            .push(Window::new(buf_id, 0, 0, rows.saturating_sub(2), cols));
        Ok(ed)
    }

    pub fn run(&mut self) {
        let mut need_render = true;
        while !self.done {
            if need_render {
                self.render(None);
                need_render = false;
            }
            let timeout =
                if self.suggester.is_active() || self.updater.is_active() || self.doc.is_active() {
                    50
                } else if self.buffers.iter().any(|b| b.fname.is_some()) {
                    500
                } else {
                    -1
                };
            let Some(key) = read_key_timeout(&self.term, timeout) else {
                break;
            };
            if key == Key::Timeout {
                if self.suggester.poll() {
                    need_render = true;
                }
                if let Some(umsg) = self.updater.poll() {
                    self.set_msg(umsg);
                    need_render = true;
                }
                if self.poll_doc() {
                    need_render = true;
                }
                if self.check_external_changes() {
                    need_render = true;
                }
                continue;
            }
            if let Some(umsg) = self.updater.poll() {
                self.set_msg(umsg);
            }
            self.poll_doc();
            self.check_external_changes();
            self.handle_key(key);
            need_render = true;
        }
    }

    fn create_buffer(&mut self, name: String, fname: Option<String>) -> usize {
        let id = self.next_buf_id;
        self.next_buf_id += 1;
        let buf = Buffer::new(id, name, fname);
        let pos = self
            .buffers
            .iter()
            .position(|b| b.display_name() > buf.display_name())
            .unwrap_or(self.buffers.len());
        self.buffers.insert(pos, buf);
        id
    }

    fn find_buffer_id(&self, name: &str) -> Option<usize> {
        self.buffers
            .iter()
            .find(|b| b.fname.as_deref() == Some(name) || b.name == name)
            .map(|b| b.id)
    }

    fn buf(&self, id: usize) -> &Buffer {
        self.buffers.iter().find(|b| b.id == id).unwrap()
    }

    fn buf_mut(&mut self, id: usize) -> &mut Buffer {
        self.buffers.iter_mut().find(|b| b.id == id).unwrap()
    }

    fn cur_buf_id(&self) -> usize {
        self.windows[self.cur_win].buf_id
    }

    fn set_msg(&mut self, s: impl Into<String>) {
        self.msg = Some(s.into());
    }

    fn render(&mut self, prompt_cursor: Option<(&str, usize)>) {
        let (rows, cols) = self.term.size();
        self.rows = rows;
        self.cols = cols;

        let mut out = String::with_capacity(rows * cols + 256);
        out.push_str("\x1b[?25l");

        for idx in 0..self.windows.len() {
            let buf_id = self.windows[idx].buf_id;
            let buf_idx = self.buffers.iter().position(|b| b.id == buf_id).unwrap();
            let buf = &self.buffers[buf_idx];
            let is_cur = idx == self.cur_win;
            let ghost = if is_cur {
                self.suggester.ghost.as_deref()
            } else {
                None
            };
            render_window(&mut out, &mut self.windows[idx], buf, is_cur, cols, ghost);
        }

        if let Some(sel) = self.buffer_list_sel {
            let cur_id = self.cur_buf_id();
            let entries: Vec<(bool, bool, String, usize)> = self
                .buffers
                .iter()
                .map(|b| (b.id == cur_id, b.modified, b.display_name().to_string(), b.len()))
                .collect();
            render_buffer_list(&mut out, rows, cols, &entries, sel);
        }

        if let Some((prompt_line, cursor_col)) = prompt_cursor {
            if !self.completions.is_empty() {
                render_completions(&mut out, rows, cols, &self.completions);
            }
            render_msgline(&mut out, rows, cols, prompt_line);
            let col = cursor_col.min(cols.saturating_sub(1)) + 1;
            let _ = write!(out, "\x1b[{};{}H\x1b[?25h", rows, col);
        } else {
            let msg = self.msg.take().unwrap_or_default();
            render_msgline(&mut out, rows, cols, &msg);
            let w = &self.windows[self.cur_win];
            let _ = write!(out, "\x1b[{};{}H\x1b[?25h", w.row + 1, w.left + w.col + 1);
        }

        self.term.write_str(&out);
    }

    fn adjust_other_windows(&mut self, buf_id: usize, edit_pt: usize, delta: isize) {
        if delta == 0 {
            return;
        }
        let max_len = self.buf(buf_id).len();
        let shift = |p: usize| -> usize {
            if p > edit_pt {
                let np = (p as isize + delta).max(edit_pt as isize) as usize;
                np.min(max_len)
            } else {
                p.min(max_len)
            }
        };
        for (idx, w) in self.windows.iter_mut().enumerate() {
            if idx != self.cur_win && w.buf_id == buf_id {
                w.point = shift(w.point);
                w.page = shift(w.page);
                w.epage = shift(w.epage);
                if let Some(m) = w.mark {
                    w.mark = Some(shift(m));
                }
            }
        }
    }

    fn handle_key(&mut self, key: Key) {
        if !matches!(
            key,
            Key::Char(_) | Key::Tab | Key::Meta('n') | Key::Meta('p')
        ) {
            if key == Key::Esc && self.suggester.ghost.is_some() {
                self.suggester.clear();
                return;
            }
            self.suggester.clear();
        }
        if !matches!(key, Key::Ctrl(b'n' | b'p') | Key::Up | Key::Down) {
            self.goal_col = None;
        }
        if key != Key::Ctrl(b'l') {
            self.recenter_state = 0;
        }
        if !matches!(key, Key::Ctrl(b'k' | b'w')) {
            self.last_was_kill = false;
        }
        if key != Key::Ctrl(b'_') {
            let id = self.cur_buf_id();
            self.buf_mut(id).break_undo_chain();
        }
        match key {
            Key::Ctrl(b'a') | Key::Home => self.lnbegin(),
            Key::Ctrl(b'b') | Key::Left => self.left(),
            Key::Ctrl(b'c') => self.handle_ctrl_c(),
            Key::Ctrl(b'd') | Key::Delete => self.delete_char(),
            Key::Ctrl(b'e') | Key::End => self.lnend(),
            Key::Ctrl(b'f') | Key::Right => self.right(),
            Key::Ctrl(b'g') => {
                self.windows[self.cur_win].mark = None;
                self.set_msg("Quit");
            }
            Key::Backspace => self.backspace(),
            Key::Ctrl(b'k') => self.kill_to_eol(),
            Key::Ctrl(b'l') => self.recenter(),
            Key::Ctrl(b'n') | Key::Down => self.down(),
            Key::Ctrl(b'p') | Key::Up => self.up(),
            Key::Ctrl(b'r') => self.search(false),
            Key::Ctrl(b's') => self.search(true),
            Key::Ctrl(b'v') | Key::PageDown => self.page_down(),
            Key::Ctrl(b'w') => self.copy_cut(true),
            Key::Ctrl(b'y') => self.paste(),
            Key::Ctrl(b'_') => self.undo(),
            Key::Ctrl(b' ') => self.set_mark(),
            Key::Ctrl(b'x') => self.handle_ctrl_x(),
            Key::Meta('b') => self.word_left(),
            Key::Meta('f') => self.word_right(),
            Key::Meta('g') => self.goto_line(),
            Key::Meta('n') => {
                let id = self.cur_buf_id();
                let pt = self.windows[self.cur_win].point;
                if let Some(m) = self.suggester.next_alternative(&self.buffers, id, pt) {
                    self.set_msg(m);
                }
            }
            Key::Meta('p') => self.suggester.prev_alternative(),
            Key::Meta('v') | Key::PageUp => self.page_up(),
            Key::Meta('w') => self.copy_cut(false),
            Key::Meta(';') => self.toggle_comment(),
            Key::Meta('%') => self.query_replace(),
            Key::Meta('<') => self.top(),
            Key::Meta('>') => self.bottom(),
            Key::Enter => self.insert_newline(),
            Key::Tab => self.handle_tab(),
            Key::BackTab => self.handle_backtab(),
            Key::Char(ch) => self.insert_char(ch),
            Key::ScrollUp(row, col) => self.scroll_at(row, col, -3),
            Key::ScrollDown(row, col) => self.scroll_at(row, col, 3),
            Key::MouseClick(row, col) => self.click_at(row, col),
            Key::MouseIgnore => {}
            Key::Resize => self.resize(),
            _ => {
                self.term.flush_input();
                self.set_msg("Not bound");
            }
        }
    }

    fn handle_ctrl_c(&mut self) {
        let Some(k) = read_key(&self.term) else {
            return;
        };
        match k {
            Key::Char('g') => self.goto_line(),
            Key::Ctrl(b'c') | Key::Char('c') => self.doc_command(),
            Key::Ctrl(b'v') => self.doc_view(),
            Key::Ctrl(b'l') => self.doc_show_log(),
            Key::Ctrl(b'g') => self.set_msg("Quit"),
            _ => {
                self.term.flush_input();
                self.set_msg("Not bound");
            }
        }
    }

    fn handle_ctrl_x(&mut self) {
        let Some(k) = read_key(&self.term) else {
            return;
        };
        match k {
            Key::Char('0') => self.delete_window(),
            Key::Char('1') => self.delete_other_windows(),
            Key::Char('2') => self.split_window_below(),
            Key::Char('3') => self.split_window_right(),
            Key::Char('o') => self.next_window(),
            Key::Char('b') => self.switch_buffer_cmd(),
            Key::Ctrl(b'b') => self.list_buffers(),
            Key::Char('i') => self.insert_file_cmd(),
            Key::Char('k') => self.kill_buffer(),
            Key::Ctrl(b'f') => self.find_file(),
            Key::Ctrl(b'v') => self.find_alternate_file(),
            Key::Ctrl(b's') => self.save_buffer(),
            Key::Ctrl(b'w') => self.write_file(),
            Key::Ctrl(b'c') => self.quit_ask(),
            Key::Ctrl(b'g') => self.set_msg("Quit"),
            _ => {
                self.term.flush_input();
                self.set_msg("Not bound");
            }
        }
    }

    // --- Movement ---

    fn left(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let np = self.buf(id).prev_char_boundary(pt);
        self.windows[self.cur_win].point = np;
    }

    fn right(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let np = self.buf(id).next_char_boundary(pt);
        self.windows[self.cur_win].point = np;
    }

    fn up(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let col = *self.goal_col.get_or_insert(self.windows[self.cur_win].col);
        let cols = self.windows[self.cur_win].cols;
        let np = {
            let b = self.buf(id);
            lncolumn(b, upup(b, pt, cols), col)
        };
        self.windows[self.cur_win].point = np;
    }

    fn down(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let col = *self.goal_col.get_or_insert(self.windows[self.cur_win].col);
        let cols = self.windows[self.cur_win].cols;
        let np = {
            let b = self.buf(id);
            lncolumn(b, dndn(b, pt, cols), col)
        };
        self.windows[self.cur_win].point = np;
    }

    fn recenter(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let rows = self.windows[self.cur_win].rows;
        let cols = self.windows[self.cur_win].cols.max(1);
        let b = self.buf(id);
        let seg = segstart(b, lnstart(b, pt), pt, cols);
        let up_lines = match self.recenter_state {
            0 => rows / 2,
            1 => 0,
            _ => rows.saturating_sub(1),
        };
        let mut page = seg;
        for _ in 0..up_lines {
            let prev = upup(b, page, cols);
            if prev == page {
                break;
            }
            page = prev;
        }
        self.windows[self.cur_win].page = page;
        self.windows[self.cur_win].reframe = false;
        self.recenter_state = (self.recenter_state + 1) % 3;
    }

    fn lnbegin(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let np = lnstart(self.buf(id), pt);
        self.windows[self.cur_win].point = np;
    }

    fn lnend(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let np = {
            let b = self.buf(id);
            match b.text[pt..].find('\n') {
                Some(rel) => pt + rel,
                None => b.len(),
            }
        };
        self.windows[self.cur_win].point = np;
    }

    fn word_left(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let np = word_left_pos(self.buf(id), pt);
        self.windows[self.cur_win].point = np;
    }

    fn word_right(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let np = word_right_pos(self.buf(id), pt);
        self.windows[self.cur_win].point = np;
    }

    fn top(&mut self) {
        self.windows[self.cur_win].point = 0;
    }

    fn bottom(&mut self) {
        let id = self.cur_buf_id();
        let end = self.buf(id).len();
        let w = &mut self.windows[self.cur_win];
        w.point = end;
        if w.epage < end {
            w.reframe = true;
        }
    }

    fn page_down(&mut self) {
        let id = self.cur_buf_id();
        let epage = self.windows[self.cur_win].epage;
        let row_offset = self.windows[self.cur_win].row - self.windows[self.cur_win].top;
        let cols = self.windows[self.cur_win].cols;
        let (new_page, end) = {
            let b = self.buf(id);
            (upup(b, epage, cols), b.len())
        };
        let w = &mut self.windows[self.cur_win];
        w.page = new_page;
        w.point = new_page;
        w.epage = end;
        for _ in 0..row_offset {
            self.down();
        }
    }

    fn page_up(&mut self) {
        let id = self.cur_buf_id();
        let rows = self.windows[self.cur_win].rows;
        let cols = self.windows[self.cur_win].cols;
        for _ in 0..rows.saturating_sub(1) {
            let page = self.windows[self.cur_win].page;
            let new_page = upup(self.buf(id), page, cols);
            self.windows[self.cur_win].page = new_page;
            self.up();
        }
    }

    fn scroll_at(&mut self, row: usize, col: usize, delta: isize) {
        let win_idx = self
            .windows
            .iter()
            .position(|w| {
                row >= w.top && row < w.top + w.rows && col >= w.left && col < w.left + w.cols
            })
            .unwrap_or(self.cur_win);
        let id = self.windows[win_idx].buf_id;
        let cols = self.windows[win_idx].cols.max(1);
        let steps = delta.unsigned_abs();
        let (mut page, mut pt) = (self.windows[win_idx].page, self.windows[win_idx].point);
        let b = self.buf(id);
        if delta < 0 {
            for _ in 0..steps {
                page = upup(b, page, cols);
                pt = upup(b, pt, cols);
            }
        } else {
            for _ in 0..steps {
                let next_page = dndn(b, page, cols);
                if next_page < b.len() {
                    page = next_page;
                }
                let next_pt = dndn(b, pt, cols);
                if next_pt < b.len() {
                    pt = next_pt;
                }
            }
            if pt < page {
                pt = page;
            }
        }
        self.windows[win_idx].page = page;
        self.windows[win_idx].point = pt;
        self.windows[win_idx].reframe = false;
    }

    fn click_at(&mut self, row: usize, col: usize) {
        let Some(win_idx) = self.windows.iter().position(|w| {
            row >= w.top && row < w.top + w.rows && col >= w.left && col < w.left + w.cols
        }) else {
            return;
        };
        self.cur_win = win_idx;
        let id = self.windows[win_idx].buf_id;
        let cols = self.windows[win_idx].cols.max(1);
        let target_row = row - self.windows[win_idx].top;
        let target_col = col - self.windows[win_idx].left;
        let mut pos = self.windows[win_idx].page;
        let b = self.buf(id);
        let tw = TabConfig::from_filename(b.display_name()).width;

        for _ in 0..target_row {
            let next = dndn(b, pos, cols);
            if next == pos {
                break;
            }
            pos = next;
        }
        let mut cur_col = 0usize;
        while pos < b.len() {
            let ch = b.char_at(pos).unwrap();
            if ch == '\n' {
                break;
            }
            let w = char_width(ch, cur_col, tw);
            if cur_col + w > target_col || cur_col + w > cols {
                break;
            }
            cur_col += w;
            pos += ch.len_utf8();
        }
        self.windows[win_idx].point = pos;
        self.windows[win_idx].mark = None;
        self.windows[win_idx].reframe = false;
    }

    fn goto_line(&mut self) {
        if let Some(input) = self.prompt_input("Goto line: ", "") {
            if let Ok(line) = input.trim().parse::<usize>() {
                let id = self.cur_buf_id();
                if let Some(pt) = self.buf(id).line_to_point(line) {
                    self.windows[self.cur_win].point = pt;
                    self.set_msg(format!("Line {}", line));
                } else {
                    self.set_msg(format!("Line {}, not found", line));
                }
            }
        }
    }

    // --- Editing ---

    fn insert_char(&mut self, ch: char) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let (new_pt, delta) = self.buf_mut(id).insert_char(pt, ch);
        self.windows[self.cur_win].point = new_pt;
        self.windows[self.cur_win].mark = None;
        if new_pt == self.buf(id).len() && new_pt >= self.windows[self.cur_win].epage {
            self.windows[self.cur_win].reframe = true;
        }
        self.adjust_other_windows(id, pt, delta);
        self.suggester.on_edit(&self.buffers, id, new_pt);
    }

    fn insert_newline(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let cfg = TabConfig::from_filename(self.buf(id).display_name());
        let to_insert = {
            let b = self.buf(id);
            let ls = lnstart(b, pt);
            let before = &b.text[ls..pt];
            let base_indent: String = before
                .chars()
                .take_while(|&c| c == ' ' || c == '\t')
                .collect();
            let trimmed = before.trim_end();
            let extra = if matches!(
                trimmed.as_bytes().last(),
                Some(b'{' | b'[' | b'(' | b':')
            ) {
                if cfg.hard_tab {
                    "\t".to_string()
                } else {
                    " ".repeat(cfg.width)
                }
            } else {
                String::new()
            };
            format!("\n{}{}", base_indent, extra)
        };
        let (new_pt, delta) = self.buf_mut(id).insert_str(pt, &to_insert, true);
        self.windows[self.cur_win].point = new_pt;
        self.windows[self.cur_win].mark = None;
        if new_pt == self.buf(id).len() && new_pt >= self.windows[self.cur_win].epage {
            self.windows[self.cur_win].reframe = true;
        }
        self.adjust_other_windows(id, pt, delta);
        self.suggester.on_edit(&self.buffers, id, new_pt);
    }

    fn handle_tab(&mut self) {
        if let Some(mark) = self.windows[self.cur_win].mark {
            if mark != self.windows[self.cur_win].point {
                self.suggester.clear();
                self.indent_region(true);
                return;
            }
        }
        if let Some(ghost) = self.suggester.ghost.take() {
            self.suggester.clear();
            let id = self.cur_buf_id();
            let pt = self.windows[self.cur_win].point;
            let (new_pt, delta) = self.buf_mut(id).insert_str(pt, &ghost, true);
            self.windows[self.cur_win].point = new_pt;
            self.windows[self.cur_win].mark = None;
            self.adjust_other_windows(id, pt, delta);
            return;
        }
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let cfg = TabConfig::from_filename(self.buf(id).display_name());
        if cfg.hard_tab {
            self.insert_char('\t');
            return;
        }
        let col = {
            let b = self.buf(id);
            let ls = lnstart(b, pt);
            let mut c = 0;
            for ch in b.text[ls..pt].chars() {
                c += char_width(ch, c, cfg.width);
            }
            c
        };
        let spaces = cfg.width - (col % cfg.width);
        let pad = " ".repeat(spaces);
        let (new_pt, delta) = self.buf_mut(id).insert_str(pt, &pad, true);
        self.windows[self.cur_win].point = new_pt;
        self.windows[self.cur_win].mark = None;
        self.adjust_other_windows(id, pt, delta);
    }

    fn handle_backtab(&mut self) {
        if let Some(mark) = self.windows[self.cur_win].mark {
            if mark != self.windows[self.cur_win].point {
                self.indent_region(false);
                return;
            }
        }
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let cfg = TabConfig::from_filename(self.buf(id).display_name());
        let (ls, remove) = {
            let b = self.buf(id);
            let ls = lnstart(b, pt);
            let line = &b.text[ls..];
            let rem = if line.starts_with('\t') {
                1
            } else {
                line.bytes()
                    .take(cfg.width)
                    .take_while(|&c| c == b' ')
                    .count()
            };
            (ls, rem)
        };
        if remove == 0 {
            return;
        }
        let (_, delta) = self.buf_mut(id).delete_range(ls, ls + remove, pt);
        self.windows[self.cur_win].point = pt.saturating_sub(remove).max(ls);
        self.windows[self.cur_win].mark = None;
        self.adjust_other_windows(id, ls, delta);
    }

    fn indent_region(&mut self, indent: bool) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let Some(mark) = self.windows[self.cur_win].mark else {
            return;
        };
        let (reg_start, reg_end) = if pt < mark { (pt, mark) } else { (mark, pt) };
        let cfg = TabConfig::from_filename(self.buf(id).display_name());
        let pad = if cfg.hard_tab {
            "\t".to_string()
        } else {
            " ".repeat(cfg.width)
        };

        let (block_start, block_end, new_block) = {
            let b = self.buf(id);
            let block_start = lnstart(b, reg_start);
            let eff_end = if reg_end > reg_start && b.text.as_bytes()[reg_end - 1] == b'\n' {
                reg_end - 1
            } else {
                reg_end
            };
            let block_end = match b.text[eff_end..].find('\n') {
                Some(rel) => eff_end + rel,
                None => b.len(),
            };
            let slice = &b.text[block_start..block_end];
            let lines: Vec<&str> = slice.split('\n').collect();
            let single = lines.len() == 1;
            let mut out = String::with_capacity(slice.len() + lines.len() * pad.len());
            for (idx, line) in lines.iter().enumerate() {
                if idx > 0 {
                    out.push('\n');
                }
                if indent {
                    if !line.is_empty() || single {
                        out.push_str(&pad);
                    }
                    out.push_str(line);
                } else if let Some(rest) = line.strip_prefix('\t') {
                    out.push_str(rest);
                } else {
                    let strip = line
                        .bytes()
                        .take(cfg.width)
                        .take_while(|&c| c == b' ')
                        .count();
                    out.push_str(&line[strip..]);
                }
            }
            (block_start, block_end, out)
        };

        if new_block == self.buf(id).text[block_start..block_end] {
            return;
        }
        let delta = self
            .buf_mut(id)
            .replace_range(block_start, block_end, &new_block, pt);
        let new_end = block_start + new_block.len();
        if mark <= pt {
            self.windows[self.cur_win].mark = Some(block_start);
            self.windows[self.cur_win].point = new_end;
        } else {
            self.windows[self.cur_win].point = block_start;
            self.windows[self.cur_win].mark = Some(new_end);
        }
        self.adjust_other_windows(id, block_start, delta);
    }

    fn toggle_comment(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let mark = self.windows[self.cur_win].mark;
        let (reg_start, reg_end) = match mark {
            Some(m) if pt < m => (pt, m),
            Some(m) => (m, pt),
            None => (pt, pt),
        };
        let (prefix, suffix) = Lang::comment_delimiters(self.buf(id).display_name());

        let (block_start, block_end, new_block) = {
            let b = self.buf(id);
            let block_start = lnstart(b, reg_start);
            let eff_end = if reg_end > reg_start && b.text.as_bytes()[reg_end - 1] == b'\n' {
                reg_end - 1
            } else {
                reg_end
            };
            let block_end = match b.text[eff_end..].find('\n') {
                Some(rel) => eff_end + rel,
                None => b.len(),
            };
            let slice = &b.text[block_start..block_end];
            (block_start, block_end, toggle_comment_block(slice, prefix, suffix))
        };

        if new_block == self.buf(id).text[block_start..block_end] {
            return;
        }
        let delta = self
            .buf_mut(id)
            .replace_range(block_start, block_end, &new_block, pt);
        let new_end = block_start + new_block.len();
        match mark {
            Some(m) if m <= pt => {
                self.windows[self.cur_win].mark = Some(block_start);
                self.windows[self.cur_win].point = new_end;
            }
            Some(_) => {
                self.windows[self.cur_win].point = block_start;
                self.windows[self.cur_win].mark = Some(new_end);
            }
            None => {
                let shifted = if delta >= 0 {
                    pt.saturating_add(delta as usize)
                } else {
                    pt.saturating_sub((-delta) as usize)
                };
                let b = self.buf(id);
                self.windows[self.cur_win].point = b.clamp_boundary(shifted.clamp(block_start, new_end));
            }
        }
        self.adjust_other_windows(id, block_start, delta);
    }

    fn backspace(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        if pt == 0 {
            return;
        }
        let prev = self.buf(id).prev_char_boundary(pt);
        let (_, delta) = self.buf_mut(id).delete_range(prev, pt, pt);
        self.windows[self.cur_win].point = prev;
        self.windows[self.cur_win].mark = None;
        self.adjust_other_windows(id, prev, delta);
    }

    fn delete_char(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let next = self.buf(id).next_char_boundary(pt);
        if next == pt {
            return;
        }
        let (_, delta) = self.buf_mut(id).delete_range(pt, next, pt);
        self.windows[self.cur_win].mark = None;
        self.adjust_other_windows(id, pt, delta);
    }

    fn set_mark(&mut self) {
        let pt = self.windows[self.cur_win].point;
        self.windows[self.cur_win].mark = Some(pt);
        self.set_msg("Mark set");
    }

    fn record_kill(&mut self, text: String, append: bool) {
        if text.is_empty() {
            return;
        }
        if append {
            self.scrap.push_str(&text);
        } else {
            self.scrap = text;
        }
    }

    fn kill_to_eol(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let end = {
            let b = self.buf(id);
            if pt >= b.len() {
                return;
            }
            if b.char_at(pt) == Some('\n') {
                pt + 1
            } else {
                match b.text[pt..].find('\n') {
                    Some(rel) => pt + rel,
                    None => b.len(),
                }
            }
        };
        if end == pt {
            return;
        }
        let (removed, delta) = self.buf_mut(id).delete_range(pt, end, pt);
        self.record_kill(removed, self.last_was_kill);
        self.last_was_kill = true;
        self.windows[self.cur_win].mark = None;
        self.adjust_other_windows(id, pt, delta);
    }

    fn copy_cut(&mut self, cut: bool) {
        let w = &self.windows[self.cur_win];
        let Some(mark) = w.mark else {
            return;
        };
        let pt = w.point;
        if mark == pt {
            return;
        }
        let (start, end) = if pt < mark { (pt, mark) } else { (mark, pt) };
        let id = w.buf_id;

        if cut {
            let (removed, delta) = self.buf_mut(id).delete_range(start, end, pt);
            let n = removed.len();
            self.record_kill(removed, self.last_was_kill);
            self.last_was_kill = true;
            self.windows[self.cur_win].point = start;
            self.windows[self.cur_win].mark = None;
            self.adjust_other_windows(id, start, delta);
            self.set_msg(format!("{} bytes cut.", n));
        } else {
            let copied = self.buf(id).text[start..end].to_string();
            let n = copied.len();
            self.record_kill(copied, false);
            self.last_was_kill = false;
            self.windows[self.cur_win].mark = None;
            self.set_msg(format!("{} bytes copied.", n));
        }
    }

    fn paste(&mut self) {
        if self.scrap.is_empty() {
            self.set_msg("Scrap is empty. Nothing to paste.");
            return;
        }
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let text = self.scrap.clone();
        let (new_pt, delta) = self.buf_mut(id).insert_str(pt, &text, true);
        self.windows[self.cur_win].point = new_pt;
        self.windows[self.cur_win].mark = None;
        self.adjust_other_windows(id, pt, delta);
    }

    fn undo(&mut self) {
        let id = self.cur_buf_id();
        let cur_pt = self.windows[self.cur_win].point;
        if let Some((new_cursor, edit_pt, delta)) = self.buf_mut(id).undo(cur_pt) {
            let w = &mut self.windows[self.cur_win];
            w.point = new_cursor;
            w.mark = None;
            if w.point < w.page || w.point >= w.epage {
                w.reframe = true;
            }
            self.adjust_other_windows(id, edit_pt, delta);
            self.set_msg("Undo!");
        } else {
            self.set_msg("No further undo information");
        }
    }

    // --- Search & Replace ---

    fn search(&mut self, forward: bool) {
        let orig_pt = self.windows[self.cur_win].point;
        let mut anchor = orig_pt;
        let mut dir_forward = forward;
        let mut query = String::new();
        let mut status_prefix = "";
        let mut last_good_query = String::new();
        let mut last_good_pt = orig_pt;
        let mut last_good_match: Option<(usize, usize)> = None;
        let mut last_good_anchor = orig_pt;

        loop {
            let dir_label = if dir_forward {
                "I-search: "
            } else {
                "I-search backward: "
            };
            let prompt = format!("{}{}{}", status_prefix, dir_label, query);
            self.render(Some((&prompt, prompt.len())));

            let Some(k) = read_key(&self.term) else {
                self.windows[self.cur_win].search_match = None;
                return;
            };

            match k {
                Key::Esc | Key::Enter => {
                    if !query.is_empty() {
                        self.search_text = query;
                    }
                    self.windows[self.cur_win].search_match = None;
                    return;
                }
                Key::Ctrl(b'g') => {
                    if status_prefix == "Failing " {
                        query = last_good_query.clone();
                        anchor = last_good_anchor;
                        let w = &mut self.windows[self.cur_win];
                        w.point = last_good_pt;
                        w.search_match = last_good_match;
                        status_prefix = "";
                    } else {
                        let w = &mut self.windows[self.cur_win];
                        w.point = orig_pt;
                        w.search_match = None;
                        if w.point < w.page || w.point >= w.epage {
                            w.reframe = true;
                        }
                        self.set_msg("Quit");
                        return;
                    }
                }
                Key::Ctrl(b's') | Key::Ctrl(b'r') => {
                    let next_fwd = k == Key::Ctrl(b's');
                    let wrap = status_prefix == "Failing " && dir_forward == next_fwd;
                    dir_forward = next_fwd;
                    if query.is_empty() && !self.search_text.is_empty() {
                        query = self.search_text.clone();
                    }
                    if query.is_empty() {
                        status_prefix = "";
                        continue;
                    }
                    let id = self.cur_buf_id();
                    let cur_match = self.windows[self.cur_win].search_match;
                    let found = if dir_forward {
                        let start = if wrap {
                            0
                        } else if let Some((s, _)) = cur_match {
                            self.buf(id).next_char_boundary(s)
                        } else {
                            self.windows[self.cur_win].point
                        };
                        self.buf(id).search_forward(start, &query)
                    } else {
                        let limit = if wrap {
                            self.buf(id).len()
                        } else if let Some((_, e)) = cur_match {
                            self.buf(id).prev_char_boundary(e)
                        } else {
                            self.windows[self.cur_win].point
                        };
                        self.buf(id).search_backward(limit, &query)
                    };
                    if let Some((s, e)) = found {
                        let pt = if dir_forward { e } else { s };
                        anchor = s;
                        self.windows[self.cur_win].point = pt;
                        self.windows[self.cur_win].search_match = Some((s, e));
                        status_prefix = if wrap { "Wrapped " } else { "" };
                        last_good_query = query.clone();
                        last_good_pt = pt;
                        last_good_match = Some((s, e));
                        last_good_anchor = anchor;
                    } else {
                        self.windows[self.cur_win].search_match = None;
                        status_prefix = "Failing ";
                    }
                }
                Key::Backspace => {
                    query.pop();
                    if query.is_empty() {
                        self.windows[self.cur_win].point = orig_pt;
                        self.windows[self.cur_win].search_match = None;
                        anchor = orig_pt;
                        status_prefix = "";
                        last_good_query.clear();
                        last_good_pt = orig_pt;
                        last_good_match = None;
                        last_good_anchor = orig_pt;
                    } else {
                        self.update_isearch(anchor, &query, dir_forward, &mut status_prefix);
                        if status_prefix != "Failing " {
                            last_good_query = query.clone();
                            last_good_pt = self.windows[self.cur_win].point;
                            last_good_match = self.windows[self.cur_win].search_match;
                            last_good_anchor = anchor;
                        }
                    }
                }
                Key::Char(ch) => {
                    query.push(ch);
                    self.update_isearch(anchor, &query, dir_forward, &mut status_prefix);
                    if status_prefix != "Failing " {
                        last_good_query = query.clone();
                        last_good_pt = self.windows[self.cur_win].point;
                        last_good_match = self.windows[self.cur_win].search_match;
                        last_good_anchor = anchor;
                    }
                }
                Key::Resize => self.resize(),
                Key::Timeout | Key::Unknown => {}
                other => {
                    // Emacs behavior: any movement/editing key exits I-search at the
                    // current match and immediately executes that key.
                    if !query.is_empty() {
                        self.search_text = query;
                    }
                    self.windows[self.cur_win].search_match = None;
                    self.handle_key(other);
                    return;
                }
            }
        }
    }

    fn query_replace(&mut self) {
        let id = self.cur_buf_id();
        let (start_pos, mut end_limit) = {
            let w = &self.windows[self.cur_win];
            match w.mark {
                Some(m) if m != w.point => (w.point.min(m), Some(w.point.max(m))),
                _ => (w.point, None),
            }
        };
        let prompt_from = if end_limit.is_some() {
            "Query replace in region: "
        } else {
            "Query replace: "
        };
        let Some(from) = self.prompt_input(prompt_from, "") else {
            self.set_msg("Quit");
            return;
        };
        let prompt = format!("Query replace {} with: ", from);
        let Some(to) = self.prompt_line(&prompt, "", Some(""), |_| Vec::new()) else {
            self.set_msg("Quit");
            return;
        };

        let mut pos = start_pos;
        let mut replaced = 0usize;
        let mut replace_all = false;
        let qprompt = format!("Replace {} with {}? (y/n/!/q) ", from, to);

        while let Some((m, end)) = self.buf(id).search_forward(pos, &from) {
            if end_limit.is_some_and(|lim| end > lim) {
                break;
            }
            self.windows[self.cur_win].point = m;
            self.windows[self.cur_win].search_match = Some((m, end));

            let do_replace = if replace_all {
                true
            } else {
                self.render(Some((&qprompt, qprompt.len())));
                match read_key(&self.term) {
                    Some(Key::Char('y' | 'Y' | ' ')) => true,
                    Some(Key::Char('n' | 'N') | Key::Backspace) => false,
                    Some(Key::Char('!')) => {
                        replace_all = true;
                        true
                    }
                    Some(Key::Char('q' | 'Q') | Key::Ctrl(b'g') | Key::Esc | Key::Enter) | None => {
                        break;
                    }
                    _ => continue,
                }
            };

            if do_replace {
                let delta = self.buf_mut(id).replace_range(m, end, &to, m);
                self.adjust_other_windows(id, m, delta);
                if let Some(ref mut lim) = end_limit {
                    *lim = (*lim as isize + delta).max(0) as usize;
                }
                pos = m + to.len();
                self.windows[self.cur_win].point = pos;
                replaced += 1;
            } else {
                pos = end;
            }
        }

        self.windows[self.cur_win].search_match = None;
        self.windows[self.cur_win].mark = None;
        self.set_msg(format!("Replaced {} occurrence(s)", replaced));
    }

    fn update_isearch(
        &mut self,
        anchor: usize,
        query: &str,
        dir_forward: bool,
        status_prefix: &mut &'static str,
    ) {
        let id = self.cur_buf_id();
        if dir_forward {
            if let Some((s, end)) = self.buf(id).search_forward(anchor, query) {
                self.windows[self.cur_win].point = end;
                self.windows[self.cur_win].search_match = Some((s, end));
                *status_prefix = "";
            } else {
                self.windows[self.cur_win].search_match = None;
                *status_prefix = "Failing ";
            }
        } else {
            let limit = {
                let b = self.buf(id);
                let mut lim = anchor;
                for _ in query.chars() {
                    lim = b.next_char_boundary(lim);
                }
                lim
            };
            if let Some((s, e)) = self.buf(id).search_backward(limit, query) {
                self.windows[self.cur_win].point = s;
                self.windows[self.cur_win].search_match = Some((s, e));
                *status_prefix = "";
            } else {
                self.windows[self.cur_win].search_match = None;
                *status_prefix = "Failing ";
            }
        }
    }

    // --- Buffers & Files ---

    fn switch_window_buffer(&mut self, new_buf_id: usize) {
        let old_id = self.windows[self.cur_win].buf_id;
        if old_id != new_buf_id {
            self.last_buf_id = Some(old_id);
        }
        let old_pt = self.windows[self.cur_win].point;
        let old_page = self.windows[self.cur_win].page;
        let old_mark = self.windows[self.cur_win].mark;
        {
            let ob = self.buf_mut(old_id);
            ob.saved_point = old_pt;
            ob.saved_page = old_page;
            ob.saved_mark = old_mark;
        }
        let (pt, page, mark) = {
            let nb = self.buf(new_buf_id);
            (nb.saved_point, nb.saved_page, nb.saved_mark)
        };
        let w = &mut self.windows[self.cur_win];
        w.buf_id = new_buf_id;
        w.point = pt;
        w.page = page;
        w.mark = mark;
        w.reframe = false;
    }

    fn find_file(&mut self) {
        let Some(path) = self.prompt_filename("Find file: ") else {
            return;
        };
        if let Some(id) = self.find_buffer_id(&path) {
            self.switch_window_buffer(id);
            return;
        }
        let id = self.create_buffer(path.clone(), Some(path.clone()));
        match self.buf_mut(id).load_file(&path) {
            Ok(n) => self.set_msg(format!("File \"{}\" {} bytes read.", path, n)),
            Err(_) => self.set_msg(format!("New file {}", path)),
        }
        self.switch_window_buffer(id);
    }

    fn find_alternate_file(&mut self) {
        let id = self.cur_buf_id();
        if self.buf(id).modified && !self.prompt_yesno("Discard changes (y/n) ?") {
            return;
        }
        let default = self.buf(id).fname.clone();
        let prompt = match &default {
            Some(f) => format!("Find alternate file (default {}): ", f),
            None => "Find alternate file: ".to_string(),
        };
        let Some(path) = self
            .prompt_line(&prompt, "", default.as_deref(), |prefix| {
                complete_path(&expand_tilde(prefix))
            })
            .map(|s| expand_tilde(&s))
        else {
            self.set_msg("Quit");
            return;
        };

        let same_file = default.as_deref() == Some(path.as_str());
        if !same_file {
            if let Some(existing) = self.find_buffer_id(&path) {
                self.switch_window_buffer(existing);
                return;
            }
            let b = self.buf_mut(id);
            b.name = path.clone();
            b.fname = Some(path.clone());
        }
        if self.reload_buffer(id, &path) {
            let n = self.buf(id).len();
            self.set_msg(format!("File \"{}\" {} bytes read.", path, n));
        } else {
            self.set_msg(format!("Failed to read \"{}\"", path));
        }
    }

    fn insert_file_cmd(&mut self) {
        let Some(path) = self.prompt_filename("Insert file: ") else {
            return;
        };
        match fs::read(&path) {
            Ok(bytes) => {
                let content = String::from_utf8_lossy(&bytes).into_owned();
                let n = content.len();
                let id = self.cur_buf_id();
                let pt = self.windows[self.cur_win].point;
                let (new_pt, delta) = self.buf_mut(id).insert_str(pt, &content, true);
                self.windows[self.cur_win].point = new_pt;
                self.adjust_other_windows(id, pt, delta);
                self.set_msg(format!("File \"{}\" {} bytes read.", path, n));
            }
            Err(_) => self.set_msg(format!("Failed to find file \"{}\".", path)),
        }
    }

    fn reload_buffer(&mut self, id: usize, path: &str) -> bool {
        if self.buf_mut(id).load_file(path).is_err() {
            return false;
        }
        let b = self.buf_mut(id);
        b.saved_point = b.clamp_boundary(b.saved_point);
        b.saved_page = b.clamp_boundary(b.saved_page);
        b.saved_mark = b.saved_mark.map(|m| b.clamp_boundary(m));
        let b = self.buffers.iter().find(|b| b.id == id).unwrap();
        for w in &mut self.windows {
            if w.buf_id == id {
                w.point = b.clamp_boundary(w.point);
                w.page = b.clamp_boundary(w.page);
                w.mark = w.mark.map(|m| b.clamp_boundary(m));
                w.reframe = true;
            }
        }
        true
    }

    fn check_external_changes(&mut self) -> bool {
        if self.last_mtime_check.elapsed() < Duration::from_millis(500) {
            return false;
        }
        self.last_mtime_check = Instant::now();

        let stale: Vec<(usize, String)> = self
            .buffers
            .iter()
            .filter(|b| !b.modified && b.changed_on_disk())
            .filter_map(|b| Some((b.id, b.fname.clone()?)))
            .collect();
        if stale.is_empty() {
            return false;
        }

        let cur_id = self.cur_buf_id();
        let mut changed = false;
        for (id, path) in stale {
            if self.reload_buffer(id, &path) {
                if id == cur_id {
                    self.set_msg(format!("Reverted \"{}\"", path));
                }
                changed = true;
            }
        }
        changed
    }

    fn save_buffer_with_conflict_check(&mut self, id: usize, path: &str) -> bool {
        if self.buf(id).changed_on_disk() {
            let prompt = "File changed on disk: (o)verwrite, (r)eload, (c)ancel? ";
            self.render(Some((prompt, prompt.len())));
            match read_key(&self.term) {
                Some(Key::Char('o' | 'O')) => {}
                Some(Key::Char('r' | 'R')) => {
                    if self.reload_buffer(id, path) {
                        self.set_msg(format!("Reloaded \"{}\"", path));
                        return true;
                    }
                    self.set_msg(format!("Failed to reload \"{}\"", path));
                    return false;
                }
                _ => {
                    self.set_msg("Save canceled");
                    return false;
                }
            }
        }
        match self.buf_mut(id).save_file(path) {
            Ok(n) => {
                if DocKind::from_filename(path) == Some(DocKind::Typst) {
                    let root = resolve_root(path, &self.buf(id).text, DocKind::Typst);
                    if let Some(wmsg) = self.doc.maybe_auto_watch(root) {
                        self.set_msg(wmsg);
                        return true;
                    }
                }
                self.set_msg(format!("File \"{}\" {} bytes saved.", path, n));
                true
            }
            Err(e) => {
                self.set_msg(format!("Failed to save \"{}\": {}", path, e));
                false
            }
        }
    }

    fn save_buffer(&mut self) {
        let id = self.cur_buf_id();
        if let Some(path) = self.buf(id).fname.clone() {
            if !self.buf(id).modified
                && !self.buf(id).changed_on_disk()
                && Path::new(&path).exists()
            {
                self.set_msg("(No changes need to be saved)");
                return;
            }
            self.save_buffer_with_conflict_check(id, &path);
        } else {
            self.write_file();
        }
    }

    fn write_file(&mut self) {
        let id = self.cur_buf_id();
        let current_fname = self.buf(id).fname.clone();
        let default = current_fname.as_deref().unwrap_or("");
        let Some(raw_path) = self.prompt_filename_with_initial("Write file: ", default) else {
            return;
        };
        let path = match resolve_write_target(&raw_path, current_fname.as_deref()) {
            Ok(p) => p,
            Err(msg) => {
                self.set_msg(msg);
                return;
            }
        };
        if Path::new(&path).exists()
            && !self.prompt_yesno(&format!("File \"{}\" exists; overwrite (y/n) ?", path))
        {
            self.set_msg("Save canceled");
            return;
        }
        match self.buf_mut(id).save_file(&path) {
            Ok(n) => {
                let b = self.buf_mut(id);
                b.name = path.clone();
                b.fname = Some(path.clone());
                self.set_msg(format!("File \"{}\" {} bytes saved.", path, n));
            }
            Err(e) => self.set_msg(format!("Failed to save \"{}\": {}", path, e)),
        }
    }

    fn switch_buffer_cmd(&mut self) {
        let cur_id = self.cur_buf_id();
        let default_id = self
            .last_buf_id
            .filter(|&id| id != cur_id && self.buffers.iter().any(|b| b.id == id))
            .or_else(|| {
                self.buffers
                    .iter()
                    .find(|b| b.id != cur_id)
                    .map(|b| b.id)
            })
            .unwrap_or(cur_id);
        let default_name = self.buf(default_id).display_name().to_string();
        let prompt = format!("Switch to buffer (default {}): ", default_name);
        let names: Vec<String> = self
            .buffers
            .iter()
            .map(|b| b.display_name().to_string())
            .collect();

        let Some(chosen) = self.prompt_line(&prompt, "", Some(&default_name), |prefix| {
            names
                .iter()
                .filter(|name| name.starts_with(prefix))
                .cloned()
                .collect()
        }) else {
            self.set_msg("Quit");
            return;
        };

        let target_id = if let Some(id) = self.find_buffer_id(&chosen) {
            id
        } else {
            self.create_buffer(chosen, None)
        };
        self.switch_window_buffer(target_id);
    }

    fn list_buffers(&mut self) {
        let cur_id = self.cur_buf_id();
        let mut selected = self
            .buffers
            .iter()
            .position(|b| b.id == cur_id)
            .unwrap_or(0);

        loop {
            if self.buffers.is_empty() {
                break;
            }
            selected = selected.min(self.buffers.len() - 1);
            self.buffer_list_sel = Some(selected);
            let prompt = "Buffer list: C-n/C-p move, RET switch, k kill, q quit";
            self.render(Some((prompt, prompt.len())));

            let Some(k) = read_key(&self.term) else {
                break;
            };
            match k {
                Key::Ctrl(b'n') | Key::Down => {
                    if selected + 1 < self.buffers.len() {
                        selected += 1;
                    }
                }
                Key::Ctrl(b'p') | Key::Up => {
                    selected = selected.saturating_sub(1);
                }
                Key::Enter => {
                    let target_id = self.buffers[selected].id;
                    self.buffer_list_sel = None;
                    self.switch_window_buffer(target_id);
                    return;
                }
                Key::Char('k' | 'K' | 'd' | 'D') => {
                    let target_id = self.buffers[selected].id;
                    self.kill_buffer_by_id(target_id);
                }
                Key::Char('q' | 'Q') | Key::Ctrl(b'g') | Key::Esc => {
                    break;
                }
                Key::Resize => self.resize(),
                _ => {}
            }
        }
        self.buffer_list_sel = None;
    }

    fn kill_buffer(&mut self) {
        let kill_id = self.cur_buf_id();
        self.kill_buffer_by_id(kill_id);
    }

    fn kill_buffer_by_id(&mut self, kill_id: usize) {
        if self.buffers.len() == 1 && self.buf(kill_id).display_name() == "*scratch*" {
            return;
        }
        if self.buf(kill_id).modified && !self.prompt_yesno("Discard changes (y/n) ?") {
            return;
        }
        if self.buffers.len() == 1 {
            self.create_buffer("*scratch*".to_string(), None);
        }
        let fallback_id = self
            .buffers
            .iter()
            .find(|b| b.id != kill_id)
            .map(|b| b.id)
            .unwrap();
        for w in &mut self.windows {
            if w.buf_id == kill_id {
                w.buf_id = fallback_id;
                w.point = 0;
                w.page = 0;
                w.mark = None;
            }
        }
        if self.last_buf_id == Some(kill_id) {
            self.last_buf_id = None;
        }
        self.buffers.retain(|b| b.id != kill_id);
    }

    fn quit_ask(&mut self) {
        if self.buffers.iter().any(|b| b.modified) {
            if !self.prompt_yesno("Modified buffers exist; really exit (y/n) ?") {
                return;
            }
        }
        self.done = true;
    }

    // --- Windows ---

    fn split_window_below(&mut self) {
        let cur = &self.windows[self.cur_win];
        if cur.rows < 3 {
            self.set_msg(format!("Cannot split a {} line window", cur.rows));
            return;
        }
        let ntru = (cur.rows - 1) / 2;
        let ntrl = (cur.rows - 1) - ntru;
        let mut new_w = Window::new(cur.buf_id, cur.top + ntru + 1, cur.left, ntrl, cur.cols);
        new_w.point = cur.point;
        new_w.page = cur.page;
        new_w.mark = cur.mark;
        self.windows[self.cur_win].rows = ntru;
        self.windows.insert(self.cur_win + 1, new_w);
    }

    fn split_window_right(&mut self) {
        let cur = &self.windows[self.cur_win];
        if cur.cols < 7 {
            self.set_msg(format!("Cannot split a {} column window", cur.cols));
            return;
        }
        let left_cols = (cur.cols - 1) / 2;
        let right_cols = (cur.cols - 1) - left_cols;
        let mut new_w = Window::new(
            cur.buf_id,
            cur.top,
            cur.left + left_cols + 1,
            cur.rows,
            right_cols,
        );
        new_w.point = cur.point;
        new_w.page = cur.page;
        new_w.mark = cur.mark;
        new_w.reframe = true;
        self.windows[self.cur_win].cols = left_cols;
        self.windows[self.cur_win].reframe = true;
        self.windows.insert(self.cur_win + 1, new_w);
    }

    fn delete_window(&mut self) {
        if self.windows.len() == 1 {
            self.set_msg("Attempt to delete sole ordinary window");
            return;
        }
        let dead = self.windows.remove(self.cur_win);
        let mut merged = false;

        // Try merging with a neighbor sharing an exact vertical or horizontal edge
        for w in &mut self.windows {
            if w.top == dead.top && w.rows == dead.rows {
                if w.left + w.cols + 1 == dead.left {
                    w.cols += dead.cols + 1;
                    w.reframe = true;
                    merged = true;
                    break;
                } else if dead.left + dead.cols + 1 == w.left {
                    w.left = dead.left;
                    w.cols += dead.cols + 1;
                    w.reframe = true;
                    merged = true;
                    break;
                }
            } else if w.left == dead.left && w.cols == dead.cols {
                if w.top + w.rows + 1 == dead.top {
                    w.rows += dead.rows + 1;
                    w.reframe = true;
                    merged = true;
                    break;
                } else if dead.top + dead.rows + 1 == w.top {
                    w.top = dead.top;
                    w.rows += dead.rows + 1;
                    w.reframe = true;
                    merged = true;
                    break;
                }
            }
        }

        if !merged {
            // Fallback for nested T-splits: give remaining window full screen if 1 left
            if self.windows.len() == 1 {
                self.windows[0].top = 0;
                self.windows[0].left = 0;
                self.windows[0].rows = self.rows.saturating_sub(2);
                self.windows[0].cols = self.cols;
                self.windows[0].reframe = true;
            }
        }

        if self.cur_win >= self.windows.len() {
            self.cur_win = self.windows.len() - 1;
        }
    }

    fn next_window(&mut self) {
        self.cur_win = (self.cur_win + 1) % self.windows.len();
    }

    fn collapse_to_current_window(&mut self) {
        let mut w = self.windows.remove(self.cur_win);
        w.top = 0;
        w.left = 0;
        w.rows = self.rows.saturating_sub(2);
        w.cols = self.cols;
        w.reframe = true;
        self.windows.clear();
        self.windows.push(w);
        self.cur_win = 0;
    }

    fn delete_other_windows(&mut self) {
        if self.windows.len() == 1 {
            self.set_msg("Only 1 window");
            return;
        }
        self.collapse_to_current_window();
    }

    fn resize(&mut self) {
        let (rows, cols) = self.term.size();
        self.rows = rows;
        self.cols = cols;
        self.collapse_to_current_window();
    }

    // --- Document Build & View (LaTeX / Typst) ---

    fn poll_doc(&mut self) -> bool {
        let (msg, log_updated) = self.doc.poll();
        let mut changed = false;
        if log_updated {
            self.sync_doc_log_buffer();
            changed = true;
        }
        if let Some(m) = msg {
            self.set_msg(m);
            changed = true;
        }
        changed
    }

    fn current_doc(&self) -> Option<(DocKind, PathBuf)> {
        let id = self.cur_buf_id();
        let b = self.buf(id);
        let fname = b.fname.as_deref()?;
        let kind = DocKind::from_filename(fname)?;
        let root = resolve_root(fname, &b.text, kind);
        Some((kind, root))
    }

    fn save_if_modified(&mut self, id: usize) -> bool {
        if !self.buf(id).modified {
            return true;
        }
        let Some(path) = self.buf(id).fname.clone() else {
            self.set_msg("Save buffer first (C-x C-s)");
            return false;
        };
        self.save_buffer_with_conflict_check(id, &path)
    }

    fn doc_command(&mut self) {
        let Some((kind, root)) = self.current_doc() else {
            self.set_msg("Not a LaTeX (.tex) or Typst (.typ) file");
            return;
        };
        let id = self.cur_buf_id();
        let modified = self.buf(id).modified;
        let default = self.doc.default_command(kind, &root, modified);
        let choices = self.doc.command_choices(kind, &root);

        let Some(cmd) = self.prompt_doc_command(default, &choices) else {
            self.set_msg("Quit");
            return;
        };

        match cmd.to_ascii_lowercase().as_str() {
            "view" => match open_pdf(&root) {
                Ok(m) | Err(m) => self.set_msg(m),
            },
            "clean" => {
                let m = clean_latex_aux(&root);
                self.set_msg(m);
            }
            "watch" => {
                if kind != DocKind::Typst {
                    self.set_msg("Watch mode is for Typst (.typ) files");
                    return;
                }
                if !self.save_if_modified(id) {
                    return;
                }
                match self.doc.start_typst_watch(root) {
                    Ok(m) | Err(m) => self.set_msg(m),
                }
            }
            "stop" => {
                if self.doc.stop_watch_manual() {
                    self.set_msg("Stopped typst watch");
                } else {
                    self.set_msg("No watch process running");
                }
            }
            _ => {
                if !self.save_if_modified(id) {
                    return;
                }
                match self.doc.start_build(kind, root, &cmd) {
                    Ok(m) | Err(m) => self.set_msg(m),
                }
            }
        }
    }

    fn doc_view(&mut self) {
        let Some((_, root)) = self.current_doc() else {
            self.set_msg("Not a LaTeX (.tex) or Typst (.typ) file");
            return;
        };
        match open_pdf(&root) {
            Ok(m) | Err(m) => self.set_msg(m),
        }
    }

    fn doc_show_log(&mut self) {
        let Some(kind) = self.doc.last_kind.or_else(|| self.current_doc().map(|(k, _)| k)) else {
            self.set_msg("No build output yet");
            return;
        };
        if self.doc.last_output.is_empty() {
            self.set_msg("No build output yet");
            return;
        }

        let buf_name = kind.log_buffer_name();
        let log_id = if let Some(id) = self.find_buffer_id(buf_name) {
            id
        } else {
            self.create_buffer(buf_name.to_string(), None)
        };
        let output_text = self.doc.last_output.clone();
        {
            let b = self.buf_mut(log_id);
            b.text = output_text;
            b.modified = false;
            b.saved_point = b.text.len();
            b.saved_page = 0;
            b.saved_mark = None;
        }

        if let Some(win_idx) = self.windows.iter().position(|w| w.buf_id == log_id) {
            self.cur_win = win_idx;
            let len = self.buf(log_id).len();
            self.windows[win_idx].point = len;
            self.windows[win_idx].reframe = true;
            return;
        }

        if self.windows.len() == 1 && self.windows[0].rows >= 6 {
            self.split_window_below();
            self.cur_win = 1;
            self.switch_window_buffer(log_id);
        } else {
            let target_win = if self.windows.len() > 1 {
                (self.cur_win + 1) % self.windows.len()
            } else {
                self.cur_win
            };
            self.cur_win = target_win;
            self.switch_window_buffer(log_id);
        }
        let len = self.buf(log_id).len();
        self.windows[self.cur_win].point = len;
        self.windows[self.cur_win].reframe = true;
    }

    fn sync_doc_log_buffer(&mut self) {
        let Some(kind) = self.doc.last_kind else {
            return;
        };
        let buf_name = kind.log_buffer_name();
        let Some(log_id) = self.find_buffer_id(buf_name) else {
            return;
        };
        let new_text = self.doc.last_output.clone();
        let new_len = new_text.len();
        {
            let b = self.buf_mut(log_id);
            b.text = new_text;
            b.modified = false;
            b.saved_point = b.saved_point.min(new_len);
            b.saved_page = b.saved_page.min(new_len);
        }
        for w in &mut self.windows {
            if w.buf_id == log_id {
                w.point = new_len;
                w.page = w.page.min(new_len);
                w.mark = None;
                w.reframe = true;
            }
        }
    }

    fn prompt_doc_command(&mut self, default: &str, choices: &[&str]) -> Option<String> {
        let prompt = format!("Command (default {}): ", default);
        self.prompt_line(&prompt, "", Some(default), |prefix| {
            let low = prefix.to_ascii_lowercase();
            choices
                .iter()
                .filter(|c| c.to_ascii_lowercase().starts_with(&low))
                .map(|c| (*c).to_string())
                .collect()
        })
    }

    // --- Prompts & Completion ---

    fn prompt_yesno(&mut self, prompt: &str) -> bool {
        let line = format!("{} n", prompt);
        let cursor_col = prompt.len() + 1;
        self.render(Some((&line, cursor_col)));
        matches!(read_key(&self.term), Some(Key::Char('y' | 'Y')))
    }

    fn prompt_line<F>(
        &mut self,
        prompt: &str,
        initial: &str,
        default: Option<&str>,
        mut complete: F,
    ) -> Option<String>
    where
        F: FnMut(&str) -> Vec<String>,
    {
        let mut buf = initial.to_string();
        let mut cursor = buf.len();
        self.completions.clear();

        loop {
            let line = format!("{}{}", prompt, buf);
            let mut cursor_col = 0;
            for ch in prompt.chars().chain(buf[..cursor].chars()) {
                cursor_col += char_width(ch, cursor_col, 8);
            }
            self.render(Some((&line, cursor_col)));
            let Some(key) = read_key(&self.term) else {
                self.completions.clear();
                return None;
            };
            let mut edited = false;
            match key {
                Key::Enter => {
                    self.completions.clear();
                    return if buf.is_empty() {
                        default.map(str::to_string)
                    } else {
                        Some(buf)
                    };
                }
                Key::Ctrl(b'g') | Key::Esc => {
                    self.completions.clear();
                    return None;
                }
                Key::Left | Key::Ctrl(b'b') => {
                    cursor = str_prev_char(&buf, cursor);
                }
                Key::Right | Key::Ctrl(b'f') => {
                    cursor = str_next_char(&buf, cursor);
                }
                Key::Home | Key::Ctrl(b'a') => {
                    cursor = 0;
                }
                Key::End | Key::Ctrl(b'e') => {
                    cursor = buf.len();
                }
                Key::Backspace => {
                    if cursor > 0 {
                        let prev = str_prev_char(&buf, cursor);
                        buf.drain(prev..cursor);
                        cursor = prev;
                        edited = true;
                    }
                }
                Key::Delete | Key::Ctrl(b'd') => {
                    if cursor < buf.len() {
                        let next = str_next_char(&buf, cursor);
                        buf.drain(cursor..next);
                        edited = true;
                    }
                }
                Key::Ctrl(b'k') => {
                    if cursor < buf.len() {
                        buf.truncate(cursor);
                        edited = true;
                    }
                }
                Key::Ctrl(b'u') => {
                    if !buf.is_empty() {
                        buf.clear();
                        cursor = 0;
                        edited = true;
                    }
                }
                Key::Ctrl(b'y') => {
                    let first_line = self.scrap.split('\n').next().unwrap_or("");
                    if !first_line.is_empty() {
                        buf.insert_str(cursor, first_line);
                        cursor += first_line.len();
                        edited = true;
                    }
                }
                Key::Tab => {
                    let matches = complete(&buf);
                    match matches.len() {
                        0 => self.completions.clear(),
                        1 => {
                            buf = matches[0].clone();
                            cursor = buf.len();
                            self.completions.clear();
                        }
                        _ => {
                            let lcp = longest_common_prefix(&matches);
                            if lcp.len() > buf.len() {
                                buf = lcp;
                                cursor = buf.len();
                            }
                            self.completions = matches;
                        }
                    }
                }
                Key::Char(ch) => {
                    buf.insert(cursor, ch);
                    cursor += ch.len_utf8();
                    edited = true;
                }
                _ => {}
            }
            if edited && !self.completions.is_empty() {
                self.completions = complete(&buf);
            }
        }
    }

    fn prompt_input(&mut self, prompt: &str, initial: &str) -> Option<String> {
        self.prompt_line(prompt, initial, None, |_| Vec::new())
    }

    fn prompt_filename(&mut self, prompt: &str) -> Option<String> {
        self.prompt_filename_with_initial(prompt, "")
    }

    fn prompt_filename_with_initial(&mut self, prompt: &str, initial: &str) -> Option<String> {
        self.prompt_line(prompt, initial, None, |prefix| {
            complete_path(&expand_tilde(prefix))
        })
        .map(|s| expand_tilde(&s))
    }
}

fn resolve_write_target(input: &str, current_fname: Option<&str>) -> Result<String, String> {
    let target = Path::new(input);
    if target.is_dir() {
        if let Some(name) = current_fname.and_then(|f| Path::new(f).file_name()) {
            return Ok(target.join(name).to_string_lossy().into_owned());
        }
        return Err(format!("Cannot write to directory \"{}\"", input));
    }
    Ok(input.to_string())
}

fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix('~') {
        if rest.is_empty() || rest.starts_with('/') {
            if let Ok(home) = std::env::var("HOME") {
                return format!("{}{}", home, rest);
            }
        }
    }
    path.to_string()
}

fn complete_path(prefix: &str) -> Vec<String> {
    let (dir_str, file_prefix) = match prefix.rfind('/') {
        Some(idx) => (&prefix[..=idx], &prefix[idx + 1..]),
        None => ("", prefix),
    };
    let search_dir = if dir_str.is_empty() { "." } else { dir_str };
    let Ok(entries) = fs::read_dir(search_dir) else {
        return Vec::new();
    };
    let mut results: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if !name.starts_with(file_prefix) {
                return None;
            }
            let mut full = format!("{}{}", dir_str, name);
            if Path::new(&full).is_dir() {
                full.push('/');
            }
            Some(full)
        })
        .collect();
    results.sort();
    results
}

fn toggle_comment_block(slice: &str, prefix: &str, suffix: &str) -> String {
    let lines: Vec<&str> = slice.split('\n').collect();
    let has_non_empty = lines.iter().any(|l| !l.trim().is_empty());
    let all_commented = has_non_empty
        && lines.iter().filter(|l| !l.trim().is_empty()).all(|l| {
            let trimmed = l.trim_start();
            trimmed.starts_with(prefix) && (suffix.is_empty() || l.trim_end().ends_with(suffix))
        });

    let min_indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.bytes().take_while(|&b| b == b' ' || b == b'\t').count())
        .min()
        .unwrap_or(0);

    let single = lines.len() == 1;
    let mut out = String::with_capacity(slice.len() + lines.len() * (prefix.len() + suffix.len() + 2));

    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        if all_commented {
            if line.trim().is_empty() {
                out.push_str(line);
                continue;
            }
            let indent = line.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
            out.push_str(&line[..indent]);
            let rest = &line[indent..];
            let mut body = rest.strip_prefix(prefix).unwrap_or(rest);
            if let Some(stripped) = body.strip_prefix(' ') {
                body = stripped;
            }
            if !suffix.is_empty() {
                let rtrimmed = body.trim_end();
                if let Some(before) = rtrimmed.strip_suffix(suffix) {
                    body = before.strip_suffix(' ').unwrap_or(before);
                }
            }
            out.push_str(body);
        } else if line.trim().is_empty() {
            if single {
                out.push_str(line);
                out.push_str(prefix);
                out.push(' ');
                if !suffix.is_empty() {
                    out.push_str(suffix);
                }
            } else {
                out.push_str(line);
            }
        } else {
            out.push_str(&line[..min_indent]);
            out.push_str(prefix);
            out.push(' ');
            out.push_str(&line[min_indent..]);
            if !suffix.is_empty() {
                out.push(' ');
                out.push_str(suffix);
            }
        }
    }
    out
}

fn longest_common_prefix(items: &[String]) -> String {
    let Some(first) = items.first() else {
        return String::new();
    };
    let mut prefix_len = first.len();
    for s in &items[1..] {
        prefix_len = first
            .char_indices()
            .zip(s.chars())
            .take_while(|((_, a), b)| a == b)
            .last()
            .map(|((i, a), _)| i + a.len_utf8())
            .unwrap_or(0)
            .min(prefix_len);
    }
    first[..prefix_len].to_string()
}

fn word_left_pos(buf: &Buffer, pt: usize) -> usize {
    let mut pt = pt.min(buf.len());
    while pt > 0 {
        let prev = buf.prev_char_boundary(pt);
        if buf.char_at(prev).is_some_and(|c| c.is_alphanumeric()) {
            break;
        }
        pt = prev;
    }
    while pt > 0 {
        let prev = buf.prev_char_boundary(pt);
        if !buf.char_at(prev).is_some_and(|c| c.is_alphanumeric()) {
            break;
        }
        pt = prev;
    }
    pt
}

fn word_right_pos(buf: &Buffer, pt: usize) -> usize {
    let mut pt = pt.min(buf.len());
    while pt < buf.len() && !buf.char_at(pt).is_some_and(|c| c.is_alphanumeric()) {
        pt = buf.next_char_boundary(pt);
    }
    while pt < buf.len() && buf.char_at(pt).is_some_and(|c| c.is_alphanumeric()) {
        pt = buf.next_char_boundary(pt);
    }
    pt
}

fn str_prev_char(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    if idx == 0 {
        return 0;
    }
    idx -= 1;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn str_next_char(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    if idx >= s.len() {
        return s.len();
    }
    idx += 1;
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_comment_multiline_preserves_indent() {
        let src = "    let a = 1;\n        let b = 2;\n\n    let c = 3;";
        let commented = toggle_comment_block(src, "//", "");
        assert_eq!(
            commented,
            "    // let a = 1;\n    //     let b = 2;\n\n    // let c = 3;"
        );
        let uncommented = toggle_comment_block(&commented, "//", "");
        assert_eq!(uncommented, src);
    }

    #[test]
    fn toggle_comment_with_suffix() {
        let src = "  <p>hi</p>\n  <p>bye</p>";
        let commented = toggle_comment_block(src, "<!--", "-->");
        assert_eq!(commented, "  <!-- <p>hi</p> -->\n  <!-- <p>bye</p> -->");
        assert_eq!(toggle_comment_block(&commented, "<!--", "-->"), src);
    }

    #[test]
    fn resolve_write_target_handles_files_and_dirs() {
        let tmp = std::env::temp_dir();
        let tmp_str = tmp.to_string_lossy();

        // Directory + existing buffer filename joins them
        let joined = resolve_write_target(&tmp_str, Some("/a/b/notes.txt")).unwrap();
        assert_eq!(PathBuf::from(joined), tmp.join("notes.txt"));

        // Directory + unnamed buffer returns an error
        assert!(resolve_write_target(&tmp_str, None).is_err());

        // Non-directory path is returned unchanged
        let file = tmp.join("vmacs_nonexistent_test_file.txt");
        let file_str = file.to_string_lossy();
        assert_eq!(
            resolve_write_target(&file_str, Some("/a/b/notes.txt")).unwrap(),
            file_str
        );
    }

    #[test]
    fn word_motion_stops_at_punctuation() {
        let mut buf = Buffer::new(1, "t".into(), None);
        buf.text = "foo.bar(baz)  qux".to_string();

        // Forward word
        let p1 = word_right_pos(&buf, 0);
        assert_eq!(p1, 3); // after "foo"
        let p2 = word_right_pos(&buf, p1);
        assert_eq!(p2, 7); // after "bar"
        let p3 = word_right_pos(&buf, p2);
        assert_eq!(p3, 11); // after "baz"
        let p4 = word_right_pos(&buf, p3);
        assert_eq!(p4, 17); // after "qux"

        // Backward word
        let b1 = word_left_pos(&buf, buf.len());
        assert_eq!(b1, 14); // start of "qux"
        let b2 = word_left_pos(&buf, b1);
        assert_eq!(b2, 8); // start of "baz"
        let b3 = word_left_pos(&buf, b2);
        assert_eq!(b3, 4); // start of "bar"
        let b4 = word_left_pos(&buf, b3);
        assert_eq!(b4, 0); // start of "foo"
    }

    #[test]
    fn longest_common_prefix_handles_ascii_and_utf8() {
        assert_eq!(
            longest_common_prefix(&["src/editor.rs".into(), "src/display.rs".into()]),
            "src/"
        );
        assert_eq!(
            longest_common_prefix(&["café".into(), "cafè".into()]),
            "caf"
        );
        assert_eq!(
            longest_common_prefix(&["abc".into(), "xyz".into()]),
            ""
        );
        assert_eq!(longest_common_prefix(&["only".into()]), "only");
    }
}
