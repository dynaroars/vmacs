use std::fmt::Write;

use crate::buffer::Buffer;
use crate::hilite::{Highlighter, Token};

unsafe extern "C" {
    fn wcwidth(c: libc::wchar_t) -> libc::c_int;
}

pub struct Window {
    pub buf_id: usize,
    pub top: usize,
    pub rows: usize,
    pub point: usize,
    pub mark: Option<usize>,
    pub page: usize,
    pub epage: usize,
    pub row: usize,
    pub col: usize,
    pub reframe: bool,
}

impl Window {
    pub fn new(buf_id: usize, top: usize, rows: usize) -> Self {
        Self {
            buf_id,
            top,
            rows,
            point: 0,
            mark: None,
            page: 0,
            epage: 0,
            row: top,
            col: 0,
            reframe: false,
        }
    }
}

pub fn char_width(ch: char, col: usize) -> usize {
    if ch == '\t' {
        8 - (col & 7)
    } else if ch == '\n' || ch == '\r' {
        0
    } else if (ch as u32) < 0x20 || ch == '\x7f' {
        2 // ^X
    } else if ch.is_ascii() {
        1
    } else {
        let w = unsafe { wcwidth(ch as libc::wchar_t) };
        if w < 0 { 1 } else { w as usize }
    }
}

pub fn lnstart(buf: &Buffer, off: usize) -> usize {
    let off = off.min(buf.len());
    match buf.text[..off].rfind('\n') {
        Some(pos) => pos + 1,
        None => 0,
    }
}

pub fn segstart(buf: &Buffer, mut start: usize, finish: usize, cols: usize) -> usize {
    let finish = finish.min(buf.len());
    let mut c = 0;
    let mut scan = start;

    while scan < finish {
        let ch = buf.char_at(scan).unwrap();
        if ch == '\n' {
            c = 0;
            start = scan + 1;
        } else if cols <= c {
            c = 0;
            start = scan;
        }
        let w = if ch == '\n' { 0 } else { char_width(ch, c) };
        scan += ch.len_utf8();
        c += w;
    }

    if c < cols { start } else { finish }
}

pub fn segnext(buf: &Buffer, start: usize, finish: usize, cols: usize) -> usize {
    let mut c = 0;
    let mut scan = segstart(buf, start, finish, cols);
    let len = buf.len();

    while scan < len && c < cols {
        let ch = buf.char_at(scan).unwrap();
        scan += ch.len_utf8();
        if ch == '\n' {
            break;
        }
        c += char_width(ch, c);
    }

    scan.min(len)
}

pub fn upup(buf: &Buffer, off: usize, cols: usize) -> usize {
    let curr = lnstart(buf, off);
    let seg = segstart(buf, curr, off, cols);
    if curr < seg {
        segstart(buf, curr, buf.prev_char_boundary(seg), cols)
    } else if curr > 0 {
        let prev_end = curr - 1; // the '\n' of the previous line
        segstart(buf, lnstart(buf, prev_end), prev_end, cols)
    } else {
        0
    }
}

pub fn dndn(buf: &Buffer, off: usize, cols: usize) -> usize {
    segnext(buf, lnstart(buf, off), off, cols)
}

pub fn lncolumn(buf: &Buffer, mut offset: usize, target_col: usize) -> usize {
    let mut c = 0;
    let len = buf.len();
    while offset < len && c < target_col {
        let ch = buf.char_at(offset).unwrap();
        if ch == '\n' {
            break;
        }
        c += char_width(ch, c);
        offset += ch.len_utf8();
    }
    offset
}

fn reframe_window(win: &mut Window, buf: &Buffer, cols: usize) {
    win.reframe = false;
    let mut page = dndn(buf, win.point, cols);
    let mut lines = if page >= buf.len() {
        page = buf.len();
        win.rows.saturating_sub(1)
    } else {
        win.rows
    };
    while lines > 0 {
        page = upup(buf, page, cols);
        lines -= 1;
    }
    win.page = page;
}

