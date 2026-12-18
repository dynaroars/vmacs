#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabConfig {
    pub width: usize,
    pub hard_tab: bool,
}

impl TabConfig {
    pub fn from_filename(name: &str) -> Self {
        let base = name.rsplit('/').next().unwrap_or(name);
        if matches!(base, "Makefile" | "makefile" | "GNUmakefile") {
            return Self {
                width: 8,
                hard_tab: true,
            };
        }
        let ext = match base.rsplit_once('.') {
            Some((_, e)) => e.to_ascii_lowercase(),
            None => {
                return Self {
                    width: 4,
                    hard_tab: false,
                };
            }
        };
        match ext.as_str() {
            "mk" => Self {
                width: 8,
                hard_tab: true,
            },
            "go" => Self {
                width: 4,
                hard_tab: true,
            },
            "md" | "markdown" | "yaml" | "yml" | "json" | "html" | "htm" | "xhtml" | "xml"
            | "svg" | "css" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "rb" | "tex"
            | "ltx" | "typ" => Self {
                width: 2,
                hard_tab: false,
            },
            _ => Self {
                width: 4,
                hard_tab: false,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Plain,
    Markdown,
    Html,
    LaTeX,
    Typst,
    Rust,
    CLike,
    Script,
}

impl Lang {
    pub fn comment_delimiters(name: &str) -> (&'static str, &'static str) {
        let base = name.rsplit('/').next().unwrap_or(name);
        if matches!(base, "Makefile" | "makefile" | "GNUmakefile" | "Dockerfile") {
            return ("#", "");
        }
        let ext = match base.rsplit_once('.') {
            Some((_, e)) => e.to_ascii_lowercase(),
            None => return ("#", ""),
        };
        match ext.as_str() {
            "rs" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "js" | "mjs" | "cjs"
            | "ts" | "tsx" | "jsx" | "java" | "go" | "zig" | "cs" | "swift" | "kt" | "typ" => {
                ("//", "")
            }
            "tex" | "ltx" => ("%", ""),
            "html" | "htm" | "xhtml" | "xml" | "svg" | "md" | "markdown" => ("<!--", "-->"),
            "css" => ("/*", "*/"),
            "sql" | "lua" | "hs" => ("--", ""),
            "el" | "lisp" | "scm" | "clj" => (";", ""),
            _ => ("#", ""),
        }
    }

    pub fn from_filename(name: &str) -> Self {
        let base = name.rsplit('/').next().unwrap_or(name);
        if matches!(base, "Makefile" | "makefile" | "GNUmakefile" | "Dockerfile") {
            return Lang::Script;
        }
        let ext = match base.rsplit_once('.') {
            Some((_, e)) => e.to_ascii_lowercase(),
            None => return Lang::Plain,
        };
        match ext.as_str() {
            "md" | "markdown" => Lang::Markdown,
            "html" | "htm" | "xhtml" | "xml" | "svg" => Lang::Html,
            "tex" | "ltx" => Lang::LaTeX,
            "typ" => Lang::Typst,
            "rs" => Lang::Rust,
            "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "js" | "mjs" | "cjs" | "ts"
            | "tsx" | "jsx" | "java" | "go" | "zig" | "cs" | "swift" | "kt" => Lang::CLike,
            "py" | "sh" | "bash" | "zsh" | "rb" | "pl" | "toml" | "yaml" | "yml" | "ini"
            | "conf" | "mk" => Lang::Script,
            _ => Lang::Plain,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Default,
    Keyword,
    String,
    Number,
    Comment,
    Heading,
    Code,
    Reference,
    Todo,
    Done,
}

impl Token {
    pub fn ansi(self, light_bg: bool) -> &'static str {
        if light_bg {
            match self {
                Token::Default => "\x1b[0m",
                Token::Keyword => "\x1b[0;38;5;90m",
                Token::String | Token::Code => "\x1b[0;38;5;28m",
                Token::Number => "\x1b[0;38;5;130m",
                Token::Comment => "\x1b[0;38;5;242m",
                Token::Heading => "\x1b[0;1;38;5;25m",
                Token::Reference => "\x1b[0;38;5;30m",
                Token::Todo => "\x1b[0;1;38;5;160m",
                Token::Done => "\x1b[0;1;38;5;28m",
            }
        } else {
            match self {
                Token::Default => "\x1b[0m",
                Token::Keyword => "\x1b[0;35m",
                Token::String | Token::Code => "\x1b[0;32m",
                Token::Number => "\x1b[0;33m",
                Token::Comment => "\x1b[0;90m",
                Token::Heading => "\x1b[0;1;36m",
                Token::Reference => "\x1b[0;36m",
                Token::Todo => "\x1b[0;1;31m",
                Token::Done => "\x1b[0;1;32m",
            }
        }
    }
}

fn paint(out: &mut Option<&mut [Token]>, range: std::ops::Range<usize>, tok: Token) {
    if let Some(buf) = out.as_deref_mut() {
        buf[range].fill(tok);
    }
}

fn paint_all(out: &mut Option<&mut [Token]>, tok: Token) {
    if let Some(buf) = out.as_deref_mut() {
        buf.fill(tok);
    }
}

fn highlight_line(lang: Lang, line: &str, out: Option<&mut [Token]>, state: &mut usize) {
    match lang {
        Lang::Markdown => highlight_markdown_line(line, out, state),
        Lang::Html => highlight_html_line(line, out, state),
        Lang::Typst => highlight_typst_line(line, out, state),
        Lang::Rust => highlight_code_line(line, out, state, true),
        Lang::CLike => highlight_code_line(line, out, state, false),
        Lang::LaTeX => {
            if let Some(out) = out {
                highlight_latex_line(line, out);
            }
        }
        Lang::Script => {
            if let Some(out) = out {
                highlight_script_line(line, out);
            }
        }
        Lang::Plain => {}
    }
}

pub fn highlight_slice(lang: Lang, full_text: &str, start: usize, end: usize) -> Vec<Token> {
    let slice = &full_text[start..end];
    let mut tokens = vec![Token::Default; slice.len()];
    if lang == Lang::Plain || slice.is_empty() {
        return tokens;
    }

    let mut state = 0usize;
    if start > 0
        && matches!(
            lang,
            Lang::Markdown | Lang::Html | Lang::Typst | Lang::Rust | Lang::CLike
        )
    {
        for line in full_text[..start].split('\n') {
            highlight_line(lang, line, None, &mut state);
        }
    }

    let mut line_start = 0;
    while line_start < slice.len() {
        let line_end = match slice[line_start..].find('\n') {
            Some(rel) => line_start + rel,
            None => slice.len(),
        };
        let line = &slice[line_start..line_end];
        let out = &mut tokens[line_start..line_end];
        highlight_line(lang, line, Some(out), &mut state);

        line_start = if line_end < slice.len() {
            line_end + 1
        } else {
            slice.len()
        };
    }

    tokens
}

fn highlight_markdown_line(line: &str, mut out: Option<&mut [Token]>, state: &mut usize) {
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") {
        *state = usize::from(*state == 0);
        paint_all(&mut out, Token::Code);
        return;
    }
    if *state != 0 {
        paint_all(&mut out, Token::Code);
        return;
    }
    let Some(out) = out else { return };
    if trimmed.starts_with('#') {
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes).is_none_or(|&b| b == b' ') {
            out.fill(Token::Heading);
            let indent = line.len() - trimmed.len();
            let body_start = indent + hashes + usize::from(trimmed.len() > hashes);
            if body_start < line.len() {
                let body = &line[body_start..];
                if body == "TODO" || body.starts_with("TODO ") {
                    out[body_start..body_start + 4].fill(Token::Todo);
                } else if body == "DONE" || body.starts_with("DONE ") {
                    out[body_start..body_start + 4].fill(Token::Done);
                    if body_start + 4 < out.len() {
                        out[body_start + 4..].fill(Token::Comment);
                    }
                } else if body == "DROP" || body.starts_with("DROP ") {
                    out[body_start..].fill(Token::Comment);
                }
            }
            return;
        }
    }
    if trimmed.starts_with('>') {
        out.fill(Token::Comment);
        return;
    }

    let bytes = line.as_bytes();
    let indent = bytes.len() - trimmed.len();
    if trimmed.starts_with("* ") || trimmed.starts_with("- ") || trimmed.starts_with("+ ") {
        out[indent] = Token::Keyword;
        let rest = &bytes[indent + 2..];
        if rest.len() >= 3
            && rest[0] == b'['
            && rest[2] == b']'
            && rest.get(3).is_none_or(|&b| b == b' ' || b == b'\t')
        {
            match rest[1] {
                b' ' => out[indent + 2..indent + 5].fill(Token::Todo),
                b'x' | b'X' => {
                    out[indent + 2..indent + 5].fill(Token::Done);
                    if indent + 5 < out.len() {
                        out[indent + 5..].fill(Token::Comment);
                    }
                    return;
                }
                _ => {}
            }
        }
    }

    // Inline code spans: `...`
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`'
            && let Some(close_rel) = bytes[i + 1..].iter().position(|&b| b == b'`')
        {
            let end = i + 1 + close_rel + 1;
            out[i..end].fill(Token::Code);
            i = end;
            continue;
        }
        i += 1;
    }
}

fn highlight_code_line(
    line: &str,
    mut out: Option<&mut [Token]>,
    state: &mut usize,
    is_rust: bool,
) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    // C/C++ preprocessor directive at start of line
    if *state == 0 && !is_rust && line.trim_start().starts_with('#') {
        let start = len - line.trim_start().len();
        let mut end = start + 1;
        while end < len && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
            end += 1;
        }
        paint(&mut out, start..end, Token::Keyword);
        i = end;
    }

    while i < len {
        if *state != 0 {
            if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                paint(&mut out, i..i + 2, Token::Comment);
                *state = 0;
                i += 2;
            } else {
                paint(&mut out, i..i + 1, Token::Comment);
                i += 1;
            }
            continue;
        }

        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            paint(&mut out, i..i + 2, Token::Comment);
            *state = 1;
            i += 2;
            continue;
        }

        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            paint(&mut out, i..len, Token::Comment);
            break;
        }

        if bytes[i] == b'"' {
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            paint(&mut out, start..i, Token::String);
            continue;
        }

        if bytes[i] == b'\'' {
            if let Some(end) = match_char_literal(bytes, i, is_rust) {
                paint(&mut out, i..end, Token::String);
                i = end;
                continue;
            }
            // In Rust, lifetimes/labels like 'a or 'outer
            if is_rust
                && i + 1 < len
                && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_')
            {
                let start = i;
                i += 2;
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                paint(&mut out, start..i, Token::Keyword);
                continue;
            }
            i += 1;
            continue;
        }

        if bytes[i].is_ascii_digit()
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            let start = i;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
            {
                i += 1;
            }
            paint(&mut out, start..i, Token::Number);
            continue;
        }

        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &line[start..i];
            if is_code_keyword(word, is_rust) {
                paint(&mut out, start..i, Token::Keyword);
            }
            continue;
        }

        i += 1;
    }
}

