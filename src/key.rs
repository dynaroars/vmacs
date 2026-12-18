use crate::term::{ReadByte, Terminal};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Ctrl(u8),
    Meta(char),
    Paste(String),
    Esc,
    Enter,
    Tab,
    BackTab,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    ScrollUp(usize, usize),
    ScrollDown(usize, usize),
    MouseClick(usize, usize),
    MouseIgnore,
    Resize,
    Timeout,
    Unknown,
}

fn read_char(term: &Terminal, first: u8) -> Option<char> {
    let len = match first {
        0..=0x7f => return Some(first as char),
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return None,
    };
    let mut bytes = [first; 4];
    for byte in &mut bytes[1..len] {
        let ReadByte::Byte(b) = term.read_continuation(20) else {
            return None;
        };
        *byte = b;
    }
    std::str::from_utf8(&bytes[..len]).ok()?.chars().next()
}

fn parse_csi(term: &Terminal) -> Key {
    let mut seq = [0u8; 32];
    let mut len = 0;

    while len < seq.len() {
        match term.read_continuation(25) {
            ReadByte::Byte(b) => {
                seq[len] = b;
                len += 1;
                if (0x40..=0x7E).contains(&b) {
                    break;
                }
            }
            _ => break,
        }
    }

    if len >= 6 && seq[0] == b'<' && matches!(seq[len - 1], b'M' | b'm') {
        if let Ok(body) = std::str::from_utf8(&seq[1..len - 1]) {
            let mut parts = body.split(';');
            if let (Some(btn), Some(col), Some(row)) = (
                parts.next().and_then(|s| s.parse::<u16>().ok()),
                parts.next().and_then(|s| s.parse::<usize>().ok()),
                parts.next().and_then(|s| s.parse::<usize>().ok()),
            ) {
                if seq[len - 1] == b'M' {
                    return match btn {
                        0 => Key::MouseClick(row.saturating_sub(1), col.saturating_sub(1)),
                        64 => Key::ScrollUp(row.saturating_sub(1), col.saturating_sub(1)),
                        65 => Key::ScrollDown(row.saturating_sub(1), col.saturating_sub(1)),
                        _ => Key::MouseIgnore,
                    };
                }
                return Key::MouseIgnore;
            }
        }
        return Key::MouseIgnore;
    }

    match &seq[..len] {
        b"A" => Key::Up,
        b"B" => Key::Down,
        b"C" => Key::Right,
        b"D" => Key::Left,
        b"H" | b"1~" | b"7~" => Key::Home,
        b"F" | b"4~" | b"8~" => Key::End,
        b"3~" => Key::Delete,
        b"5~" => Key::PageUp,
        b"6~" => Key::PageDown,
        b"Z" | b"9;2u" => Key::BackTab,
        // Bracketed paste start: ESC[200~ ... ESC[201~
        b"200~" => Key::Paste(read_bracketed_paste(term)),
        // CSI u / kitty encodings for Ctrl+Shift+- (Ctrl+_)
        b"95;5u" | b"95;6u" | b"45;6u" => Key::Ctrl(b'_'),
        _ => Key::Unknown,
    }
}

fn read_bracketed_paste(term: &Terminal) -> String {
    const END_SEQ: &[u8] = b"\x1b[201~";
    let mut raw = Vec::new();
    while let ReadByte::Byte(b) = term.read_continuation(-1) {
        raw.push(b);
        if raw.ends_with(END_SEQ) {
            raw.truncate(raw.len() - END_SEQ.len());
            break;
        }
    }
    normalize_paste(&String::from_utf8_lossy(&raw))
}

fn normalize_paste(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

fn parse_ss3(term: &Terminal) -> Key {
    match term.read_continuation(25) {
        ReadByte::Byte(b'H') => Key::Home,
        ReadByte::Byte(b'F') => Key::End,
        ReadByte::Byte(b'A') => Key::Up,
        ReadByte::Byte(b'B') => Key::Down,
        ReadByte::Byte(b'C') => Key::Right,
        ReadByte::Byte(b'D') => Key::Left,
        _ => Key::Unknown,
    }
}

fn parse_escape(term: &Terminal) -> Key {
    match term.read_continuation(50) {
        ReadByte::Timeout => Key::Esc,
        ReadByte::Resized => Key::Resize,
        ReadByte::Eof => Key::Esc,
        ReadByte::Byte(b'[') => parse_csi(term),
        ReadByte::Byte(b'O') => parse_ss3(term),
        ReadByte::Byte(0x1B) => Key::Esc,
        ReadByte::Byte(b) => read_char(term, b).map(Key::Meta).unwrap_or(Key::Unknown),
    }
}

pub fn read_key(term: &Terminal) -> Option<Key> {
    read_key_timeout(term, -1)
}

pub fn read_key_timeout(term: &Terminal, timeout_ms: i32) -> Option<Key> {
    match term.read_byte(timeout_ms) {
        ReadByte::Eof => None,
        ReadByte::Timeout => Some(Key::Timeout),
        ReadByte::Resized => Some(Key::Resize),
        ReadByte::Byte(b) => Some(match b {
            0x00 => Key::Ctrl(b' '),
            0x08 | 0x7F => Key::Backspace,
            0x09 => Key::Tab,
            0x0A | 0x0D => Key::Enter,
            0x1B => parse_escape(term),
            0x1F => Key::Ctrl(b'_'),
            1..=26 => Key::Ctrl(b'a' + b - 1),
            0x20..=0xff => read_char(term, b).map(Key::Char).unwrap_or(Key::Unknown),
            _ => Key::Unknown,
        }),
    }
}
