use std::fmt::Write;

use crate::buffer::Buffer;
use crate::extensions::hilite::{Lang, TabConfig, Token, highlight_slice};

unsafe extern "C" {
    fn wcwidth(c: libc::wchar_t) -> libc::c_int;
}

pub struct Window {
    pub buf_id: usize,
    pub top: usize,
    pub left: usize,
    pub rows: usize,
    pub cols: usize,
    pub point: usize,
    pub mark: Option<usize>,
    pub search_match: Option<(usize, usize)>,
    pub page: usize,
    pub epage: usize,
    pub row: usize,
    pub col: usize,
    pub reframe: bool,
}

impl Window {
    pub fn new(buf_id: usize, top: usize, left: usize, rows: usize, cols: usize) -> Self {
        Self {
            buf_id,
            top,
            left,
            rows,
            cols,
            point: 0,
            mark: None,
            search_match: None,
            page: 0,
            epage: 0,
            row: top,
            col: 0,
            reframe: false,
        }
    }
}

pub fn char_width(ch: char, col: usize, tab_width: usize) -> usize {
    if ch == '\t' {
        let tw = tab_width.max(1);
        tw - (col % tw)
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
    let tw = TabConfig::from_filename(buf.display_name()).width;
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
        let w = if ch == '\n' { 0 } else { char_width(ch, c, tw) };
        scan += ch.len_utf8();
        c += w;
    }

    if c < cols { start } else { finish }
}