fn match_char_literal(bytes: &[u8], start: usize, is_rust: bool) -> Option<usize> {
    let len = bytes.len();
    if start + 2 >= len {
        return None;
    }
    if bytes[start + 1] == b'\\' {
        // Escape sequence like '\n', '\'', '\x1b', '\u{...}'
        let mut j = start + 2;
        if j < len {
            j += 1;
        }
        while j < len && j - start <= 12 {
            if bytes[j] == b'\'' {
                return Some(j + 1);
            }
            j += 1;
        }
        return None;
    }
    if is_rust {
        // Single UTF-8 char followed immediately by '\''
        let s = std::str::from_utf8(&bytes[start + 1..]).ok()?;
        let ch = s.chars().next()?;
        let close = start + 1 + ch.len_utf8();
        if bytes.get(close) == Some(&b'\'') {
            return Some(close + 1);
        }
        None
    } else {
        // C-like single-quoted string/char on same line
        let mut j = start + 1;
        while j < len {
            if bytes[j] == b'\\' && j + 1 < len {
                j += 2;
            } else if bytes[j] == b'\'' {
                return Some(j + 1);
            } else {
                j += 1;
            }
        }
        None
    }
}

fn highlight_script_line(line: &str, out: &mut [Token]) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        if bytes[i] == b'#' {
            out[i..len].fill(Token::Comment);
            break;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else if bytes[i] == quote {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            out[start..i].fill(Token::String);
            continue;
        }
        if bytes[i].is_ascii_digit()
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.') {
                i += 1;
            }
            out[start..i].fill(Token::Number);
            continue;
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &line[start..i];
            if is_script_keyword(word) {
                out[start..i].fill(Token::Keyword);
            }
            continue;
        }
        i += 1;
    }
}

