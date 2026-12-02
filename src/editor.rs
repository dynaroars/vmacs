use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use crate::buffer::Buffer;
use crate::display::{
    Window, char_width, dndn, lncolumn, lnstart, render_msgline, render_window, segstart, upup,
};
use crate::doc::{DocKind, DocRunner, clean_latex_aux, open_pdf, resolve_root};
use crate::hilite::TabConfig;
use crate::key::{Key, read_key, read_key_timeout};
use crate::suggest::Suggester;
use crate::term::Terminal;
use crate::update::Updater;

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
    msg: Option<String>,
    search_text: String,
    suggester: Suggester,
    updater: Updater,
    doc: DocRunner,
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
            msg: None,
            search_text: String::new(),
            suggester: Suggester::new(),
            updater: Updater::spawn(),
            doc: DocRunner::new(),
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
                continue;
            }
            if let Some(umsg) = self.updater.poll() {
                self.set_msg(umsg);
            }
            self.poll_doc();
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

        if let Some((prompt_line, cursor_col)) = prompt_cursor {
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
            Key::Ctrl(b'l') => {} // full redraw happens automatically
            Key::Ctrl(b'n') | Key::Down => self.down(),
            Key::Ctrl(b'p') | Key::Up => self.up(),
            Key::Ctrl(b'r') => self.search(false),
            Key::Ctrl(b's') => self.search(true),
            Key::Ctrl(b'v') | Key::PageDown => self.page_down(),
            Key::Ctrl(b'w') => self.copy_cut(true),
            Key::Ctrl(b'y') => self.paste(),
            Key::Ctrl(b'_') => self.undo(),
            Key::Meta('_') => self.redo(),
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
            Key::Meta('<') => self.top(),
            Key::Meta('>') => self.bottom(),
            Key::Enter => self.insert_newline(),
            Key::Tab => self.handle_tab(),
            Key::BackTab => self.handle_backtab(),
            Key::Char(ch) => self.insert_char(ch),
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
            Key::Ctrl(b'w') => self.doc_toggle_watch(),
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
            Key::Char('i') => self.insert_file_cmd(),
            Key::Char('k') => self.kill_buffer(),
            Key::Ctrl(b'f') => self.find_file(),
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
        let col = self.windows[self.cur_win].col;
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
        let col = self.windows[self.cur_win].col;
        let cols = self.windows[self.cur_win].cols;
        let np = {
            let b = self.buf(id);
            lncolumn(b, dndn(b, pt, cols), col)
        };
        self.windows[self.cur_win].point = np;
    }

    fn lnbegin(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let cols = self.windows[self.cur_win].cols;
        let np = {
            let b = self.buf(id);
            segstart(b, lnstart(b, pt), pt, cols)
        };
        self.windows[self.cur_win].point = np;
    }

    fn lnend(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let cols = self.windows[self.cur_win].cols;
        let np = {
            let b = self.buf(id);
            if pt >= b.len() {
                pt
            } else {
                let next = dndn(b, pt, cols);
                let prev = b.prev_char_boundary(next);
                if b.char_at(prev) == Some('\n') {
                    prev
                } else {
                    next
                }
            }
        };
        self.windows[self.cur_win].point = np;
    }

    fn word_left(&mut self) {
        let id = self.cur_buf_id();
        let mut pt = self.windows[self.cur_win].point;
        let b = self.buf(id);
        while pt > 0 && b.char_at(pt).is_some_and(|c| !c.is_whitespace()) {
            pt = b.prev_char_boundary(pt);
        }
        while pt > 0 && b.char_at(pt).is_some_and(|c| c.is_whitespace()) {
            pt = b.prev_char_boundary(pt);
        }
        self.windows[self.cur_win].point = pt;
    }

    fn word_right(&mut self) {
        let id = self.cur_buf_id();
        let mut pt = self.windows[self.cur_win].point;
        let b = self.buf(id);
        while pt < b.len() && b.char_at(pt).is_some_and(|c| !c.is_whitespace()) {
            pt = b.next_char_boundary(pt);
        }
        while pt < b.len() && b.char_at(pt).is_some_and(|c| c.is_whitespace()) {
            pt = b.next_char_boundary(pt);
        }
        self.windows[self.cur_win].point = pt;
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

    fn kill_to_eol(&mut self) {
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let b = self.buf(id);
        if pt >= b.len() {
            return;
        }
        if b.char_at(pt) == Some('\n') {
            self.delete_char();
        } else {
            self.windows[self.cur_win].mark = Some(pt);
            self.lnend();
            if self.windows[self.cur_win].point != pt {
                self.copy_cut(true);
            } else {
                self.windows[self.cur_win].mark = None;
            }
        }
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
            self.scrap = removed;
            self.windows[self.cur_win].point = start;
            self.windows[self.cur_win].mark = None;
            self.adjust_other_windows(id, start, delta);
            self.set_msg(format!("{} bytes cut.", n));
        } else {
            let copied = self.buf(id).text[start..end].to_string();
            let n = copied.len();
            self.scrap = copied;
            self.windows[self.cur_win].mark = None;
            self.set_msg(format!("{} bytes copied.", n));
        }
    }

    fn paste(&mut self) {
        let id = self.cur_buf_id();
        if self.scrap.is_empty() {
            self.set_msg("Scrap is empty.  Nothing to paste.");
            return;
        }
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

    fn redo(&mut self) {
        let id = self.cur_buf_id();
        let cur_pt = self.windows[self.cur_win].point;
        if let Some((new_cursor, edit_pt, delta)) = self.buf_mut(id).redo(cur_pt) {
            let w = &mut self.windows[self.cur_win];
            w.point = new_cursor;
            w.mark = None;
            if w.point < w.page || w.point >= w.epage {
                w.reframe = true;
            }
            self.adjust_other_windows(id, edit_pt, delta);
            self.set_msg("Redo!");
        } else {
            self.set_msg("No further redo information");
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
                Key::Ctrl(b's') => {
                    dir_forward = true;
                    if query.is_empty() && !self.search_text.is_empty() {
                        query = self.search_text.clone();
                    }
                    if query.is_empty() {
                        status_prefix = "";
                        continue;
                    }
                    let id = self.cur_buf_id();
                    let cur_match = self.windows[self.cur_win].search_match;
                    let start = if let Some((s, _)) = cur_match {
                        self.buf(id).next_char_boundary(s)
                    } else {
                        self.windows[self.cur_win].point
                    };
                    if let Some(end) = self.buf(id).search_forward(start, &query) {
                        let s = end - query.len();
                        anchor = s;
                        self.windows[self.cur_win].point = end;
                        self.windows[self.cur_win].search_match = Some((s, end));
                        status_prefix = "";
                        last_good_query = query.clone();
                        last_good_pt = end;
                        last_good_match = Some((s, end));
                        last_good_anchor = anchor;
                    } else if let Some(end) = self.buf(id).search_forward(0, &query) {
                        let s = end - query.len();
                        anchor = s;
                        self.windows[self.cur_win].point = end;
                        self.windows[self.cur_win].search_match = Some((s, end));
                        status_prefix = "Wrapped ";
                        last_good_query = query.clone();
                        last_good_pt = end;
                        last_good_match = Some((s, end));
                        last_good_anchor = anchor;
                    } else {
                        self.windows[self.cur_win].search_match = None;
                        status_prefix = "Failing ";
                    }
                }
                Key::Ctrl(b'r') => {
                    dir_forward = false;
                    if query.is_empty() && !self.search_text.is_empty() {
                        query = self.search_text.clone();
                    }
                    if query.is_empty() {
                        status_prefix = "";
                        continue;
                    }
                    let id = self.cur_buf_id();
                    let cur_match = self.windows[self.cur_win].search_match;
                    let end_limit = if let Some((_, e)) = cur_match {
                        self.buf(id).prev_char_boundary(e)
                    } else {
                        self.windows[self.cur_win].point
                    };
                    if let Some(s) = self.buf(id).search_backward(end_limit, &query) {
                        let e = s + query.len();
                        anchor = s;
                        self.windows[self.cur_win].point = s;
                        self.windows[self.cur_win].search_match = Some((s, e));
                        status_prefix = "";
                        last_good_query = query.clone();
                        last_good_pt = s;
                        last_good_match = Some((s, e));
                        last_good_anchor = anchor;
                    } else {
                        let buf_len = self.buf(id).len();
                        if let Some(s) = self.buf(id).search_backward(buf_len, &query) {
                            let e = s + query.len();
                            anchor = s;
                            self.windows[self.cur_win].point = s;
                            self.windows[self.cur_win].search_match = Some((s, e));
                            status_prefix = "Wrapped ";
                            last_good_query = query.clone();
                            last_good_pt = s;
                            last_good_match = Some((s, e));
                            last_good_anchor = anchor;
                        } else {
                            self.windows[self.cur_win].search_match = None;
                            status_prefix = "Failing ";
                        }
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

    fn update_isearch(
        &mut self,
        anchor: usize,
        query: &str,
        dir_forward: bool,
        status_prefix: &mut &'static str,
    ) {
        let id = self.cur_buf_id();
        if dir_forward {
            if let Some(end) = self.buf(id).search_forward(anchor, query) {
                let s = end - query.len();
                self.windows[self.cur_win].point = end;
                self.windows[self.cur_win].search_match = Some((s, end));
                *status_prefix = "";
            } else if let Some(end) = self.buf(id).search_forward(0, query) {
                let s = end - query.len();
                self.windows[self.cur_win].point = end;
                self.windows[self.cur_win].search_match = Some((s, end));
                *status_prefix = "Wrapped ";
            } else {
                self.windows[self.cur_win].search_match = None;
                *status_prefix = "Failing ";
            }
        } else {
            let limit = self.buf(id).clamp_boundary(anchor + query.len());
            if let Some(s) = self.buf(id).search_backward(limit, query) {
                let e = s + query.len();
                self.windows[self.cur_win].point = s;
                self.windows[self.cur_win].search_match = Some((s, e));
                *status_prefix = "";
            } else {
                let buf_len = self.buf(id).len();
                if let Some(s) = self.buf(id).search_backward(buf_len, query) {
                    let e = s + query.len();
                    self.windows[self.cur_win].point = s;
                    self.windows[self.cur_win].search_match = Some((s, e));
                    *status_prefix = "Wrapped ";
                } else {
                    self.windows[self.cur_win].search_match = None;
                    *status_prefix = "Failing ";
                }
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

    fn save_buffer(&mut self) {
        let id = self.cur_buf_id();
        if let Some(path) = self.buf(id).fname.clone() {
            match self.buf_mut(id).save_file(&path) {
                Ok(n) => self.set_msg(format!("File \"{}\" {} bytes saved.", path, n)),
                Err(e) => self.set_msg(format!("Failed to save \"{}\": {}", path, e)),
            }
        } else {
            self.write_file();
        }
    }

    fn write_file(&mut self) {
        let id = self.cur_buf_id();
        let default = self.buf(id).fname.clone().unwrap_or_default();
        if let Some(path) = self.prompt_input("Write file: ", &default) {
            match self.buf_mut(id).save_file(&path) {
                Ok(n) => {
                    self.buf_mut(id).fname = Some(path.clone());
                    self.set_msg(format!("File \"{}\" {} bytes saved.", path, n));
                }
                Err(e) => self.set_msg(format!("Failed to save \"{}\": {}", path, e)),
            }
        }
    }

    fn next_buffer(&mut self) {
        let cur_id = self.cur_buf_id();
        let idx = self.buffers.iter().position(|b| b.id == cur_id).unwrap();
        let next_id = self.buffers[(idx + 1) % self.buffers.len()].id;
        self.switch_window_buffer(next_id);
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

        let mut buf = String::new();
        let mut matches: Vec<String> = Vec::new();
        let mut match_idx: usize = 0;
        let mut last_was_tab = false;

        let chosen = loop {
            let line = format!("{}{}", prompt, buf);
            self.render(Some((&line, line.len())));
            let Some(k) = read_key(&self.term) else {
                return;
            };
            match k {
                Key::Enter => {
                    break if buf.is_empty() {
                        default_name
                    } else {
                        buf
                    };
                }
                Key::Ctrl(b'g') | Key::Esc => {
                    self.set_msg("Quit");
                    return;
                }
                Key::Backspace => {
                    buf.pop();
                    last_was_tab = false;
                }
                Key::Ctrl(b'u') => {
                    buf.clear();
                    last_was_tab = false;
                }
                Key::Tab => {
                    if !last_was_tab {
                        matches = self
                            .buffers
                            .iter()
                            .map(|b| b.display_name().to_string())
                            .filter(|name| name.starts_with(&buf))
                            .collect();
                        match_idx = 0;
                    }
                    if !matches.is_empty() {
                        buf = matches[match_idx].clone();
                        match_idx = (match_idx + 1) % matches.len();
                    }
                    last_was_tab = true;
                }
                Key::Char(ch) => {
                    buf.push(ch);
                    last_was_tab = false;
                }
                _ => {
                    last_was_tab = false;
                }
            }
        };

        let target_id = if let Some(id) = self.find_buffer_id(&chosen) {
            id
        } else {
            self.create_buffer(chosen, None)
        };
        self.switch_window_buffer(target_id);
    }

    fn kill_buffer(&mut self) {
        let kill_id = self.cur_buf_id();
        if self.buffers.len() == 1 && self.buf(kill_id).display_name() == "*scratch*" {
            return;
        }
        if self.buf(kill_id).modified && !self.prompt_yesno("Discard changes (y/n) ?") {
            return;
        }
        if self.buffers.len() == 1 {
            self.create_buffer("*scratch*".to_string(), None);
        }
        self.next_buffer();
        let fallback_id = self.cur_buf_id();
        for w in &mut self.windows {
            if w.buf_id == kill_id {
                w.buf_id = fallback_id;
                w.point = 0;
                w.page = 0;
                w.mark = None;
            }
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

    fn delete_other_windows(&mut self) {
        if self.windows.len() == 1 {
            self.set_msg("Only 1 window");
            return;
        }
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

    fn resize(&mut self) {
        let (rows, cols) = self.term.size();
        self.rows = rows;
        self.cols = cols;
        let mut w = self.windows.remove(self.cur_win);
        w.top = 0;
        w.left = 0;
        w.rows = rows.saturating_sub(2);
        w.cols = cols;
        w.reframe = true;
        self.windows.clear();
        self.windows.push(w);
        self.cur_win = 0;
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
        match self.buf_mut(id).save_file(&path) {
            Ok(_) => true,
            Err(e) => {
                self.set_msg(format!("Failed to save \"{}\": {}", path, e));
                false
            }
        }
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
                if self.doc.stop_watch() {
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

    fn doc_toggle_watch(&mut self) {
        let Some((kind, root)) = self.current_doc() else {
            if self.doc.stop_watch() {
                self.set_msg("Stopped typst watch");
            } else {
                self.set_msg("Watch mode is for Typst (.typ) files");
            }
            return;
        };
        if kind != DocKind::Typst {
            self.set_msg("Watch mode is for Typst (.typ) files; use C-c C-c for LaTeX");
            return;
        }
        if self.doc.is_watching(&root) {
            self.doc.stop_watch();
            self.set_msg("Stopped typst watch");
            return;
        }
        let id = self.cur_buf_id();
        if !self.save_if_modified(id) {
            return;
        }
        match self.doc.start_typst_watch(root) {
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
        let mut buf = String::new();
        let mut matches: Vec<&str> = Vec::new();
        let mut match_idx: usize = 0;
        let mut last_was_tab = false;

        loop {
            let line = format!("{}{}", prompt, buf);
            self.render(Some((&line, line.len())));
            let k = read_key(&self.term)?;
            match k {
                Key::Enter => {
                    return Some(if buf.is_empty() {
                        default.to_string()
                    } else {
                        buf
                    });
                }
                Key::Ctrl(b'g') | Key::Esc => return None,
                Key::Backspace => {
                    buf.pop();
                    last_was_tab = false;
                }
                Key::Ctrl(b'u') => {
                    buf.clear();
                    last_was_tab = false;
                }
                Key::Tab => {
                    if !last_was_tab {
                        let low = buf.to_ascii_lowercase();
                        matches = choices
                            .iter()
                            .copied()
                            .filter(|c| c.to_ascii_lowercase().starts_with(&low))
                            .collect();
                        match_idx = 0;
                    }
                    if !matches.is_empty() {
                        buf = matches[match_idx].to_string();
                        match_idx = (match_idx + 1) % matches.len();
                    }
                    last_was_tab = true;
                }
                Key::Char(ch) => {
                    buf.push(ch);
                    last_was_tab = false;
                }
                _ => {
                    last_was_tab = false;
                }
            }
        }
    }

    // --- Prompts & Completion ---

    fn prompt_yesno(&mut self, prompt: &str) -> bool {
        let line = format!("{} n", prompt);
        let cursor_col = prompt.len() + 1;
        self.render(Some((&line, cursor_col)));
        match read_key(&self.term) {
            Some(Key::Char('y' | 'Y')) => true,
            _ => false,
        }
    }

    fn prompt_input(&mut self, prompt: &str, initial: &str) -> Option<String> {
        let mut buf = initial.to_string();
        loop {
            let line = format!("{}{}", prompt, buf);
            self.render(Some((&line, line.len())));
            match read_key(&self.term)? {
                Key::Enter => return if buf.is_empty() { None } else { Some(buf) },
                Key::Ctrl(b'g') | Key::Esc => return None,
                Key::Backspace => {
                    buf.pop();
                }
                Key::Ctrl(b'u') => buf.clear(),
                Key::Char(ch) => buf.push(ch),
                _ => {}
            }
        }
    }

    fn prompt_filename(&mut self, prompt: &str) -> Option<String> {
        let mut buf = String::new();
        let mut matches: Vec<String> = Vec::new();
        let mut match_idx: usize = 0;
        let mut last_was_tab = false;

        loop {
            let line = format!("{}{}", prompt, buf);
            self.render(Some((&line, line.len())));
            let k = read_key(&self.term)?;

            match k {
                Key::Enter => {
                    if buf.starts_with('~') {
                        buf = expand_tilde(&buf);
                    }
                    return if buf.is_empty() { None } else { Some(buf) };
                }
                Key::Ctrl(b'g') | Key::Esc => return None,
                Key::Backspace => {
                    buf.pop();
                    last_was_tab = false;
                }
                Key::Ctrl(b'u') => {
                    buf.clear();
                    last_was_tab = false;
                }
                Key::Tab => {
                    if !last_was_tab {
                        let expanded = expand_tilde(&buf);
                        matches = complete_path(&expanded);
                        match_idx = 0;
                    }
                    if !matches.is_empty() {
                        buf = matches[match_idx].clone();
                        match_idx = (match_idx + 1) % matches.len();
                    }
                    last_was_tab = true;
                }
                Key::Char(ch) => {
                    buf.push(ch);
                    last_was_tab = false;
                }
                _ => {
                    last_was_tab = false;
                }
            }
        }
    }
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