pub fn render_window(
    out: &mut String,
    win: &mut Window,
    buf: &Buffer,
    is_current: bool,
    cols: usize,
) {
    win.point = buf.clamp_boundary(win.point);
    win.page = buf.clamp_boundary(win.page);

    if win.point < win.page {
        win.page = segstart(buf, lnstart(buf, win.point), win.point, cols);
    }

    if win.reframe || win.point > win.epage || (win.point == win.epage && win.point < buf.len()) {
        reframe_window(win, buf, cols);
    }

    for attempt in 0..2 {
        let start_out_len = out.len();
        let mut hl = Highlighter::new();
        hl.scan_to(&buf.text, win.page);

        let mut i = win.top;
        let mut j = 0usize;
        let mut scan = win.page;
        let mut found_point = false;
        let mut last_tok: Option<Token> = None;

        let _ = write!(out, "\x1b[{};1H", i + 1);

        loop {
            if scan == win.point {
                win.row = i;
                win.col = j;
                found_point = true;
            }
            if i >= win.top + win.rows || scan >= buf.len() {
                break;
            }

            let ch = buf.char_at(scan).unwrap();
            let ch_len = ch.len_utf8();
            let next_byte = buf.text.as_bytes().get(scan + 1).copied().unwrap_or(0);

            if ch != '\r' {
                if ch == '\n' {
                    let _ = hl.step(b'\n', next_byte);
                    out.push_str("\x1b[0m\x1b[K");
                    last_tok = None;
                    i += 1;
                    j = 0;
                    if i < win.top + win.rows {
                        let _ = write!(out, "\x1b[{};1H", i + 1);
                    }
                } else if ch == '\t' {
                    let _ = hl.step(b'\t', next_byte);
                    let spaces = 8 - (j & 7);
                    for _ in 0..spaces {
                        if j >= cols {
                            break;
                        }
                        out.push(' ');
                        j += 1;
                    }
                } else if (ch as u32) < 0x20 || ch == '\x7f' {
                    let _ = hl.step(ch as u8, next_byte);
                    if last_tok != Some(Token::Symbol) {
                        out.push_str(Token::Symbol.ansi());
                        last_tok = Some(Token::Symbol);
                    }
                    let ctrl_ch = if ch == '\x7f' { '?' } else { ((ch as u8) + b'@') as char };
                    if j + 2 <= cols {
                        out.push('^');
                        out.push(ctrl_ch);
                        j += 2;
                    } else {
                        out.push_str("\x1b[0m\x1b[K");
                        last_tok = None;
                        i += 1;
                        j = 0;
                        if i < win.top + win.rows {
                            let _ = write!(out, "\x1b[{};1H", i + 1);
                        }
                        continue;
                    }
                } else {
                    let w = char_width(ch, j);
                    if j + w > cols && j > 0 {
                        out.push_str("\x1b[0m\x1b[K");
                        last_tok = None;
                        i += 1;
                        j = 0;
                        if i >= win.top + win.rows {
                            break;
                        }
                        let _ = write!(out, "\x1b[{};1H", i + 1);
                    }

                    let tok = if ch.is_ascii() {
                        hl.step(ch as u8, next_byte)
                    } else {
                        for b in buf.text.as_bytes()[scan..scan + ch_len].iter() {
                            hl.step(*b, 0);
                        }
                        Token::Default
                    };
                    if last_tok != Some(tok) {
                        out.push_str(tok.ansi());
                        last_tok = Some(tok);
                    }
                    out.push(ch);
                    j += w;
                }

                if j >= cols {
                    out.push_str("\x1b[0m\x1b[K");
                    last_tok = None;
                    i += 1;
                    j = 0;
                    if i < win.top + win.rows {
                        let _ = write!(out, "\x1b[{};1H", i + 1);
                    }
                }
            }

            scan += ch_len;
        }

        win.epage = scan;

        if !found_point && attempt == 0 {
            out.truncate(start_out_len);
            reframe_window(win, buf, cols);
            continue;
        }

        // Clear remaining lines in window
        out.push_str("\x1b[0m\x1b[K");
        for k in (i + 1)..(win.top + win.rows) {
            let _ = write!(out, "\x1b[{};1H\x1b[K", k + 1);
        }
        break;
    }

    render_modeline(out, win, buf, is_current, cols);
}

fn render_modeline(
    out: &mut String,
    win: &Window,
    buf: &Buffer,
    is_current: bool,
    cols: usize,
) {
    let lch = if is_current { '=' } else { '-' };
    let mch = if buf.modified { '*' } else { lch };
    let och = if buf.overwrite { 'O' } else { lch };

    let line = format!(
        "{}{}{} vmacs: {}{} {}",
        lch,
        och,
        mch,
        lch,
        lch,
        buf.display_name()
    );

    let _ = write!(out, "\x1b[{};1H\x1b[0;30;47m", win.top + win.rows + 1);
    let mut written = 0;
    for ch in line.chars() {
        let w = char_width(ch, written);
        if written + w > cols {
            break;
        }
        out.push(ch);
        written += w;
    }
    while written < cols {
        out.push(lch);
        written += 1;
    }
    out.push_str("\x1b[0m");
}

pub fn render_msgline(out: &mut String, rows: usize, cols: usize, msg: &str) {
    let _ = write!(out, "\x1b[{};1H\x1b[0;37m", rows);
    let mut written = 0;
    for ch in msg.chars() {
        let w = char_width(ch, written);
        if written + w > cols {
            break;
        }
        out.push(ch);
        written += w;
    }
    out.push_str("\x1b[K\x1b[0m");
}