fn is_code_keyword(w: &str, is_rust: bool) -> bool {
    if is_rust {
        matches!(
            w,
            "as" | "async"
                | "await"
                | "break"
                | "const"
                | "continue"
                | "crate"
                | "dyn"
                | "else"
                | "enum"
                | "extern"
                | "false"
                | "fn"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "pub"
                | "ref"
                | "return"
                | "self"
                | "Self"
                | "static"
                | "struct"
                | "super"
                | "trait"
                | "true"
                | "type"
                | "unsafe"
                | "use"
                | "where"
                | "while"
        )
    } else {
        matches!(
            w,
            "auto"
                | "break"
                | "case"
                | "char"
                | "class"
                | "const"
                | "continue"
                | "default"
                | "defer"
                | "do"
                | "double"
                | "else"
                | "enum"
                | "export"
                | "extern"
                | "false"
                | "float"
                | "for"
                | "func"
                | "function"
                | "go"
                | "goto"
                | "if"
                | "import"
                | "inline"
                | "int"
                | "interface"
                | "let"
                | "long"
                | "namespace"
                | "new"
                | "null"
                | "nullptr"
                | "package"
                | "private"
                | "protected"
                | "public"
                | "return"
                | "short"
                | "signed"
                | "sizeof"
                | "static"
                | "struct"
                | "switch"
                | "template"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "typedef"
                | "typename"
                | "union"
                | "unsigned"
                | "using"
                | "var"
                | "virtual"
                | "void"
                | "volatile"
                | "while"
        )
    }
}

