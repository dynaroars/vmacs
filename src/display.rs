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
    pub rel_top: f64,
    pub rel_bottom: f64,
    pub rel_left: f64,
    pub rel_right: f64,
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
            rel_top: 0.0,
            rel_bottom: 1.0,
            rel_left: 0.0,
            rel_right: 1.0,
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

fn finish_line(
    out: &mut String,
    j: usize,
    win_cols: usize,
    has_right_border: bool,
    line_bg: Option<&str>,
) {
    out.push_str("\x1b[0m");
    if let Some(bg) = line_bg {
        out.push_str(bg);
    }
    for _ in j..win_cols {
        out.push(' ');
    }
    if line_bg.is_some() {
        out.push_str("\x1b[0m");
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
    light_bg: bool,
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
    let bracket_pair = if is_current && search_hl.is_none() && region.is_none() {
        find_matching_bracket(buf.text.as_bytes(), win.point)
    } else {
        None
    };
    let hl_bg = if light_bg {
        "\x1b[48;5;254m"
    } else {
        "\x1b[48;5;236m"
    };
    let cur_line_range = if is_current && region.is_none() {
        let ls = lnstart(buf, win.point);
        let le = match buf.text[ls..].find('\n') {
            Some(rel) => ls + rel,
            None => buf.len(),
        };
        Some((ls, le))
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
                if is_current && let Some(gtext) = ghost {
                    let at_eol = scan >= buf.len() || buf.char_at(scan) == Some('\n');
                    if at_eol && !gtext.is_empty() && i < win.top + win.rows {
                        let first_line = gtext.split('\n').next().unwrap_or("");
                        if !first_line.is_empty() && j < cols {
                            let ghost_bg = if cur_line_range.is_some() {
                                Some(hl_bg)
                            } else {
                                None
                            };
                            out.push_str("\x1b[0;38;5;244m");
                            if let Some(bg) = ghost_bg {
                                out.push_str(bg);
                            }
                            last_style = None;
                            for gch in first_line.chars() {
                                if gch == '\r' {
                                    continue;
                                }
                                let mut gw = char_width(gch, j, tw);
                                if j + gw > cols && j > 0 {
                                    if i + 1 >= win.top + win.rows {
                                        break;
                                    }
                                    finish_line(out, j, cols, has_right_border, ghost_bg);
                                    i += 1;
                                    j = 0;
                                    let _ = write!(
                                        out,
                                        "\x1b[{};{}H\x1b[0;38;5;244m",
                                        i + 1,
                                        win.left + 1
                                    );
                                    if let Some(bg) = ghost_bg {
                                        out.push_str(bg);
                                    }
                                    gw = char_width(gch, j, tw);
                                }
                                if j + gw > cols {
                                    break;
                                }
                                if gch == '\t' {
                                    for _ in 0..gw {
                                        out.push(' ');
                                    }
                                } else if (gch as u32) < 0x20 || gch == '\x7f' {
                                    let ctrl_ch = if gch == '\x7f' {
                                        '?'
                                    } else {
                                        ((gch as u8) + b'@') as char
                                    };
                                    out.push('^');
                                    out.push(ctrl_ch);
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
            if i >= win.top + win.rows || scan >= buf.len() {
                break;
            }

            let ch = buf.char_at(scan).unwrap();
            let ch_len = ch.len_utf8();
            let on_cur_line = cur_line_range.is_some_and(|(ls, le)| scan >= ls && scan <= le);
            let line_bg = if on_cur_line { Some(hl_bg) } else { None };
            let hl_mode: u8 = if search_hl.is_some_and(|(s, e)| scan >= s && scan < e) {
                2
            } else if region.is_some_and(|(s, e)| scan >= s && scan < e) {
                1
            } else if bracket_pair.is_some_and(|(a, b)| scan == a || scan == b) {
                3
            } else if on_cur_line {
                4
            } else {
                0
            };
            let emit_style = |out: &mut String, tok: Token, mode: u8| match mode {
                3 => out.push_str("\x1b[0;1;30;46m"), // bold black on cyan for matching bracket
                2 => out.push_str("\x1b[0;30;43m"),   // black on yellow for search match
                1 => out.push_str("\x1b[0;7m"),       // reverse video for region
                4 => {
                    out.push_str(tok.ansi(light_bg));
                    out.push_str(hl_bg);
                }
                _ => out.push_str(tok.ansi(light_bg)),
            };
            let tok = tokens
                .get(scan.saturating_sub(hl_start))
                .copied()
                .unwrap_or(Token::Default);

            if ch != '\r' {
                if ch == '\n' {
                    if matches!(hl_mode, 1..=3) && j < cols {
                        emit_style(out, Token::Default, hl_mode);
                        out.push(' ');
                        j += 1;
                    }
                    finish_line(out, j, cols, has_right_border, line_bg);
                    last_style = None;
                    i += 1;
                    j = 0;
                    if i < win.top + win.rows {
                        let _ = write!(out, "\x1b[{};{}H", i + 1, win.left + 1);
                    }
                } else if ch == '\t' {
                    let style = (Token::Default, hl_mode);
                    if last_style != Some(style) {
                        emit_style(out, Token::Default, hl_mode);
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
                    let ctrl_ch = if ch == '\x7f' {
                        '?'
                    } else {
                        ((ch as u8) + b'@') as char
                    };
                    if j + 2 > cols && j > 0 {
                        finish_line(out, j, cols, has_right_border, line_bg);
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
                        emit_style(out, Token::Keyword, hl_mode);
                        last_style = Some(style);
                    }
                    out.push('^');
                    out.push(ctrl_ch);
                    j += 2;
                } else {
                    let w = char_width(ch, j, tw);
                    if j + w > cols && j > 0 {
                        finish_line(out, j, cols, has_right_border, line_bg);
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
                        emit_style(out, tok, hl_mode);
                        last_style = Some(style);
                    }
                    out.push(ch);
                    j += w;
                }

                if j >= cols {
                    finish_line(out, j, cols, has_right_border, line_bg);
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
            let eof_bg = if cur_line_range.is_some_and(|(ls, le)| scan >= ls && scan <= le) {
                Some(hl_bg)
            } else {
                None
            };
            finish_line(out, j, cols, has_right_border, eof_bg);
            for k in (i + 1)..(win.top + win.rows) {
                let _ = write!(out, "\x1b[{};{}H", k + 1, win.left + 1);
                finish_line(out, 0, cols, has_right_border, None);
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
    let cur_line = buf.text[..win.point.min(buf.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1;
    let ls = lnstart(buf, win.point);
    let cur_col = buf.text[ls..win.point.min(buf.len())].chars().count() + 1;

    let mod_mark = if buf.modified { " *" } else { "" };
    let left_part = format!(" {}{}", buf.display_name(), mod_mark);
    let right_part = format!("L{}:{} ", cur_line, cur_col);

    let bar_style = if is_current {
        "\x1b[0;30;47m"
    } else {
        "\x1b[0;38;5;248;48;5;238m"
    };
    let _ = write!(
        out,
        "\x1b[{};{}H{}",
        win.top + win.rows + 1,
        win.left + 1,
        bar_style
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
            out.push(' ');
            written += 1;
        }
        out.push_str(&right_part);
    } else {
        while written < cols {
            out.push(' ');
            written += 1;
        }
    }

    if has_right_border {
        out.push_str("\x1b[0;90m│");
    }
    out.push_str("\x1b[0m");
}

fn write_clipped(out: &mut String, text: &str, start_col: usize, max_col: usize) -> usize {
    let mut col = start_col;
    for ch in text.chars() {
        let w = char_width(ch, col, 4);
        if col + w > max_col {
            break;
        }
        out.push(ch);
        col += w;
    }
    col - start_col
}

fn render_overlay_header(out: &mut String, row: usize, cols: usize, title: &str) {
    let _ = write!(out, "\x1b[{};1H\x1b[7m", row);
    let written = write_clipped(out, title, 0, cols);
    for _ in written..cols {
        out.push(' ');
    }
    out.push_str("\x1b[0m");
}

pub fn render_msgline(out: &mut String, rows: usize, cols: usize, msg: &str) {
    let _ = write!(out, "\x1b[{};1H\x1b[0;1m", rows);
    write_clipped(out, msg, 0, cols);
    out.push_str("\x1b[K\x1b[0m");
}

pub fn render_completions(out: &mut String, rows: usize, cols: usize, items: &[String]) {
    if items.is_empty() || rows < 4 || cols < 4 {
        return;
    }

    let dir_prefix = items
        .first()
        .and_then(|s| {
            s.strip_suffix('/')
                .unwrap_or(s)
                .rfind('/')
                .map(|i| &s[..=i])
        })
        .filter(|p| items.iter().all(|s| s.starts_with(p)))
        .unwrap_or("");
    let labels: Vec<&str> = items
        .iter()
        .map(|s| s.strip_prefix(dir_prefix).unwrap_or(s))
        .collect();

    let max_label = labels
        .iter()
        .map(|s| s.chars().fold(0, |w, ch| w + char_width(ch, w, 4)))
        .max()
        .unwrap_or(1);
    let col_w = (max_label + 2).min(cols);
    let num_cols = (cols / col_w).max(1);
    let total_rows = labels.len().div_ceil(num_cols);
    let shown_rows = total_rows.min((rows / 2).clamp(1, 12).min(rows.saturating_sub(3)));
    let truncated = total_rows > shown_rows;
    let start_row = rows.saturating_sub(1 + shown_rows);

    let header = if dir_prefix.is_empty() {
        format!(" Completions ({}) ", items.len())
    } else {
        format!(" Completions in {} ({}) ", dir_prefix, items.len())
    };
    render_overlay_header(out, start_row, cols, &header);

    for r in 0..shown_rows {
        let _ = write!(out, "\x1b[{};1H\x1b[0m", start_row + 1 + r);
        if truncated && r + 1 == shown_rows {
            let more = format!("  ... ({} more)", labels.len().saturating_sub(r * num_cols));
            out.push_str("\x1b[90m");
            write_clipped(out, &more, 0, cols);
            out.push_str("\x1b[K\x1b[0m");
            continue;
        }
        let mut line_col = 0;
        for c in 0..num_cols {
            let Some(&label) = labels.get(r * num_cols + c) else {
                break;
            };
            let is_dir = label.ends_with('/');
            if is_dir {
                out.push_str("\x1b[1;36m");
            }
            let cell_w = write_clipped(out, label, line_col, cols);
            if is_dir {
                out.push_str("\x1b[0m");
            }
            line_col += cell_w;
            if c + 1 < num_cols {
                for _ in 0..col_w
                    .saturating_sub(cell_w)
                    .min(cols.saturating_sub(line_col))
                {
                    out.push(' ');
                    line_col += 1;
                }
            }
        }
        out.push_str("\x1b[K\x1b[0m");
    }
}

#[derive(Clone)]
pub struct OverlayRow {
    pub left: String,
    pub right: String,
    pub dim: bool,
}

impl OverlayRow {
    pub fn plain(left: String) -> Self {
        Self {
            left,
            right: String::new(),
            dim: false,
        }
    }
}

pub struct Overlay {
    pub header: String,
    pub rows: Vec<OverlayRow>,
    pub selected: usize,
}

pub fn render_overlay(out: &mut String, rows: usize, cols: usize, ov: &Overlay) {
    if ov.rows.is_empty() || rows < 4 || cols < 8 {
        return;
    }

    let pad = usize::from(rows >= 5);
    let shown_rows = ov
        .rows
        .len()
        .min((rows / 2).clamp(1, 14).min(rows.saturating_sub(3 + pad)));
    let scroll = (ov.selected + 1).saturating_sub(shown_rows);
    let start_row = rows.saturating_sub(1 + pad + shown_rows);

    render_overlay_header(out, start_row, cols, &ov.header);
    if pad == 1 {
        let _ = write!(out, "\x1b[{};1H\x1b[0m\x1b[K", start_row + 1);
    }

    for r in 0..shown_rows {
        let idx = scroll + r;
        let row = &ov.rows[idx];
        let style = if idx == ov.selected {
            "\x1b[7m"
        } else if row.dim {
            "\x1b[0;90m"
        } else {
            "\x1b[0m"
        };
        let _ = write!(out, "\x1b[{};1H{}", start_row + 1 + pad + r, style);
        if row.right.is_empty() {
            let col = write_clipped(out, &row.left, 0, cols);
            for _ in col..cols {
                out.push(' ');
            }
        } else {
            let col = write_clipped(out, &row.left, 0, cols.saturating_sub(row.right.len() + 1));
            if cols > col + row.right.len() {
                for _ in 0..(cols - col - row.right.len()) {
                    out.push(' ');
                }
                out.push_str(&row.right);
            } else {
                for _ in col..cols {
                    out.push(' ');
                }
            }
        }
        out.push_str("\x1b[0m");
    }
}

fn find_matching_bracket(bytes: &[u8], point: usize) -> Option<(usize, usize)> {
    const MAX_SCAN: usize = 65_536;
    let classify = |b: u8| -> Option<(u8, bool)> {
        match b {
            b'(' => Some((b')', true)),
            b'[' => Some((b']', true)),
            b'{' => Some((b'}', true)),
            b')' => Some((b'(', false)),
            b']' => Some((b'[', false)),
            b'}' => Some((b'{', false)),
            _ => None,
        }
    };

    let (pos, open, target, forward) =
        if let Some((t, fwd)) = bytes.get(point).copied().and_then(classify) {
            (point, bytes[point], t, fwd)
        } else if point > 0 {
            let b = bytes[point - 1];
            let (t, fwd) = classify(b)?;
            if fwd {
                return None;
            }
            (point - 1, b, t, false)
        } else {
            return None;
        };

    let mut depth = 0usize;
    if forward {
        let limit = bytes.len().min(pos + MAX_SCAN);
        for (i, &byte) in bytes.iter().enumerate().take(limit).skip(pos + 1) {
            if byte == open {
                depth += 1;
            } else if byte == target {
                if depth == 0 {
                    return Some((pos, i));
                }
                depth -= 1;
            }
        }
    } else {
        let start = pos.saturating_sub(MAX_SCAN);
        for (i, &byte) in bytes[..pos].iter().enumerate().skip(start).rev() {
            if byte == open {
                depth += 1;
            } else if byte == target {
                if depth == 0 {
                    return Some((i, pos));
                }
                depth -= 1;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_nested_brackets() {
        let s = b"fn foo(a: [usize; 2]) { bar() }";
        assert_eq!(find_matching_bracket(s, 6), Some((6, 20)));
        assert_eq!(find_matching_bracket(s, 20), Some((6, 20)));
        assert_eq!(find_matching_bracket(s, 21), Some((6, 20))); // cursor right after ')'
        assert_eq!(find_matching_bracket(s, 22), Some((22, 30)));
        assert_eq!(find_matching_bracket(s, 0), None);
    }

    #[test]
    fn ghost_text_wraps_and_respects_window_bottom() {
        let mut buf = Buffer::new(1, "test.txt".to_string(), None);
        buf.text = "hi\nnext".to_string();
        let mut win = Window::new(1, 0, 0, 3, 6);
        win.point = 2; // end of "hi"

        let mut out = String::new();
        render_window(&mut out, &mut win, &buf, true, 6, Some("12345678"), false);

        // Cursor stays at the start of ghost text
        assert_eq!((win.row, win.col), (0, 2));
        // Wrapped ghost text continues on row 2 (1-based) and "next" shifts to row 3
        assert!(out.contains("1234"));
        assert!(out.contains("\x1b[2;1H\x1b[0;38;5;244m\x1b[48;5;236m5678"));
        assert!(out.contains("\x1b[3;1H"));
        assert!(out.contains("next"));

        // Ghost text longer than remaining window height stops before modeline
        // and still advances epage past point so no spurious reframe occurs.
        let mut win2 = Window::new(1, 0, 0, 2, 6);
        win2.point = 2;
        let mut out2 = String::new();
        render_window(
            &mut out2,
            &mut win2,
            &buf,
            true,
            6,
            Some("1234567890abcdef"),
            false,
        );
        assert!(out2.contains("\x1b[2;1H\x1b[0;38;5;244m\x1b[48;5;236m567890"));
        assert!(!out2.contains("abcdef"));
        assert!(win2.epage > win2.point);
    }
}
