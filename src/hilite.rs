#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Default,
    Symbol,
    Digits,
    LineComment,
    BlockComment,
    DoubleString,
    SingleString,
}

impl Token {
    pub fn ansi(self) -> &'static str {
        match self {
            Token::Default => "\x1b[0;36m",
            Token::Symbol => "\x1b[0;37m",
            Token::Digits => "\x1b[0;33m",
            Token::LineComment | Token::BlockComment => "\x1b[0;32m",
            Token::DoubleString | Token::SingleString => "\x1b[0;33m",
        }
    }
}

pub struct Highlighter {
    state: Token,
    next_state: Token,
    skip_count: usize,
}

impl Highlighter {
    pub fn new() -> Self {
        Self {
            state: Token::Default,
            next_state: Token::Default,
            skip_count: 0,
        }
    }

    pub fn scan_to(&mut self, text: &str, target: usize) {
        self.state = Token::Default;
        self.next_state = Token::Default;
        self.skip_count = 0;

        let bytes = text.as_bytes();
        let limit = target.min(bytes.len());
        let mut i = 0;
        while i < limit {
            let b = bytes[i];
            let next = bytes.get(i + 1).copied().unwrap_or(0);
            self.step(b, next);
            i += 1;
        }
    }

    pub fn step(&mut self, c_now: u8, c_next: u8) -> Token {
        if self.skip_count > 0 {
            self.skip_count -= 1;
            return self.state;
        }

        self.state = self.next_state;

        if self.state == Token::Default && c_now == b'/' && c_next == b'*' {
            self.skip_count = 1;
            self.state = Token::BlockComment;
            self.next_state = Token::BlockComment;
            return Token::BlockComment;
        }

        if self.state == Token::BlockComment && c_now == b'*' && c_next == b'/' {
            self.skip_count = 1;
            self.next_state = Token::Default;
            return Token::BlockComment;
        }

        if self.state == Token::Default && c_now == b'/' && c_next == b'/' {
            self.skip_count = 1;
            self.state = Token::LineComment;
            self.next_state = Token::LineComment;
            return Token::LineComment;
        }

        if self.state == Token::LineComment && c_now == b'\n' {
            self.next_state = Token::Default;
            return Token::Default;
        }

        if self.state == Token::Default && c_now == b'"' {
            self.next_state = Token::DoubleString;
            return Token::DoubleString;
        }

        if self.state == Token::DoubleString && c_now == b'\\' {
            self.skip_count = 1;
            self.next_state = Token::DoubleString;
            return Token::DoubleString;
        }

        if self.state == Token::DoubleString && c_now == b'"' {
            self.next_state = Token::Default;
            return Token::DoubleString;
        }

        if self.state == Token::Default && c_now == b'\'' {
            self.next_state = Token::SingleString;
            return Token::SingleString;
        }

        if self.state == Token::SingleString && c_now == b'\\' {
            self.skip_count = 1;
            self.next_state = Token::SingleString;
            return Token::SingleString;
        }

        if self.state == Token::SingleString && c_now == b'\'' {
            self.next_state = Token::Default;
            return Token::SingleString;
        }

        if self.state != Token::Default {
            self.next_state = self.state;
            return self.state;
        }

        if c_now.is_ascii_digit() {
            self.next_state = Token::Default;
            self.state = Token::Digits;
            return Token::Digits;
        }

        if is_symbol(c_now) {
            self.next_state = Token::Default;
            self.state = Token::Symbol;
            return Token::Symbol;
        }

        self.next_state = self.state;
        self.state
    }
}

fn is_symbol(c: u8) -> bool {
    matches!(
        c,
        b'{' | b'}'
            | b'['
            | b']'
            | b'('
            | b')'
            | b'!'
            | b'\''
            | b'$'
            | b'%'
            | b'^'
            | b'&'
            | b'*'
            | b'-'
            | b'+'
            | b'='
            | b':'
            | b';'
            | b'@'
            | b'~'
            | b'#'
            | b'<'
            | b'>'
            | b','
            | b'.'
            | b'?'
            | b'/'
            | b'\\'
            | b'|'
    )
}