fn is_script_keyword(w: &str) -> bool {
    matches!(
        w,
        "and"
            | "as"
            | "assert"
            | "async"
            | "await"
            | "break"
            | "case"
            | "class"
            | "continue"
            | "def"
            | "del"
            | "do"
            | "done"
            | "elif"
            | "else"
            | "esac"
            | "except"
            | "export"
            | "false"
            | "False"
            | "fi"
            | "finally"
            | "for"
            | "from"
            | "function"
            | "if"
            | "import"
            | "in"
            | "is"
            | "lambda"
            | "local"
            | "None"
            | "not"
            | "or"
            | "pass"
            | "raise"
            | "return"
            | "then"
            | "true"
            | "True"
            | "try"
            | "while"
            | "with"
            | "yield"
    )
}

fn highlight_latex_line(line: &str, out: &mut [Token]) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        // Comment: unescaped '%' to end of line
        if bytes[i] == b'%' {
            out[i..].fill(Token::Comment);
            return;
        }
        // Control sequence: \command or \<symbol>
        if bytes[i] == b'\\' {
            let start = i;
            i += 1;
            if i < len && bytes[i].is_ascii_alphabetic() {
                while i < len && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'*') {
                    i += 1;
                }
                let cmd = &line[start..i];
                let tok = if matches!(
                    cmd,
                    "\\part"
                        | "\\part*"
                        | "\\chapter"
                        | "\\chapter*"
                        | "\\section"
                        | "\\section*"
                        | "\\subsection"
                        | "\\subsection*"
                        | "\\subsubsection"
                        | "\\subsubsection*"
                        | "\\paragraph"
                        | "\\title"
                ) {
                    Token::Heading
                } else {
                    Token::Keyword
                };
                out[start..i].fill(tok);
            } else if i < len {
                // Escaped single char like \%, \$, \\, \{
                i += 1;
                out[start..i].fill(Token::Keyword);
            } else {
                out[start] = Token::Keyword;
            }
            continue;
        }
        // Inline/display math: $...$ or $$...$$
        if bytes[i] == b'$' {
            let start = i;
            let dbl = i + 1 < len && bytes[i + 1] == b'$';
            i += if dbl { 2 } else { 1 };
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else if bytes[i] == b'$' {
                    if dbl && i + 1 < len && bytes[i + 1] == b'$' {
                        i += 2;
                        break;
                    } else if !dbl {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                } else {
                    i += 1;
                }
            }
            out[start..i].fill(Token::Number);
            continue;
        }
        i += 1;
    }
}

