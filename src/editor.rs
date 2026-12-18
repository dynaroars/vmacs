use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::buffer::Buffer;
use crate::display::{
    Overlay, OverlayRow, Window, char_width, dndn, lncolumn, lnstart, render_completions,
    render_msgline, render_overlay, render_window, segstart, upup,
};
use crate::extensions::ai::AiAssistant;
use crate::extensions::clipboard;
use crate::extensions::doc::DocRunner;
use crate::extensions::hilite::{Lang, TabConfig};
use crate::extensions::recent;
use crate::extensions::todo::{self, EnterAction};
use crate::extensions::update::{self, Updater};
use crate::key::{Key, read_key, read_key_timeout};
use crate::term::Terminal;

pub struct Editor {
    pub(crate) term: Terminal,
    rows: usize,
    cols: usize,
    buffers: Vec<Buffer>,
    next_buf_id: usize,
    pub(crate) windows: Vec<Window>,
    pub(crate) cur_win: usize,
    last_buf_id: Option<usize>,
    scrap: String,
    last_was_kill: bool,
    goal_col: Option<usize>,
    recenter_state: u8,
    completions: Vec<String>,
    pub(crate) overlay: Option<Overlay>,
    msg: Option<String>,
    search_text: String,
    pub(crate) ai: AiAssistant,
    updater: Updater,
    pub(crate) doc: DocRunner,
    last_mtime_check: Instant,
    started_at: Instant,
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
            overlay: None,
            msg: None,
            search_text: String::new(),
            ai: AiAssistant::new(),
            updater: Updater::spawn(),
            doc: DocRunner::new(),
            last_mtime_check: Instant::now(),
            started_at: Instant::now(),
            done: false,
        };

        let mut initial_point = 0usize;
        let buf_id = if let Some(path) = initial_file {
            if let Some(id) = ed.load_buffer(path) {
                initial_point = ed.buf(id).saved_point;
                id
            } else {
                ed.create_buffer("*scratch*".to_string(), None)
            }
        } else {
            ed.create_buffer("*scratch*".to_string(), None)
        };

        let mut win = Window::new(buf_id, 0, 0, rows.saturating_sub(2), cols);
        if initial_point > 0 {
            win.point = initial_point;
            win.reframe = true;
        }
        ed.windows.push(win);
        Ok(ed)
    }

    pub fn run(&mut self) {
        let mut need_render = true;
        while !self.done {
            if need_render {
                self.render(None);
                need_render = false;
            }
            let timeout = if self.ai.is_active() || self.updater.is_active() || self.doc.is_active()
            {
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
                if self.ai.poll() {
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
        self.save_all_places();
    }

    fn save_all_places(&self) {
        for b in &self.buffers {
            if let Some(ref fname) = b.fname {
                let pt = self
                    .windows
                    .iter()
                    .find(|w| w.buf_id == b.id)
                    .map(|w| w.point)
                    .unwrap_or(b.saved_point);
                recent::save_place(fname, pt);
            }
        }
    }

    pub(crate) fn create_buffer(&mut self, name: String, fname: Option<String>) -> usize {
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

    pub(crate) fn find_buffer_id(&self, name: &str) -> Option<usize> {
        if let Some(id) = self
            .buffers
            .iter()
            .find(|b| b.fname.as_deref() == Some(name) || b.name == name)
            .map(|b| b.id)
        {
            return Some(id);
        }
        let target_canon = fs::canonicalize(name).ok()?;
        self.buffers
            .iter()
            .find(|b| {
                b.fname
                    .as_deref()
                    .and_then(|f| fs::canonicalize(f).ok())
                    .as_ref()
                    == Some(&target_canon)
            })
            .map(|b| b.id)
    }

    pub(crate) fn buf(&self, id: usize) -> &Buffer {
        self.buffers.iter().find(|b| b.id == id).unwrap()
    }

    pub(crate) fn buf_mut(&mut self, id: usize) -> &mut Buffer {
        self.buffers.iter_mut().find(|b| b.id == id).unwrap()
    }

    pub(crate) fn cur_buf_id(&self) -> usize {
        self.windows[self.cur_win].buf_id
    }

    pub(crate) fn set_msg(&mut self, s: impl Into<String>) {
        self.msg = Some(s.into());
    }

    pub(crate) fn render(&mut self, prompt_cursor: Option<(&str, usize)>) {
        let (rows, cols) = self.term.size();
        if rows != self.rows || cols != self.cols {
            self.apply_resize(rows, cols);
        }

        let mut out = String::with_capacity(rows * cols + 256);
        out.push_str("\x1b[?25l");

        for idx in 0..self.windows.len() {
            let buf_id = self.windows[idx].buf_id;
            let buf_idx = self.buffers.iter().position(|b| b.id == buf_id).unwrap();
            let buf = &self.buffers[buf_idx];
            let is_cur = idx == self.cur_win;
            let ghost = if is_cur {
                self.ai.ghost.as_deref()
            } else {
                None
            };
            render_window(
                &mut out,
                &mut self.windows[idx],
                buf,
                is_cur,
                cols,
                ghost,
                self.term.light_bg,
            );
        }

        if let Some(ref ov) = self.overlay {
            render_overlay(&mut out, rows, cols, ov);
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

    pub(crate) fn adjust_other_windows(&mut self, buf_id: usize, edit_pt: usize, delta: isize) {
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
            if key == Key::Esc && self.ai.ghost.is_some() {
                self.ai.clear();
                return;
            }
            self.ai.clear();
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
            Key::Ctrl(b'o') => self.open_line(),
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
                if let Some(m) = self.ai.next_alternative(&self.buffers, id, pt) {
                    self.set_msg(m);
                }
            }
            Key::Meta('p') => self.ai.prev_alternative(),
            Key::Meta('v') | Key::PageUp => self.page_up(),
            Key::Meta('w') => self.copy_cut(false),
            Key::Meta('x') => self.execute_extended_command(),
            Key::Meta(';') => self.toggle_comment(),
            Key::Meta('%') => self.query_replace(),
            Key::Meta('<') => self.top(),
            Key::Meta('>') => self.bottom(),
            Key::Enter => self.insert_newline(),
            Key::Tab => self.handle_tab(),
            Key::BackTab => self.handle_backtab(),
            Key::Paste(text) => self.insert_pasted(&text),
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
            Key::Char('g') | Key::Ctrl(b'g') => self.goto_line(),
            Key::Ctrl(b'c') | Key::Char('c') => {
                let id = self.cur_buf_id();
                if Lang::from_filename(self.buf(id).display_name()) == Lang::Markdown {
                    self.toggle_todo();
                } else {
                    self.doc_command();
                }
            }
            Key::Ctrl(b't') => self.toggle_todo(),
            Key::Char('t') => self.list_todos(),
            Key::Char('.') => self.insert_date(),
            Key::Ctrl(b'v') => self.doc_view(),
            Key::Ctrl(b'l') => self.doc_show_log(),
            Key::Esc => self.set_msg("Quit"),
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
            Key::Char('h') => self.mark_whole_buffer(),
            Key::Char('i') => self.insert_file_cmd(),
            Key::Char('k') => self.kill_buffer(),
            Key::Ctrl(b'r') => self.recent_files(),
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
        if let Some(input) = self.prompt_input("Goto line: ", "")
            && let Ok(line) = input.trim().parse::<usize>()
        {
            let id = self.cur_buf_id();
            if let Some(pt) = self.buf(id).line_to_point(line) {
                self.windows[self.cur_win].point = pt;
                self.set_msg(format!("Line {}", line));
            } else {
                self.set_msg(format!("Line {}, not found", line));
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
        self.ai.on_edit(&self.buffers, id, new_pt);
    }

    fn open_line(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let (_, delta) = self.buf_mut(id).insert_char(pt, '\n');
        self.windows[self.cur_win].mark = None;
        self.adjust_other_windows(id, pt, delta);
        self.ai.on_edit(&self.buffers, id, pt);
    }

    fn insert_newline(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let name = self.buf(id).display_name().to_string();
        let lang = Lang::from_filename(&name);
        let cfg = TabConfig::from_filename(&name);

        let (ls, smart) = {
            let b = self.buf(id);
            let ls = lnstart(b, pt);
            let smart = if matches!(lang, Lang::Markdown | Lang::Plain) {
                let le = match b.text[ls..].find('\n') {
                    Some(rel) => ls + rel,
                    None => b.len(),
                };
                todo::smart_enter(&b.text[ls..pt], &b.text[ls..le])
            } else {
                None
            };
            (ls, smart)
        };

        if let Some(EnterAction::ClearLine(len)) = smart {
            let delta = self.buf_mut(id).replace_range(ls, ls + len, "", pt);
            self.windows[self.cur_win].point = ls;
            self.windows[self.cur_win].mark = None;
            self.adjust_other_windows(id, ls, delta);
            self.ai.on_edit(&self.buffers, id, ls);
            return;
        }

        let to_insert = if let Some(EnterAction::Insert(s)) = smart {
            s
        } else {
            let b = self.buf(id);
            let before = &b.text[ls..pt];
            let base_indent: String = before
                .chars()
                .take_while(|&c| c == ' ' || c == '\t')
                .collect();
            let trimmed = before.trim_end();
            let extra = if matches!(trimmed.as_bytes().last(), Some(b'{' | b'[' | b'(' | b':')) {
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
        self.ai.on_edit(&self.buffers, id, new_pt);
    }

    fn handle_tab(&mut self) {
        if let Some(mark) = self.windows[self.cur_win].mark
            && mark != self.windows[self.cur_win].point
        {
            self.ai.clear();
            self.indent_region(true);
            return;
        }
        if let Some(ghost) = self.ai.ghost.take() {
            self.ai.clear();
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
        if let Some(mark) = self.windows[self.cur_win].mark
            && mark != self.windows[self.cur_win].point
        {
            self.indent_region(false);
            return;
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
            (
                block_start,
                block_end,
                toggle_comment_block(slice, prefix, suffix),
            )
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
                self.windows[self.cur_win].point =
                    b.clamp_boundary(shifted.clamp(block_start, new_end));
            }
        }
        self.adjust_other_windows(id, block_start, delta);
    }

    fn execute_extended_command(&mut self) {
        const COMMANDS: &[&str] = &[
            "goto-line",
            "insert-date",
            "list-buffers",
            "list-todos",
            "mark-whole-buffer",
            "query-replace",
            "recent-files",
            "toggle-todo",
            "version",
        ];
        let Some(cmd) = self.prompt_line("M-x ", "", None, |prefix| {
            COMMANDS
                .iter()
                .filter(|c| c.starts_with(prefix))
                .map(|c| (*c).to_string())
                .collect()
        }) else {
            self.set_msg("Quit");
            return;
        };
        match cmd.trim() {
            "goto-line" => self.goto_line(),
            "insert-date" => self.insert_date(),
            "list-buffers" => self.list_buffers(),
            "list-todos" => self.list_todos(),
            "mark-whole-buffer" => self.mark_whole_buffer(),
            "query-replace" => self.query_replace(),
            "recent-files" => self.recent_files(),
            "toggle-todo" => self.toggle_todo(),
            "version" => self.show_version(),
            other => self.set_msg(format!("Unknown command: {}", other)),
        }
    }

    fn insert_date(&mut self) {
        let stamp = format!("[{}]", todo::today_date());
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let (new_pt, delta) = self.buf_mut(id).insert_str(pt, &stamp, true);
        self.windows[self.cur_win].point = new_pt;
        self.windows[self.cur_win].mark = None;
        self.adjust_other_windows(id, pt, delta);
    }

    fn show_version(&mut self) {
        let total_bytes: usize = self.buffers.iter().map(|b| b.len()).sum();
        let theme = if self.term.light_bg { "light" } else { "dark" };
        let rss = rss_bytes()
            .map(|b| format!(" | {} RSS", format_bytes(b)))
            .unwrap_or_default();
        self.set_msg(format!(
            "{} {}/{} | {} buf ({}) {} win{} | {}x{} {} | up {}",
            update::version_string(),
            std::env::consts::OS,
            std::env::consts::ARCH,
            self.buffers.len(),
            format_bytes(total_bytes),
            self.windows.len(),
            rss,
            self.cols,
            self.rows,
            theme,
            format_uptime(self.started_at.elapsed().as_secs()),
        ));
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
        if self.windows[self.cur_win].mark == Some(pt) {
            self.windows[self.cur_win].mark = None;
            self.set_msg("Mark deactivated");
        } else {
            self.windows[self.cur_win].mark = Some(pt);
            self.set_msg("Mark set");
        }
    }

    fn mark_whole_buffer(&mut self) {
        let id = self.cur_buf_id();
        let end = self.buf(id).len();
        let w = &mut self.windows[self.cur_win];
        w.point = 0;
        w.mark = Some(end);
        w.reframe = true;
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
        clipboard::copy(&self.scrap);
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
        let text = clipboard::paste().unwrap_or_else(|| self.scrap.clone());
        if text.is_empty() {
            self.set_msg("Scrap is empty. Nothing to paste.");
            return;
        }
        self.insert_pasted(&text);
    }

    fn insert_pasted(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let (new_pt, delta) = self.buf_mut(id).insert_str(pt, text, true);
        let w = &mut self.windows[self.cur_win];
        w.point = new_pt;
        w.mark = None;
        if new_pt >= w.epage {
            w.reframe = true;
        }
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
        #[derive(Clone)]
        struct IsearchState {
            query: String,
            anchor: usize,
            point: usize,
            search_match: Option<(usize, usize)>,
            dir_forward: bool,
            status_prefix: &'static str,
        }

        let orig_pt = self.windows[self.cur_win].point;
        let mut state = IsearchState {
            query: String::new(),
            anchor: orig_pt,
            point: orig_pt,
            search_match: None,
            dir_forward: forward,
            status_prefix: "",
        };
        let mut history: Vec<IsearchState> = Vec::new();
        let mut last_good = state.clone();
        let mut last_good_hist_len = 0usize;

        loop {
            let dir_label = if state.dir_forward {
                "I-search: "
            } else {
                "I-search backward: "
            };
            let prompt = format!("{}{}{}", state.status_prefix, dir_label, state.query);
            let mut cursor_col = 0;
            for ch in prompt.chars() {
                cursor_col += char_width(ch, cursor_col, 8);
            }
            self.render(Some((&prompt, cursor_col)));

            let Some(k) = read_key(&self.term) else {
                self.windows[self.cur_win].search_match = None;
                return;
            };

            match k {
                Key::Esc | Key::Enter => {
                    if !state.query.is_empty() {
                        self.search_text = state.query;
                    }
                    self.windows[self.cur_win].search_match = None;
                    return;
                }
                Key::Ctrl(b'g') => {
                    if state.status_prefix == "Failing " {
                        state = last_good.clone();
                        history.truncate(last_good_hist_len);
                        let w = &mut self.windows[self.cur_win];
                        w.point = state.point;
                        w.search_match = state.search_match;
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
                    if state.query.is_empty() && self.search_text.is_empty() {
                        state.dir_forward = next_fwd;
                        state.status_prefix = "";
                        continue;
                    }
                    history.push(state.clone());
                    let wrap = state.status_prefix == "Failing " && state.dir_forward == next_fwd;
                    state.dir_forward = next_fwd;
                    if state.query.is_empty() {
                        state.query = self.search_text.clone();
                    }
                    let id = self.cur_buf_id();
                    let cur_match = state.search_match;
                    let found = if state.dir_forward {
                        let start = if wrap {
                            0
                        } else if let Some((s, _)) = cur_match {
                            self.buf(id).next_char_boundary(s)
                        } else {
                            state.point
                        };
                        self.buf(id).search_forward(start, &state.query)
                    } else {
                        let limit = if wrap {
                            self.buf(id).len()
                        } else if let Some((_, e)) = cur_match {
                            self.buf(id).prev_char_boundary(e)
                        } else {
                            state.point
                        };
                        self.buf(id).search_backward(limit, &state.query)
                    };
                    if let Some((s, e)) = found {
                        let pt = if state.dir_forward { e } else { s };
                        state.anchor = s;
                        state.point = pt;
                        state.search_match = Some((s, e));
                        state.status_prefix = if wrap { "Wrapped " } else { "" };
                        last_good = state.clone();
                        last_good_hist_len = history.len();
                    } else {
                        state.search_match = None;
                        state.status_prefix = "Failing ";
                    }
                    let w = &mut self.windows[self.cur_win];
                    w.point = state.point;
                    w.search_match = state.search_match;
                }
                Key::Backspace => {
                    if let Some(prev) = history.pop() {
                        state = prev;
                        let w = &mut self.windows[self.cur_win];
                        w.point = state.point;
                        w.search_match = state.search_match;
                        if state.status_prefix != "Failing " {
                            last_good = state.clone();
                            last_good_hist_len = history.len();
                        }
                    }
                }
                Key::Ctrl(b'w') => {
                    let id = self.cur_buf_id();
                    let yank_start = state.search_match.map(|(_, e)| e).unwrap_or(state.point);
                    let word = isearch_yank_word(self.buf(id), yank_start);
                    if !word.is_empty() {
                        history.push(state.clone());
                        if !state.query.chars().any(|c| c.is_uppercase()) {
                            state.query.push_str(&word.to_lowercase());
                        } else {
                            state.query.push_str(&word);
                        }
                        self.update_isearch(
                            state.anchor,
                            &state.query,
                            state.dir_forward,
                            &mut state.status_prefix,
                        );
                        state.point = self.windows[self.cur_win].point;
                        state.search_match = self.windows[self.cur_win].search_match;
                        if state.status_prefix != "Failing " {
                            last_good = state.clone();
                            last_good_hist_len = history.len();
                        }
                    }
                }
                Key::Ctrl(b'y') => {
                    let clip = clipboard::paste().unwrap_or_else(|| self.scrap.clone());
                    let first_line = clip.split('\n').next().unwrap_or("");
                    if !first_line.is_empty() {
                        history.push(state.clone());
                        state.query.push_str(first_line);
                        self.update_isearch(
                            state.anchor,
                            &state.query,
                            state.dir_forward,
                            &mut state.status_prefix,
                        );
                        state.point = self.windows[self.cur_win].point;
                        state.search_match = self.windows[self.cur_win].search_match;
                        if state.status_prefix != "Failing " {
                            last_good = state.clone();
                            last_good_hist_len = history.len();
                        }
                    }
                }
                Key::Paste(text) => {
                    let first_line = text.split('\n').next().unwrap_or("");
                    if !first_line.is_empty() {
                        history.push(state.clone());
                        state.query.push_str(first_line);
                        self.update_isearch(
                            state.anchor,
                            &state.query,
                            state.dir_forward,
                            &mut state.status_prefix,
                        );
                        state.point = self.windows[self.cur_win].point;
                        state.search_match = self.windows[self.cur_win].search_match;
                        if state.status_prefix != "Failing " {
                            last_good = state.clone();
                            last_good_hist_len = history.len();
                        }
                    }
                }
                Key::Char(ch) => {
                    history.push(state.clone());
                    state.query.push(ch);
                    self.update_isearch(
                        state.anchor,
                        &state.query,
                        state.dir_forward,
                        &mut state.status_prefix,
                    );
                    state.point = self.windows[self.cur_win].point;
                    state.search_match = self.windows[self.cur_win].search_match;
                    if state.status_prefix != "Failing " {
                        last_good = state.clone();
                        last_good_hist_len = history.len();
                    }
                }
                Key::Resize => self.resize(),
                Key::Timeout | Key::Unknown => {}
                other => {
                    // Emacs behavior: any movement/editing key exits I-search at the
                    // current match and immediately executes that key.
                    if !state.query.is_empty() {
                        self.search_text = state.query;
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
        let qprompt = format!("Replace {} with {}? (y/n/!/./q) ", from, to);

        while let Some((m, end)) = self.buf(id).search_forward(pos, &from) {
            if end_limit.is_some_and(|lim| end > lim) {
                break;
            }
            self.windows[self.cur_win].point = m;
            self.windows[self.cur_win].search_match = Some((m, end));

            let mut stop_after = false;
            let do_replace = if replace_all {
                true
            } else {
                let mut cursor_col = 0;
                for ch in qprompt.chars() {
                    cursor_col += char_width(ch, cursor_col, 8);
                }
                self.render(Some((&qprompt, cursor_col)));
                match read_key(&self.term) {
                    Some(Key::Char('y' | 'Y' | ' ')) => true,
                    Some(Key::Char('.')) => {
                        stop_after = true;
                        true
                    }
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
                if stop_after {
                    break;
                }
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

    pub(crate) fn switch_window_buffer(&mut self, new_buf_id: usize) {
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
            if let Some(ref f) = ob.fname {
                recent::save_place(f, old_pt);
            }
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
        w.reframe = page == 0 && pt > 0;
    }

    pub(crate) fn open_file(&mut self, path: &str) -> bool {
        let id = if let Some(id) = self.find_buffer_id(path) {
            recent::record(path);
            id
        } else if let Some(id) = self.load_buffer(path) {
            id
        } else {
            return false;
        };
        self.switch_window_buffer(id);
        true
    }

    fn load_buffer(&mut self, path: &str) -> Option<usize> {
        let id = self.create_buffer(path.to_string(), Some(path.to_string()));
        match self.buf_mut(id).load_file(path) {
            Ok(n) => {
                recent::record(path);
                if let Some(pt) = recent::load_place(path) {
                    let clamped = self.buf(id).clamp_boundary(pt);
                    self.buf_mut(id).saved_point = clamped;
                }
                self.set_msg(format!("File \"{}\" {} bytes read.", path, n));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.set_msg(format!("New file {path}"));
            }
            Err(e) => {
                self.buffers.retain(|b| b.id != id);
                self.set_msg(format!("Failed to read {path}: {e}"));
                return None;
            }
        }
        Some(id)
    }

    fn find_file(&mut self) {
        let Some(path) = self.prompt_filename("Find file: ") else {
            return;
        };
        self.open_file(&path);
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
        if !same_file && let Some(existing) = self.find_buffer_id(&path) {
            self.switch_window_buffer(existing);
            return;
        }
        if self.reload_buffer(id, &path) {
            let b = self.buf_mut(id);
            b.name = path.clone();
            b.fname = Some(path.clone());
            recent::record(&path);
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
        match fs::read_to_string(&path) {
            Ok(content) => {
                let n = content.len();
                let id = self.cur_buf_id();
                let pt = self.windows[self.cur_win].point;
                let (new_pt, delta) = self.buf_mut(id).insert_str(pt, &content, true);
                self.windows[self.cur_win].mark = Some(new_pt);
                self.adjust_other_windows(id, pt, delta);
                self.set_msg(format!("File \"{}\" {} bytes read.", path, n));
            }
            Err(e) => self.set_msg(format!("Failed to read {path}: {e}")),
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

    pub(crate) fn save_buffer_with_conflict_check(&mut self, id: usize, path: &str) -> bool {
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
                recent::record(path);
                if let Some(wmsg) = self.on_doc_saved(id, path) {
                    self.set_msg(wmsg);
                    return true;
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
                recent::record(&path);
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
            .or_else(|| self.buffers.iter().find(|b| b.id != cur_id).map(|b| b.id))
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

    pub(crate) fn overlay_isearch(&mut self, selected: &mut usize, forward: bool) -> Option<Key> {
        let orig_selected = *selected;
        let mut query = String::new();
        let mut dir_forward = forward;
        let mut failing = false;
        let mut wrapped = false;

        loop {
            if let Some(ov) = self.overlay.as_mut() {
                ov.selected = *selected;
            }
            let prefix = if failing {
                "Failing "
            } else if wrapped {
                "Wrapped "
            } else {
                ""
            };
            let dir = if dir_forward {
                "I-search"
            } else {
                "I-search backward"
            };
            let prompt = format!("{prefix}{dir}: {query}");
            self.render(Some((&prompt, prompt.len())));

            let k = read_key(&self.term)?;
            match k {
                Key::Ctrl(b's') | Key::Ctrl(b'r') => {
                    dir_forward = matches!(k, Key::Ctrl(b's'));
                    let step = if query.is_empty() && !self.search_text.is_empty() {
                        query = self.search_text.clone();
                        false
                    } else {
                        true
                    };
                    if let Some(ov) = self.overlay.as_ref() {
                        match overlay_find_row(&ov.rows, &query, *selected, dir_forward, step) {
                            Some((idx, w)) => {
                                *selected = idx;
                                failing = false;
                                wrapped = w;
                            }
                            None => {
                                failing = true;
                                wrapped = false;
                            }
                        }
                    }
                }
                Key::Char(ch) => {
                    query.push(ch);
                    if let Some(ov) = self.overlay.as_ref() {
                        match overlay_find_row(&ov.rows, &query, *selected, dir_forward, false) {
                            Some((idx, w)) => {
                                *selected = idx;
                                failing = false;
                                wrapped = w;
                            }
                            None => {
                                failing = true;
                                wrapped = false;
                            }
                        }
                    }
                }
                Key::Paste(text) => {
                    let first_line = text.split('\n').next().unwrap_or("");
                    if !first_line.is_empty() {
                        query.push_str(first_line);
                        if let Some(ov) = self.overlay.as_ref() {
                            match overlay_find_row(&ov.rows, &query, *selected, dir_forward, false)
                            {
                                Some((idx, w)) => {
                                    *selected = idx;
                                    failing = false;
                                    wrapped = w;
                                }
                                None => {
                                    failing = true;
                                    wrapped = false;
                                }
                            }
                        }
                    }
                }
                Key::Backspace => {
                    query.pop();
                    if query.is_empty() {
                        *selected = orig_selected;
                        failing = false;
                        wrapped = false;
                    } else if let Some(ov) = self.overlay.as_ref() {
                        match overlay_find_row(&ov.rows, &query, orig_selected, dir_forward, false)
                        {
                            Some((idx, w)) => {
                                *selected = idx;
                                failing = false;
                                wrapped = w;
                            }
                            None => {
                                failing = true;
                                wrapped = false;
                            }
                        }
                    }
                }
                Key::Ctrl(b'g') | Key::Esc => {
                    *selected = orig_selected;
                    if let Some(ov) = self.overlay.as_mut() {
                        ov.selected = *selected;
                    }
                    return None;
                }
                Key::Enter => {
                    if !query.is_empty() {
                        self.search_text = query;
                    }
                    return None;
                }
                Key::Resize => self.resize(),
                Key::Timeout | Key::Unknown => {}
                other => {
                    if !query.is_empty() {
                        self.search_text = query;
                    }
                    return Some(other);
                }
            }
        }
    }

    fn list_buffers(&mut self) {
        let cur_id = self.cur_buf_id();
        let mut selected = self
            .buffers
            .iter()
            .position(|b| b.id == cur_id)
            .unwrap_or(0);
        let mut pending_key: Option<Key> = None;

        loop {
            if self.buffers.is_empty() {
                break;
            }
            selected = selected.min(self.buffers.len() - 1);
            let cur_id = self.cur_buf_id();
            let rows = self
                .buffers
                .iter()
                .map(|b| OverlayRow {
                    left: format!(
                        " {}{}  {}",
                        if b.id == cur_id { '.' } else { ' ' },
                        if b.modified { '*' } else { ' ' },
                        b.display_name()
                    ),
                    right: format!("{} B ", b.len()),
                    dim: false,
                })
                .collect();
            self.overlay = Some(Overlay {
                header: format!(
                    " *Buffer List* ({}) — RET: switch  k: kill  q: quit ",
                    self.buffers.len()
                ),
                rows,
                selected,
            });
            let prompt = "Buffer list: C-n/C-p move, C-s/C-r search, RET switch, k kill, q quit";
            self.render(Some((prompt, prompt.len())));

            let Some(k) = pending_key.take().or_else(|| read_key(&self.term)) else {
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
                Key::Ctrl(b's') => {
                    pending_key = self.overlay_isearch(&mut selected, true);
                }
                Key::Ctrl(b'r') => {
                    pending_key = self.overlay_isearch(&mut selected, false);
                }
                Key::Enter => {
                    let target_id = self.buffers[selected].id;
                    self.overlay = None;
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
        self.overlay = None;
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
        if let Some(ref fname) = self.buf(kill_id).fname {
            let pt = self
                .windows
                .iter()
                .find(|w| w.buf_id == kill_id)
                .map(|w| w.point)
                .unwrap_or_else(|| self.buf(kill_id).saved_point);
            recent::save_place(fname, pt);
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
        if self.buffers.iter().any(|b| b.modified)
            && !self.prompt_yesno("Modified buffers exist; really exit (y/n) ?")
        {
            return;
        }
        self.done = true;
    }

    // --- Windows ---

    pub(crate) fn split_window_below(&mut self) {
        let cur = &self.windows[self.cur_win];
        if cur.rows < 3 {
            self.set_msg(format!("Cannot split a {} line window", cur.rows));
            return;
        }
        let mid = (cur.rel_top + cur.rel_bottom) * 0.5;
        let mut new_w = Window::new(cur.buf_id, 0, cur.left, 0, cur.cols);
        new_w.rel_top = mid;
        new_w.rel_bottom = cur.rel_bottom;
        new_w.rel_left = cur.rel_left;
        new_w.rel_right = cur.rel_right;
        new_w.point = cur.point;
        new_w.page = cur.page;
        new_w.mark = cur.mark;
        self.windows[self.cur_win].rel_bottom = mid;
        self.windows.insert(self.cur_win + 1, new_w);
        relayout_windows(&mut self.windows, &mut self.cur_win, self.rows, self.cols);
    }

    fn split_window_right(&mut self) {
        let cur = &self.windows[self.cur_win];
        if cur.cols < 7 {
            self.set_msg(format!("Cannot split a {} column window", cur.cols));
            return;
        }
        let mid = (cur.rel_left + cur.rel_right) * 0.5;
        let mut new_w = Window::new(cur.buf_id, cur.top, 0, cur.rows, 0);
        new_w.rel_top = cur.rel_top;
        new_w.rel_bottom = cur.rel_bottom;
        new_w.rel_left = mid;
        new_w.rel_right = cur.rel_right;
        new_w.point = cur.point;
        new_w.page = cur.page;
        new_w.mark = cur.mark;
        new_w.reframe = true;
        self.windows[self.cur_win].rel_right = mid;
        self.windows[self.cur_win].reframe = true;
        self.windows.insert(self.cur_win + 1, new_w);
        relayout_windows(&mut self.windows, &mut self.cur_win, self.rows, self.cols);
    }

    fn delete_window(&mut self) {
        if self.windows.len() == 1 {
            self.set_msg("Attempt to delete sole ordinary window");
            return;
        }
        let dead = self.windows.remove(self.cur_win);
        if self.cur_win >= self.windows.len() {
            self.cur_win = self.windows.len() - 1;
        }
        if !merge_dead_window(&mut self.windows, &dead) {
            self.collapse_to_current_window();
            return;
        }
        relayout_windows(&mut self.windows, &mut self.cur_win, self.rows, self.cols);
    }

    fn next_window(&mut self) {
        self.cur_win = (self.cur_win + 1) % self.windows.len();
    }

    fn collapse_to_current_window(&mut self) {
        collapse_to_window(&mut self.windows, &mut self.cur_win, self.rows, self.cols);
    }

    fn delete_other_windows(&mut self) {
        if self.windows.len() == 1 {
            self.set_msg("Only 1 window");
            return;
        }
        self.collapse_to_current_window();
    }

    fn apply_resize(&mut self, rows: usize, cols: usize) {
        self.rows = rows;
        self.cols = cols;
        relayout_windows(&mut self.windows, &mut self.cur_win, rows, cols);
    }

    pub(crate) fn resize(&mut self) {
        let (rows, cols) = self.term.size();
        self.apply_resize(rows, cols);
    }

    // --- Prompts & Completion ---

    fn prompt_yesno(&mut self, prompt: &str) -> bool {
        let line = format!("{} n", prompt);
        let cursor_col = prompt.len() + 1;
        self.render(Some((&line, cursor_col)));
        matches!(read_key(&self.term), Some(Key::Char('y' | 'Y')))
    }

    pub(crate) fn prompt_line<F>(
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
                    let clip = clipboard::paste().unwrap_or_else(|| self.scrap.clone());
                    let first_line = clip.split('\n').next().unwrap_or("");
                    if !first_line.is_empty() {
                        buf.insert_str(cursor, first_line);
                        cursor += first_line.len();
                        edited = true;
                    }
                }
                Key::Paste(text) => {
                    let first_line = text.split('\n').next().unwrap_or("");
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
                Key::Resize => self.resize(),
                _ => {}
            }
            if edited && !self.completions.is_empty() {
                self.completions = complete(&buf);
            }
        }
    }

    pub(crate) fn prompt_input(&mut self, prompt: &str, initial: &str) -> Option<String> {
        self.prompt_line(prompt, initial, None, |_| Vec::new())
    }

    fn prompt_filename(&mut self, prompt: &str) -> Option<String> {
        let initial = dir_prefix(self.buf(self.cur_buf_id()).fname.as_deref());
        self.prompt_filename_with_initial(prompt, &initial)
    }

    fn prompt_filename_with_initial(&mut self, prompt: &str, initial: &str) -> Option<String> {
        self.prompt_line(prompt, initial, None, |prefix| {
            complete_path(&expand_tilde(prefix))
        })
        .map(|s| expand_tilde(&s))
    }
}

const REL_EPS: f64 = 1e-9;

fn rel_eq(a: f64, b: f64) -> bool {
    (a - b).abs() < REL_EPS
}

fn merge_dead_window(windows: &mut [Window], dead: &Window) -> bool {
    let dead_h = dead.rel_bottom - dead.rel_top;
    let dead_w = dead.rel_right - dead.rel_left;

    // 0: left neighbors, 1: right neighbors, 2: top neighbors, 3: bottom neighbors
    let mut sides: [Vec<usize>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    let mut spans = [0.0f64; 4];

    for (i, w) in windows.iter().enumerate() {
        let in_v = w.rel_top >= dead.rel_top - REL_EPS && w.rel_bottom <= dead.rel_bottom + REL_EPS;
        let in_h = w.rel_left >= dead.rel_left - REL_EPS && w.rel_right <= dead.rel_right + REL_EPS;
        if in_v && rel_eq(w.rel_right, dead.rel_left) {
            sides[0].push(i);
            spans[0] += w.rel_bottom - w.rel_top;
        } else if in_v && rel_eq(w.rel_left, dead.rel_right) {
            sides[1].push(i);
            spans[1] += w.rel_bottom - w.rel_top;
        } else if in_h && rel_eq(w.rel_bottom, dead.rel_top) {
            sides[2].push(i);
            spans[2] += w.rel_right - w.rel_left;
        } else if in_h && rel_eq(w.rel_top, dead.rel_bottom) {
            sides[3].push(i);
            spans[3] += w.rel_right - w.rel_left;
        }
    }

    let targets = [dead_h, dead_h, dead_w, dead_w];
    // Prefer an exact single-window neighbor before expanding a multi-window group.
    let chosen = (0..4)
        .find(|&s| sides[s].len() == 1 && rel_eq(spans[s], targets[s]))
        .or_else(|| (0..4).find(|&s| !sides[s].is_empty() && rel_eq(spans[s], targets[s])));

    let Some(side) = chosen else {
        return false;
    };
    for &i in &sides[side] {
        let w = &mut windows[i];
        match side {
            0 => w.rel_right = dead.rel_right,
            1 => w.rel_left = dead.rel_left,
            2 => w.rel_bottom = dead.rel_bottom,
            _ => w.rel_top = dead.rel_top,
        }
        w.reframe = true;
    }
    true
}

fn collapse_to_window(windows: &mut Vec<Window>, cur_win: &mut usize, rows: usize, cols: usize) {
    let mut w = windows.remove(*cur_win);
    w.rel_top = 0.0;
    w.rel_bottom = 1.0;
    w.rel_left = 0.0;
    w.rel_right = 1.0;
    w.top = 0;
    w.left = 0;
    w.rows = rows.saturating_sub(2);
    w.cols = cols;
    w.reframe = true;
    windows.clear();
    windows.push(w);
    *cur_win = 0;
}

fn relayout_windows(windows: &mut Vec<Window>, cur_win: &mut usize, rows: usize, cols: usize) {
    let usable_rows = rows.saturating_sub(1);
    let total_cols = cols + 1;
    let min_rows = 1usize;
    let min_cols = if cols >= 2 { 2usize } else { 1usize };

    loop {
        if windows.len() <= 1 {
            if let Some(w) = windows.first_mut() {
                w.rel_top = 0.0;
                w.rel_bottom = 1.0;
                w.rel_left = 0.0;
                w.rel_right = 1.0;
                w.top = 0;
                w.left = 0;
                w.rows = rows.saturating_sub(2);
                w.cols = cols;
                w.reframe = true;
            }
            *cur_win = 0;
            return;
        }

        let mut layout = Vec::with_capacity(windows.len());
        let mut too_small_other: Option<usize> = None;
        let mut cur_too_small = false;

        for (idx, w) in windows.iter().enumerate() {
            let top = (w.rel_top * usable_rows as f64)
                .round()
                .min(usable_rows as f64) as usize;
            let bottom = (w.rel_bottom * usable_rows as f64)
                .round()
                .min(usable_rows as f64) as usize;
            let left = (w.rel_left * total_cols as f64)
                .round()
                .min(total_cols as f64) as usize;
            let right = (w.rel_right * total_cols as f64)
                .round()
                .min(total_cols as f64) as usize;

            let win_rows = bottom.saturating_sub(top + 1);
            let win_cols = right.saturating_sub(left + 1);
            if bottom <= top + min_rows || right <= left + min_cols {
                if idx == *cur_win {
                    cur_too_small = true;
                } else if too_small_other.is_none() {
                    too_small_other = Some(idx);
                }
            }
            layout.push((top, left, win_rows, win_cols));
        }

        if too_small_other.is_none() && !cur_too_small {
            for (w, (top, left, win_rows, win_cols)) in windows.iter_mut().zip(layout) {
                w.top = top;
                w.left = left;
                w.rows = win_rows;
                w.cols = win_cols;
            }
            return;
        }

        // Terminal is too small to fit all splits: drop a non-current window and retry.
        let drop_idx = too_small_other.unwrap_or_else(|| {
            if *cur_win + 1 < windows.len() {
                *cur_win + 1
            } else {
                *cur_win - 1
            }
        });
        let dead = windows.remove(drop_idx);
        if drop_idx < *cur_win {
            *cur_win -= 1;
        }
        if !merge_dead_window(windows, &dead) {
            collapse_to_window(windows, cur_win, rows, cols);
            return;
        }
    }
}

fn rss_bytes() -> Option<usize> {
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) } != 0 || ru.ru_maxrss <= 0 {
        return None;
    }
    let raw = ru.ru_maxrss as usize;
    // macOS reports ru_maxrss in bytes; Linux reports kilobytes.
    Some(if cfg!(target_os = "macos") {
        raw
    } else {
        raw * 1024
    })
}

fn format_bytes(n: usize) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1}MB", n as f64 / (1024.0 * 1024.0))
    } else if n >= 1024 {
        format!("{:.1}KB", n as f64 / 1024.0)
    } else {
        format!("{}B", n)
    }
}

fn format_uptime(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}h{:02}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m{:02}s", secs / 60, secs % 60)
    } else {
        format!("{}s", secs)
    }
}

fn dir_prefix(fname: Option<&str>) -> String {
    let Some(parent) = fname.and_then(|f| Path::new(f).parent()) else {
        return String::new();
    };
    let s = parent.to_string_lossy();
    if s.is_empty() || s == "." {
        String::new()
    } else if s.ends_with('/') {
        s.into_owned()
    } else {
        format!("{}/", s)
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
    if let Some(rest) = path.strip_prefix('~')
        && (rest.is_empty() || rest.starts_with('/'))
        && let Ok(home) = std::env::var("HOME")
    {
        return format!("{}{}", home, rest);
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
    let mut out =
        String::with_capacity(slice.len() + lines.len() * (prefix.len() + suffix.len() + 2));

    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        if all_commented {
            if line.trim().is_empty() {
                out.push_str(line);
                continue;
            }
            let indent = line
                .bytes()
                .take_while(|&b| b == b' ' || b == b'\t')
                .count();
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

fn isearch_yank_word(buf: &Buffer, pt: usize) -> String {
    let pt = pt.min(buf.len());
    let line_end = buf.text[pt..]
        .find('\n')
        .map(|rel| pt + rel)
        .unwrap_or(buf.len());
    let end = word_right_pos(buf, pt).min(line_end);
    buf.text[pt..end].to_string()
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

fn overlay_find_row(
    rows: &[OverlayRow],
    query: &str,
    start: usize,
    forward: bool,
    step: bool,
) -> Option<(usize, bool)> {
    let n = rows.len();
    if n == 0 {
        return None;
    }
    let start = start.min(n - 1);
    if query.is_empty() {
        return Some((start, false));
    }
    let case_sensitive = query.chars().any(|c| c.is_uppercase());
    let q_lower = if case_sensitive {
        String::new()
    } else {
        query.to_lowercase()
    };
    let matches = |i: usize| -> bool {
        if case_sensitive {
            rows[i].left.contains(query)
        } else {
            rows[i].left.to_lowercase().contains(&q_lower)
        }
    };

    if forward {
        let first_start = if step { start + 1 } else { start };
        for i in first_start..n {
            if matches(i) {
                return Some((i, false));
            }
        }
        let wrap_end = if step { start + 1 } else { start };
        for i in 0..wrap_end.min(n) {
            if matches(i) {
                return Some((i, true));
            }
        }
    } else {
        let first_end = if step { start } else { start + 1 };
        for i in (0..first_end).rev() {
            if matches(i) {
                return Some((i, false));
            }
        }
        let wrap_start = if step { start } else { start + 1 };
        for i in (wrap_start..n).rev() {
            if matches(i) {
                return Some((i, true));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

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
        assert_eq!(longest_common_prefix(&["abc".into(), "xyz".into()]), "");
        assert_eq!(longest_common_prefix(&["only".into()]), "only");
    }

    #[test]
    fn dir_prefix_extracts_parent_directory() {
        assert_eq!(dir_prefix(None), "");
        assert_eq!(dir_prefix(Some("")), "");
        assert_eq!(dir_prefix(Some("editor.rs")), "");
        assert_eq!(dir_prefix(Some("./editor.rs")), "");
        assert_eq!(dir_prefix(Some("src/editor.rs")), "src/");
        assert_eq!(dir_prefix(Some("a/b/c.txt")), "a/b/");
        assert_eq!(dir_prefix(Some("../editor.rs")), "../");
        assert_eq!(dir_prefix(Some("/editor.rs")), "/");
        assert_eq!(dir_prefix(Some("/home/user/editor.rs")), "/home/user/");
    }

    #[test]
    fn isearch_yank_word_stays_on_current_line() {
        let mut buf = Buffer::new(1, "t".into(), None);
        buf.text = "foo_bar baz\nnext_line".to_string();

        assert_eq!(isearch_yank_word(&buf, 0), "foo");
        assert_eq!(isearch_yank_word(&buf, 3), "_bar");
        assert_eq!(isearch_yank_word(&buf, 7), " baz");
        // At end of line, does not cross newline into next_line
        assert_eq!(isearch_yank_word(&buf, 11), "");
    }

    #[test]
    fn overlay_find_row_forward_backward_wrap_and_smart_case() {
        let rows: Vec<OverlayRow> = [
            "  ~/src/main.rs",
            "  ~/src/Editor.rs",
            "  ~/README.md",
            "  ~/src/editor_test.rs",
        ]
        .iter()
        .map(|s| OverlayRow::plain((*s).into()))
        .collect();

        // Smart case: lowercase matches Editor.rs and editor_test.rs
        assert_eq!(
            overlay_find_row(&rows, "editor", 0, true, false),
            Some((1, false))
        );
        assert_eq!(
            overlay_find_row(&rows, "editor", 1, true, false),
            Some((1, false))
        );
        assert_eq!(
            overlay_find_row(&rows, "editor", 1, true, true),
            Some((3, false))
        );
        assert_eq!(
            overlay_find_row(&rows, "editor", 3, true, true),
            Some((1, true))
        );

        // Uppercase enables case-sensitive match
        assert_eq!(
            overlay_find_row(&rows, "Editor", 0, true, false),
            Some((1, false))
        );
        assert_eq!(
            overlay_find_row(&rows, "Editor", 1, true, true),
            Some((1, true))
        );

        // Backward search and wrap
        assert_eq!(
            overlay_find_row(&rows, "editor", 3, false, false),
            Some((3, false))
        );
        assert_eq!(
            overlay_find_row(&rows, "editor", 3, false, true),
            Some((1, false))
        );
        assert_eq!(
            overlay_find_row(&rows, "editor", 1, false, true),
            Some((3, true))
        );

        // Missing query returns None
        assert_eq!(overlay_find_row(&rows, "nonexistent", 0, true, false), None);
    }

    fn split_below_vec(windows: &mut Vec<Window>, cur_win: &mut usize, rows: usize, cols: usize) {
        let cur = &windows[*cur_win];
        let mid = (cur.rel_top + cur.rel_bottom) * 0.5;
        let mut new_w = Window::new(cur.buf_id + 10, 0, cur.left, 0, cur.cols);
        new_w.rel_top = mid;
        new_w.rel_bottom = cur.rel_bottom;
        new_w.rel_left = cur.rel_left;
        new_w.rel_right = cur.rel_right;
        windows[*cur_win].rel_bottom = mid;
        windows.insert(*cur_win + 1, new_w);
        relayout_windows(windows, cur_win, rows, cols);
    }

    fn split_right_vec(windows: &mut Vec<Window>, cur_win: &mut usize, rows: usize, cols: usize) {
        let cur = &windows[*cur_win];
        let mid = (cur.rel_left + cur.rel_right) * 0.5;
        let mut new_w = Window::new(cur.buf_id + 10, cur.top, 0, cur.rows, 0);
        new_w.rel_top = cur.rel_top;
        new_w.rel_bottom = cur.rel_bottom;
        new_w.rel_left = mid;
        new_w.rel_right = cur.rel_right;
        windows[*cur_win].rel_right = mid;
        windows.insert(*cur_win + 1, new_w);
        relayout_windows(windows, cur_win, rows, cols);
    }

    fn assert_valid_tiling(windows: &[Window], rows: usize, cols: usize) {
        let h = rows.saturating_sub(1);
        let w = cols + 1;
        let mut grid = vec![0usize; h * w];
        for win in windows {
            assert!(win.rows >= 1, "window rows too small: {}", win.rows);
            assert!(win.cols >= 1, "window cols too small: {}", win.cols);
            let y1 = win.top + win.rows + 1;
            let x1 = win.left + win.cols + 1;
            assert!(y1 <= h, "window overflows rows: {} > {}", y1, h);
            assert!(x1 <= w, "window overflows cols: {} > {}", x1, w);
            for y in win.top..y1 {
                for x in win.left..x1 {
                    grid[y * w + x] += 1;
                }
            }
        }
        assert!(
            grid.iter().all(|&c| c == 1),
            "windows do not form an exact tiling of {}x{}",
            rows,
            cols
        );
    }

    #[test]
    fn resize_preserves_horizontal_and_vertical_splits_without_drift() {
        let mut windows = vec![Window::new(1, 0, 0, 22, 80)];
        let mut cur_win = 0;

        split_right_vec(&mut windows, &mut cur_win, 24, 80);
        assert_eq!(windows.len(), 2);
        assert_valid_tiling(&windows, 24, 80);

        // Repeated 1-col resizes (simulating terminal border drag) must not drift
        for cols in 81..=160 {
            relayout_windows(&mut windows, &mut cur_win, 40, cols);
            assert_eq!(windows.len(), 2);
            assert_valid_tiling(&windows, 40, cols);
        }
        assert_eq!(windows[0].cols, 80);
        assert_eq!(windows[1].cols, 79);

        // Shrink back down to 80x24
        for cols in (80..160).rev() {
            relayout_windows(&mut windows, &mut cur_win, 24, cols);
            assert_eq!(windows.len(), 2);
            assert_valid_tiling(&windows, 24, cols);
        }
        assert_eq!(windows[0].cols, 40);
        assert_eq!(windows[1].cols, 39);
    }

    #[test]
    fn resize_preserves_nested_t_split_and_handles_t_delete() {
        let mut windows = vec![Window::new(1, 0, 0, 38, 120)];
        let mut cur_win = 0;

        // Top + bottom, then split top into left + right
        split_below_vec(&mut windows, &mut cur_win, 40, 120);
        split_right_vec(&mut windows, &mut cur_win, 40, 120);
        assert_eq!(windows.len(), 3);
        assert_valid_tiling(&windows, 40, 120);

        // Resize across several terminal sizes
        for &(r, c) in &[(20, 60), (50, 180), (15, 45), (30, 100)] {
            relayout_windows(&mut windows, &mut cur_win, r, c);
            assert_eq!(windows.len(), 3);
            assert_valid_tiling(&windows, r, c);
        }

        // Delete bottom spanning window (index 2); both top panes should expand downward
        let dead = windows.remove(2);
        assert!(merge_dead_window(&mut windows, &dead));
        relayout_windows(&mut windows, &mut cur_win, 30, 100);
        assert_eq!(windows.len(), 2);
        assert_valid_tiling(&windows, 30, 100);
        assert_eq!(windows[0].rows, 28);
        assert_eq!(windows[1].rows, 28);
    }

    #[test]
    fn resize_drops_splits_gracefully_when_terminal_too_small() {
        let mut windows = vec![Window::new(1, 0, 0, 38, 100)];
        let mut cur_win = 0;

        // 3 stacked windows: [0..0.25], [0.25..0.5], [0.5..1.0]
        split_below_vec(&mut windows, &mut cur_win, 40, 100);
        split_below_vec(&mut windows, &mut cur_win, 40, 100);
        assert_eq!(windows.len(), 3);
        cur_win = 2; // focus bottom window (buf_id = 11)
        let focused_buf = windows[cur_win].buf_id;

        // Shrink to 6 rows: 3 windows cannot fit (min 2 rows each + 1 msg = 7),
        // but 2 windows fit cleanly (6 - 1 = 5 usable rows)
        relayout_windows(&mut windows, &mut cur_win, 6, 100);
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[cur_win].buf_id, focused_buf);
        assert_valid_tiling(&windows, 6, 100);

        // Shrink to 4 rows: only 1 window can fit; focused window survives
        relayout_windows(&mut windows, &mut cur_win, 4, 100);
        assert_eq!(windows.len(), 1);
        assert_eq!(cur_win, 0);
        assert_eq!(windows[0].buf_id, focused_buf);
        assert_valid_tiling(&windows, 4, 100);
    }
}