pub fn segnext(buf: &Buffer, start: usize, finish: usize, cols: usize) -> usize {
    let tw = TabConfig::from_filename(buf.display_name()).width;
    let mut c = 0;
    let mut scan = segstart(buf, start, finish, cols);
    let len = buf.len();

    while scan < len && c < cols {
        let ch = buf.char_at(scan).unwrap();
        scan += ch.len_utf8();
        if ch == '\n' {
            break;
        }
        c += char_width(ch, c, tw);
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
    let tw = TabConfig::from_filename(buf.display_name()).width;
    let mut c = 0;
    let len = buf.len();
    while offset < len && c < target_col {
        let ch = buf.char_at(offset).unwrap();
        if ch == '\n' {
            break;
        }
        c += char_width(ch, c, tw);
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

fn finish_line(out: &mut String, j: usize, win_cols: usize, has_right_border: bool) {
    out.push_str("\x1b[0m");
    for _ in j..win_cols {
        out.push(' ');
    }
    if has_right_border {
        out.push_str("\x1b[0;90m│\x1b[0m");
    }
}

pub fn render_window(
    out: &mut String,
    win: &mut Window,
    buf: &Buffer,
    is_current: bool,
    total_cols: usize,
    ghost: Option<&str>,
) {
    let cols = win.cols.max(1);
    let has_right_border = win.left + win.cols < total_cols;

    win.point = buf.clamp_boundary(win.point);
    win.page = buf.clamp_boundary(win.page);

    if win.point < win.page {
        win.page = segstart(buf, lnstart(buf, win.point), win.point, cols);
    }

    if win.reframe || win.point > win.epage || (win.point == win.epage && win.point < buf.len()) {
        reframe_window(win, buf, cols);
    }

    let lang = Lang::from_filename(buf.display_name());
    let tw = TabConfig::from_filename(buf.display_name()).width;
    let search_hl = if is_current { win.search_match } else { None };
    let region = if is_current && search_hl.is_none() {
        win.mark.and_then(|m| {
            let m = buf.clamp_boundary(m);
            if m != win.point {
                Some((m.min(win.point), m.max(win.point)))
            } else {
                None
            }
        })
    } else {
        None
    };

    for attempt in 0..2 {
        let start_out_len = out.len();
        let hl_start = lnstart(buf, win.page);
        let approx_end = (win.page + win.rows * cols * 4 + 256).min(buf.len());
        let hl_end = buf.clamp_boundary(approx_end);
        let hl_end = match buf.text[hl_end..].find('\n') {
            Some(rel) => hl_end + rel + 1,
            None => buf.len(),
        };
        let tokens = highlight_slice(lang, &buf.text, hl_start, hl_end);

        let mut i = win.top;
        let mut j = 0usize;
        let mut scan = win.page;
        let mut found_point = false;
        // style: (Token, 0=normal, 1=region, 2=search)
        let mut last_style: Option<(Token, u8)> = None;

        let _ = write!(out, "\x1b[{};{}H", i + 1, win.left + 1);

        loop {
            if scan == win.point {
                win.row = i;
                win.col = j;
                found_point = true;

                // Render Copilot-style dim gray ghost text at cursor when at EOL or EOF
                if is_current {
                    if let Some(gtext) = ghost {
                        let at_eol = scan >= buf.len() || buf.char_at(scan) == Some('\n');
                        if at_eol && !gtext.is_empty() && i < win.top + win.rows {
                            let first_line = gtext.split('\n').next().unwrap_or("");
                            if !first_line.is_empty() && j < cols {
                                out.push_str("\x1b[0;2;90m");
                                last_style = None;
                                for gch in first_line.chars() {
                                    let gw = char_width(gch, j, tw);
                                    if j + gw > cols {
                                        break;
                                    }
                                    if gch == '\t' {
                                        for _ in 0..gw {
                                            out.push(' ');
                                        }
                                    } else {
                                        out.push(gch);
                                    }
                                    j += gw;
                                }
                                out.push_str("\x1b[0m");
                            }
                        }
                    }
                }
            }
            if i >= win.top + win.rows || scan >= buf.len() {
                break;
            }

            let ch = buf.char_at(scan).unwrap();
            let ch_len = ch.len_utf8();
            let hl_mode: u8 = if search_hl.is_some_and(|(s, e)| scan >= s && scan < e) {
                2
            } else if region.is_some_and(|(s, e)| scan >= s && scan < e) {
                1
            } else {
                0
            };
            let hl_ansi = |tok: Token, mode: u8| -> &'static str {
                match mode {
                    2 => "\x1b[0;30;43m", // black on yellow for search match
                    1 => "\x1b[0;7m",     // reverse video for region
                    _ => tok.ansi(),
                }
            };
            let tok = tokens
                .get(scan.saturating_sub(hl_start))
                .copied()
                .unwrap_or(Token::Default);

            if ch != '\r' {
                if ch == '\n' {
                    if hl_mode > 0 && j < cols {
                        out.push_str(hl_ansi(Token::Default, hl_mode));
                        out.push(' ');
                        j += 1;
                    }
                    finish_line(out, j, cols, has_right_border);
                    last_style = None;
                    i += 1;
                    j = 0;
                    if i < win.top + win.rows {
                        let _ = write!(out, "\x1b[{};{}H", i + 1, win.left + 1);
                    }
                } else if ch == '\t' {
                    let style = (Token::Default, hl_mode);
                    if last_style != Some(style) {
                        out.push_str(hl_ansi(Token::Default, hl_mode));
                        last_style = Some(style);
                    }
                    let spaces = tw - (j % tw);
                    for _ in 0..spaces {
                        if j >= cols {
                            break;
                        }
                        out.push(' ');
                        j += 1;
                    }
                } else if (ch as u32) < 0x20 || ch == '\x7f' {
                    let ctrl_ch = if ch == '\x7f' { '?' } else { ((ch as u8) + b'@') as char };
                    if j + 2 > cols && j > 0 {
                        finish_line(out, j, cols, has_right_border);
                        last_style = None;
                        i += 1;
                        j = 0;
                        if i >= win.top + win.rows {
                            break;
                        }
                        let _ = write!(out, "\x1b[{};{}H", i + 1, win.left + 1);
                    }
                    let style = (Token::Keyword, hl_mode);
                    if last_style != Some(style) {
                        out.push_str(hl_ansi(Token::Keyword, hl_mode));
                        last_style = Some(style);
                    }
                    out.push('^');
                    out.push(ctrl_ch);
                    j += 2;
                } else {
                    let w = char_width(ch, j, tw);
                    if j + w > cols && j > 0 {
                        finish_line(out, j, cols, has_right_border);
                        last_style = None;
                        i += 1;
                        j = 0;
                        if i >= win.top + win.rows {
                            break;
                        }
                        let _ = write!(out, "\x1b[{};{}H", i + 1, win.left + 1);
                    }

                    let style = (tok, hl_mode);
                    if last_style != Some(style) {
                        out.push_str(hl_ansi(tok, hl_mode));
                        last_style = Some(style);
                    }
                    out.push(ch);
                    j += w;
                }

                if j >= cols {
                    finish_line(out, j, cols, has_right_border);
                    last_style = None;
                    i += 1;
                    j = 0;
                    if i < win.top + win.rows {
                        let _ = write!(out, "\x1b[{};{}H", i + 1, win.left + 1);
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
        if i < win.top + win.rows {
            finish_line(out, j, cols, has_right_border);
            for k in (i + 1)..(win.top + win.rows) {
                let _ = write!(out, "\x1b[{};{}H", k + 1, win.left + 1);
                finish_line(out, 0, cols, has_right_border);
            }
        }
        break;
    }

    render_modeline(out, win, buf, is_current, cols, has_right_border);
}

fn render_modeline(
    out: &mut String,
    win: &Window,
    buf: &Buffer,
    is_current: bool,
    cols: usize,
    has_right_border: bool,
) {
    let lch = if is_current { '=' } else { '-' };
    let mch = if buf.modified { '*' } else { lch };

    let cur_line = buf.text[..win.point.min(buf.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1;
    let ls = lnstart(buf, win.point);
    let cur_col = buf.text[ls..win.point.min(buf.len())].chars().count() + 1;

    let left_part = format!("{}{} vmacs: {}{} {}", lch, mch, lch, lch, buf.display_name());
    let right_part = format!(" L{}:{} {}{}", cur_line, cur_col, lch, lch);

    let _ = write!(
        out,
        "\x1b[{};{}H\x1b[0;30;47m",
        win.top + win.rows + 1,
        win.left + 1
    );

    let right_w = right_part.len();
    let max_left = cols.saturating_sub(right_w);
    let mut written = 0;

    for ch in left_part.chars() {
        let w = char_width(ch, written, 4);
        if written + w > max_left {
            break;
        }
        out.push(ch);
        written += w;
    }

    if cols >= right_w {
        while written < cols - right_w {
            out.push(lch);
            written += 1;
        }
        out.push_str(&right_part);
    } else {
        while written < cols {
            out.push(lch);
            written += 1;
        }
    }

    if has_right_border {
        out.push_str("\x1b[0;90m│");
    }
    out.push_str("\x1b[0m");
}

pub fn render_msgline(out: &mut String, rows: usize, cols: usize, msg: &str) {
    let _ = write!(out, "\x1b[{};1H\x1b[0;37m", rows);
    let mut written = 0;
    for ch in msg.chars() {
        let w = char_width(ch, written, 4);
        if written + w > cols {
            break;
        }
        out.push(ch);
        written += w;
    }
    out.push_str("\x1b[K\x1b[0m");
}