fn find_closing_ticks(bytes: &[u8], from: usize, needed: usize) -> Option<usize> {
    let mut i = from;
    let len = bytes.len();
    while i < len {
        if bytes[i] == b'`' {
            let start = i;
            while i < len && bytes[i] == b'`' {
                i += 1;
            }
            if i - start >= needed {
                return Some(start + needed);
            }
        } else {
            i += 1;
        }
    }
    None
}

fn highlight_typst_line(line: &str, mut out: Option<&mut [Token]>, fence_ticks: &mut usize) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    if *fence_ticks > 0 {
        if let Some(close_end) = find_closing_ticks(bytes, 0, *fence_ticks) {
            paint(&mut out, 0..close_end, Token::Code);
            *fence_ticks = 0;
            i = close_end;
        } else {
            paint_all(&mut out, Token::Code);
            return;
        }
    } else {
        // Typst headings: = Heading, == Subheading, etc.
        let trimmed = line.trim_start();
        if trimmed.starts_with('=') {
            let eqs = trimmed.bytes().take_while(|&b| b == b'=').count();
            if eqs >= 1 && trimmed.as_bytes().get(eqs).is_some_and(|&b| b == b' ') {
                paint_all(&mut out, Token::Heading);
                return;
            }
        }
    }

    while i < len {
        // Escaped character: \x
        if bytes[i] == b'\\' && i + 1 < len && bytes[i + 1].is_ascii() {
            i += 2;
            continue;
        }
        // Auto-link URL: http://... or https://... (not a // comment)
        if (bytes[i..].starts_with(b"http://") || bytes[i..].starts_with(b"https://"))
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            while i < len
                && !bytes[i].is_ascii_whitespace()
                && !matches!(bytes[i], b')' | b']' | b'}' | b'>' | b'"' | b'\'')
            {
                i += 1;
            }
            continue;
        }
        // Line comment: //
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            paint(&mut out, i..len, Token::Comment);
            return;
        }
        // Inline block comment: /* ... */
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            if i + 1 < len {
                i += 2;
            } else {
                i = len;
            }
            paint(&mut out, start..i, Token::Comment);
            continue;
        }
        // Raw code: `...`, `` (empty), or ```...``` (3+ backticks, inline or multi-line)
        if bytes[i] == b'`' {
            let start = i;
            while i < len && bytes[i] == b'`' {
                i += 1;
            }
            let ticks = i - start;
            if ticks >= 3 {
                if let Some(close_end) = find_closing_ticks(bytes, i, ticks) {
                    paint(&mut out, start..close_end, Token::Code);
                    i = close_end;
                } else {
                    paint(&mut out, start..len, Token::Code);
                    *fence_ticks = ticks;
                    return;
                }
            } else if ticks == 2 {
                paint(&mut out, start..i, Token::Code);
            } else {
                while i < len && bytes[i] != b'`' {
                    i += 1;
                }
                if i < len {
                    i += 1;
                }
                paint(&mut out, start..i, Token::Code);
            }
            continue;
        }
        // Math span: $...$
        if bytes[i] == b'$' {
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else if bytes[i] == b'$' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            paint(&mut out, start..i, Token::Number);
            continue;
        }
        // String literal: "..."
        if bytes[i] == b'"' {
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            paint(&mut out, start..i, Token::String);
            continue;
        }
        // Code expression / keyword: #ident (e.g. #set, #show, #let, #import, #figure)
        if bytes[i] == b'#' {
            let start = i;
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-')
            {
                i += 1;
            }
            if i > start + 1 {
                paint(&mut out, start..i, Token::Keyword);
            }
            continue;
        }
        // Citation / reference: @label (e.g. @smith2020, @fig:overview)
        if bytes[i] == b'@' && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let start = i;
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric()
                    || matches!(bytes[i], b'_' | b'-' | b':' | b'.'))
            {
                i += 1;
            }
            while i > start + 1 && matches!(bytes[i - 1], b'.' | b':') {
                i -= 1;
            }
            if i > start + 1 {
                paint(&mut out, start..i, Token::Reference);
            }
            continue;
        }
        i += 1;
    }
}

fn highlight_html_line(line: &str, mut out: Option<&mut [Token]>, state: &mut usize) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    if *state != 0 {
        if let Some(rel) = line.find("-->") {
            let end = rel + 3;
            paint(&mut out, 0..end, Token::Comment);
            *state = 0;
            i = end;
        } else {
            paint_all(&mut out, Token::Comment);
            return;
        }
    }

    while i < len {
        // HTML comment: <!-- ... -->
        if i + 3 < len && &bytes[i..i + 4] == b"<!--" {
            if let Some(rel) = line[i + 4..].find("-->") {
                let end = i + 4 + rel + 3;
                paint(&mut out, i..end, Token::Comment);
                i = end;
            } else {
                paint(&mut out, i..len, Token::Comment);
                *state = 1;
                return;
            }
            continue;
        }

        // Declaration: <!DOCTYPE ...>
        if i + 1 < len && bytes[i] == b'<' && bytes[i + 1] == b'!' {
            let start = i;
            let end = line[i..].find('>').map(|r| i + r + 1).unwrap_or(len);
            paint(&mut out, start..end, Token::Heading);
            i = end;
            continue;
        }

        // Tag: <tag attr="val"> or </tag> or <?xml ...?>
        if bytes[i] == b'<'
            && i + 1 < len
            && (bytes[i + 1].is_ascii_alphabetic() || matches!(bytes[i + 1], b'/' | b'?'))
        {
            let tag_start = i;
            i += 1;
            if i < len && matches!(bytes[i], b'/' | b'?') {
                i += 1;
            }
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b'_' | b':'))
            {
                i += 1;
            }
            paint(&mut out, tag_start..i, Token::Keyword);

            while i < len {
                if bytes[i] == b'>' {
                    paint(&mut out, i..i + 1, Token::Keyword);
                    i += 1;
                    break;
                }
                if i + 1 < len && matches!(bytes[i], b'/' | b'?') && bytes[i + 1] == b'>' {
                    paint(&mut out, i..i + 2, Token::Keyword);
                    i += 2;
                    break;
                }
                if bytes[i] == b'"' || bytes[i] == b'\'' {
                    let quote = bytes[i];
                    let s = i;
                    i += 1;
                    while i < len && bytes[i] != quote {
                        i += 1;
                    }
                    if i < len {
                        i += 1;
                    }
                    paint(&mut out, s..i, Token::String);
                    continue;
                }
                if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
                    let s = i;
                    while i < len
                        && (bytes[i].is_ascii_alphanumeric()
                            || matches!(bytes[i], b'-' | b'_' | b':'))
                    {
                        i += 1;
                    }
                    paint(&mut out, s..i, Token::Number);
                    continue;
                }
                i += 1;
            }
            continue;
        }

        // Entity: &amp; &#x20;
        if bytes[i] == b'&' {
            let start = i;
            let mut j = i + 1;
            while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'#') {
                j += 1;
            }
            if j > start + 1 && j < len && bytes[j] == b';' {
                paint(&mut out, start..j + 1, Token::Number);
                i = j + 1;
                continue;
            }
        }

        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_highlights_tags_attrs_strings_comments_and_entities() {
        let doc = "<!DOCTYPE html>\n<!-- multi\nline -->\n<a href=\"/x\">Hi &amp; bye</a>";
        let toks = highlight_slice(Lang::Html, doc, 0, doc.len());
        assert_eq!(toks[0], Token::Heading); // <!DOCTYPE html>
        let comment_start = doc.find("<!--").unwrap();
        let comment_mid = doc.find("line").unwrap();
        assert_eq!(toks[comment_start], Token::Comment);
        assert_eq!(toks[comment_mid], Token::Comment);
        let tag_a = doc.find("<a").unwrap();
        assert_eq!(toks[tag_a], Token::Keyword);
        let attr = doc.find("href").unwrap();
        assert_eq!(toks[attr], Token::Number);
        let val = doc.find("\"/x\"").unwrap();
        assert_eq!(toks[val], Token::String);
        let text = doc.find("Hi").unwrap();
        assert_eq!(toks[text], Token::Default);
        let ent = doc.find("&amp;").unwrap();
        assert_eq!(toks[ent], Token::Number);
    }

    #[test]
    fn typst_urls_and_escapes_do_not_trigger_line_comments() {
        let doc =
            "See https://roars.dev#top and (http://example.com) #strong[hi] // note\n\\// literal";
        let toks = highlight_slice(Lang::Typst, doc, 0, doc.len());

        let url = doc.find("https://roars.dev#top").unwrap();
        assert!(
            toks[url..url + "https://roars.dev#top".len()]
                .iter()
                .all(|&t| t == Token::Default)
        );

        let http_url = doc.find("http://example.com").unwrap();
        assert!(
            toks[http_url..http_url + "http://example.com".len()]
                .iter()
                .all(|&t| t == Token::Default)
        );

        let kw = doc.find("#strong").unwrap();
        assert_eq!(toks[kw], Token::Keyword);

        let comment = doc.find("// note").unwrap();
        assert!(
            toks[comment..comment + "// note".len()]
                .iter()
                .all(|&t| t == Token::Comment)
        );

        let esc = doc.find("\\// literal").unwrap();
        assert!(toks[esc..].iter().all(|&t| t == Token::Default));
    }

    #[test]
    fn typst_highlights_at_citations() {
        let doc = "See @smith2020. Also (@fig:intro-1, @eq:1.2:) and @ref[p. 5].\nEmail a@b.com, \\@esc, \"@str\", `@code`, // @cmt";
        let toks = highlight_slice(Lang::Typst, doc, 0, doc.len());

        for cite in ["@smith2020", "@fig:intro-1", "@eq:1.2", "@ref"] {
            let pos = doc.find(cite).unwrap();
            assert!(
                toks[pos..pos + cite.len()]
                    .iter()
                    .all(|&t| t == Token::Reference),
                "expected {cite} to be Reference"
            );
        }
        // Trailing punctuation is not part of the citation
        let dot = doc.find("@smith2020.").unwrap() + "@smith2020".len();
        assert_eq!(toks[dot], Token::Default);
        let colon = doc.find("@eq:1.2:").unwrap() + "@eq:1.2".len();
        assert_eq!(toks[colon], Token::Default);
        let bracket = doc.find("@ref[p. 5]").unwrap() + "@ref".len();
        assert_eq!(toks[bracket], Token::Default);

        // Non-citations remain unaffected
        let email = doc.find("a@b.com").unwrap();
        assert!(
            toks[email..email + "a@b.com".len()]
                .iter()
                .all(|&t| t == Token::Default)
        );
        let esc = doc.find("\\@esc").unwrap();
        assert!(
            toks[esc..esc + "\\@esc".len()]
                .iter()
                .all(|&t| t == Token::Default)
        );
        let str_lit = doc.find("\"@str\"").unwrap();
        assert!(
            toks[str_lit..str_lit + "\"@str\"".len()]
                .iter()
                .all(|&t| t == Token::String)
        );
        let code = doc.find("`@code`").unwrap();
        assert!(
            toks[code..code + "`@code`".len()]
                .iter()
                .all(|&t| t == Token::Code)
        );
        let cmt = doc.find("// @cmt").unwrap();
        assert!(
            toks[cmt..cmt + "// @cmt".len()]
                .iter()
                .all(|&t| t == Token::Comment)
        );
    }

    #[test]
    fn typst_raw_blocks_inside_figures() {
        let doc = concat!(
            "#figure(```python\n",
            "def f():\n",
            "    return 1\n",
            "```, caption: [Inline open])\n",
            "Normal text #strong[after] @ref1\n",
            "#figure(\n",
            "  ```python x = 1```,\n",
            "  caption: [Single line],\n",
            ")\n",
            "More text #emph[ok]\n",
            "#figure(\n",
            "  ````markdown\n",
            "  ```python\n",
            "  x = 2\n",
            "  ```\n",
            "  ````,\n",
            "  caption: [Nested],\n",
            ")\n",
            "// ```python not a fence\n",
            "\"```\" #let y = 3\n",
        );
        let toks = highlight_slice(Lang::Typst, doc, 0, doc.len());

        // Mid-line open and mid-line close with trailing caption
        let fig = doc.find("#figure(```python").unwrap();
        assert_eq!(toks[fig], Token::Keyword);
        let py_open = doc.find("```python").unwrap();
        assert_eq!(toks[py_open], Token::Code);
        let def_f = doc.find("def f():").unwrap();
        assert!(
            toks[def_f..def_f + "def f():".len()]
                .iter()
                .all(|&t| t == Token::Code)
        );
        let cap1 = doc.find("caption: [Inline open]").unwrap();
        assert!(
            toks[cap1..cap1 + "caption: [Inline open]".len()]
                .iter()
                .all(|&t| t == Token::Default)
        );

        // Normal Typst highlighting resumes after the figure
        let after = doc.find("Normal text").unwrap();
        assert_eq!(toks[after], Token::Default);
        let strong = doc.find("#strong").unwrap();
        assert_eq!(toks[strong], Token::Keyword);
        let ref1 = doc.find("@ref1").unwrap();
        assert_eq!(toks[ref1], Token::Reference);

        // Single-line ```python x = 1``` does not leak fence state
        let oneline = doc.find("```python x = 1```").unwrap();
        assert!(
            toks[oneline..oneline + "```python x = 1```".len()]
                .iter()
                .all(|&t| t == Token::Code)
        );
        assert_eq!(toks[oneline + "```python x = 1```".len()], Token::Default);
        let emph = doc.find("#emph").unwrap();
        assert_eq!(toks[emph], Token::Keyword);

        // 4-backtick block containing 3-backtick lines
        let nested_x = doc.find("x = 2").unwrap();
        assert_eq!(toks[nested_x], Token::Code);
        let nested_cap = doc.find("caption: [Nested]").unwrap();
        assert_eq!(toks[nested_cap], Token::Default);

        // Comments and strings containing ``` do not open a fence
        let let_y = doc.find("#let").unwrap();
        assert_eq!(toks[let_y], Token::Keyword);

        // Slice starting mid-document (after figures) matches full-document tokens
        for anchor in ["Normal text", "def f():", "More text", "x = 2", "\"```\""] {
            let line_start = doc[..doc.find(anchor).unwrap()]
                .rfind('\n')
                .map_or(0, |p| p + 1);
            let sub = highlight_slice(Lang::Typst, doc, line_start, doc.len());
            assert_eq!(
                sub,
                toks[line_start..],
                "slice starting at {anchor:?} diverged from full highlight"
            );
        }
    }

    #[test]
    fn stateful_languages_match_full_highlight_from_any_line() {
        let cases: &[(Lang, &str)] = &[
            (Lang::Markdown, "# Title\n```rs\nlet x = 1;\n```\nAfter\n"),
            (Lang::Html, "<!-- multi\nline -->\n<p>hi</p>\n"),
            (
                Lang::Rust,
                "let s = \"/*\";\n/* multi\nline */\nfn main() {}\n",
            ),
            (
                Lang::CLike,
                "char c = '/'; /* block\ncomment */\nint x = 1;\n",
            ),
        ];
        for &(lang, doc) in cases {
            let full = highlight_slice(lang, doc, 0, doc.len());
            let mut offset = 0;
            while offset < doc.len() {
                let sub = highlight_slice(lang, doc, offset, doc.len());
                assert_eq!(sub, full[offset..], "{lang:?} diverged at byte {offset}");
                offset = match doc[offset..].find('\n') {
                    Some(rel) => offset + rel + 1,
                    None => doc.len(),
                };
            }
        }
    }

    #[test]
    fn token_ansi_resets_attributes() {
        for light_bg in [false, true] {
            for tok in [
                Token::Default,
                Token::Keyword,
                Token::String,
                Token::Number,
                Token::Comment,
                Token::Heading,
                Token::Code,
                Token::Reference,
                Token::Todo,
                Token::Done,
            ] {
                assert!(
                    tok.ansi(light_bg).starts_with("\x1b[0"),
                    "{tok:?} (light={light_bg}) ansi must start with SGR reset: {:?}",
                    tok.ansi(light_bg)
                );
            }
        }
    }
}
