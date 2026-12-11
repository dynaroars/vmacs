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
            | "svg" | "css" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "rb" | "tex" | "ltx"
            | "typ" => Self {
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
                Token::Todo => "\x1b[0;1;31m",
                Token::Done => "\x1b[0;1;32m",
            }
        }
    }
}

fn scan_initial_block_state(lang: Lang, prefix: &str) -> bool {
    match lang {
        Lang::Plain | Lang::Script | Lang::LaTeX => false,
        Lang::Markdown | Lang::Typst => {
            let mut in_fence = false;
            for line in prefix.split('\n') {
                if line.trim_start().starts_with("```") {
                    in_fence = !in_fence;
                }
            }
            in_fence
        }
        Lang::Html => {
            let bytes = prefix.as_bytes();
            let mut i = 0;
            let mut in_comment = false;
            while i < bytes.len() {
                if in_comment {
                    if i + 2 < bytes.len() && &bytes[i..i + 3] == b"-->" {
                        in_comment = false;
                        i += 3;
                    } else {
                        i += 1;
                    }
                } else if i + 3 < bytes.len() && &bytes[i..i + 4] == b"<!--" {
                    in_comment = true;
                    i += 4;
                } else {
                    i += 1;
                }
            }
            in_comment
        }
        Lang::Rust | Lang::CLike => {
            let bytes = prefix.as_bytes();
            let mut i = 0;
            let mut in_block = false;
            while i < bytes.len() {
                if in_block {
                    if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        in_block = false;
                        i += 2;
                    } else {
                        i += 1;
                    }
                } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    in_block = true;
                    i += 2;
                } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
                    while i < bytes.len() && bytes[i] != b'\n' {
                        i += 1;
                    }
                } else if bytes[i] == b'"' {
                    i += 1;
                    while i < bytes.len() && bytes[i] != b'\n' {
                        if bytes[i] == b'\\' && i + 1 < bytes.len() {
                            i += 2;
                        } else if bytes[i] == b'"' {
                            i += 1;
                            break;
                        } else {
                            i += 1;
                        }
                    }
                } else {
                    i += 1;
                }
            }
            in_block
        }
    }
}

pub fn highlight_slice(lang: Lang, full_text: &str, start: usize, end: usize) -> Vec<Token> {
    let slice = &full_text[start..end];
    let mut tokens = vec![Token::Default; slice.len()];
    if lang == Lang::Plain || slice.is_empty() {
        return tokens;
    }

    let mut in_block = scan_initial_block_state(lang, &full_text[..start]);
    let mut line_start = 0;

    while line_start < slice.len() {
        let line_end = match slice[line_start..].find('\n') {
            Some(rel) => line_start + rel,
            None => slice.len(),
        };
        let line = &slice[line_start..line_end];
        let out = &mut tokens[line_start..line_end];

        match lang {
            Lang::Markdown => highlight_markdown_line(line, out, &mut in_block),
            Lang::Html => highlight_html_line(line, out, &mut in_block),
            Lang::LaTeX => highlight_latex_line(line, out),
            Lang::Typst => highlight_typst_line(line, out, &mut in_block),
            Lang::Rust => highlight_code_line(line, out, &mut in_block, true),
            Lang::CLike => highlight_code_line(line, out, &mut in_block, false),
            Lang::Script => highlight_script_line(line, out),
            Lang::Plain => {}
        }

        line_start = if line_end < slice.len() {
            line_end + 1
        } else {
            slice.len()
        };
    }

    tokens
}

fn highlight_markdown_line(line: &str, out: &mut [Token], in_fence: &mut bool) {
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") {
        *in_fence = !*in_fence;
        out.fill(Token::Code);
        return;
    }
    if *in_fence {
        out.fill(Token::Code);
        return;
    }
    if trimmed.starts_with('#') {
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes)
            && trimmed.as_bytes().get(hashes).is_none_or(|&b| b == b' ')
        {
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
        if bytes[i] == b'`' {
            if let Some(close_rel) = bytes[i + 1..].iter().position(|&b| b == b'`') {
                let end = i + 1 + close_rel + 1;
                out[i..end].fill(Token::Code);
                i = end;
                continue;
            }
        }
        i += 1;
    }
}

fn highlight_code_line(line: &str, out: &mut [Token], in_block: &mut bool, is_rust: bool) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    // C/C++ preprocessor directive at start of line
    if !*in_block && !is_rust && line.trim_start().starts_with('#') {
        let start = len - line.trim_start().len();
        let mut end = start + 1;
        while end < len && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
            end += 1;
        }
        out[start..end].fill(Token::Keyword);
        i = end;
    }

    while i < len {
        if *in_block {
            if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                out[i] = Token::Comment;
                out[i + 1] = Token::Comment;
                *in_block = false;
                i += 2;
            } else {
                out[i] = Token::Comment;
                i += 1;
            }
            continue;
        }

        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            out[i] = Token::Comment;
            out[i + 1] = Token::Comment;
            *in_block = true;
            i += 2;
            continue;
        }

        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            out[i..len].fill(Token::Comment);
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
            out[start..i].fill(Token::String);
            continue;
        }

        if bytes[i] == b'\'' {
            if let Some(end) = match_char_literal(bytes, i, is_rust) {
                out[i..end].fill(Token::String);
                i = end;
                continue;
            }
            // In Rust, lifetimes/labels like 'a or 'outer
            if is_rust && i + 1 < len && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_')
            {
                let start = i;
                i += 2;
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                out[start..i].fill(Token::Keyword);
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
            out[start..i].fill(Token::Number);
            continue;
        }

        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &line[start..i];
            if is_code_keyword(word, is_rust) {
                out[start..i].fill(Token::Keyword);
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
            "auto" | "break"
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
        "and" | "as"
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

fn highlight_typst_line(line: &str, out: &mut [Token], in_fence: &mut bool) {
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") {
        *in_fence = !*in_fence;
        out.fill(Token::Code);
        return;
    }
    if *in_fence {
        out.fill(Token::Code);
        return;
    }
    // Typst headings: = Heading, == Subheading, etc.
    if trimmed.starts_with('=') {
        let eqs = trimmed.bytes().take_while(|&b| b == b'=').count();
        if eqs >= 1 && trimmed.as_bytes().get(eqs).is_some_and(|&b| b == b' ') {
            out.fill(Token::Heading);
            return;
        }
    }

    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;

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
            out[i..].fill(Token::Comment);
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
            out[start..i].fill(Token::Comment);
            continue;
        }
        // Inline raw code: `...`
        if bytes[i] == b'`' {
            let start = i;
            i += 1;
            while i < len && bytes[i] != b'`' {
                i += 1;
            }
            if i < len {
                i += 1;
            }
            out[start..i].fill(Token::Code);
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
            out[start..i].fill(Token::Number);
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
            out[start..i].fill(Token::String);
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
                out[start..i].fill(Token::Keyword);
            }
            continue;
        }
        i += 1;
    }
}

fn highlight_html_line(line: &str, out: &mut [Token], in_comment: &mut bool) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    if *in_comment {
        if let Some(rel) = line.find("-->") {
            let end = rel + 3;
            out[..end].fill(Token::Comment);
            *in_comment = false;
            i = end;
        } else {
            out.fill(Token::Comment);
            return;
        }
    }

    while i < len {
        // HTML comment: <!-- ... -->
        if i + 3 < len && &bytes[i..i + 4] == b"<!--" {
            if let Some(rel) = line[i + 4..].find("-->") {
                let end = i + 4 + rel + 3;
                out[i..end].fill(Token::Comment);
                i = end;
            } else {
                out[i..].fill(Token::Comment);
                *in_comment = true;
                return;
            }
            continue;
        }

        // Declaration: <!DOCTYPE ...>
        if i + 1 < len && bytes[i] == b'<' && bytes[i + 1] == b'!' {
            let start = i;
            let end = line[i..].find('>').map(|r| i + r + 1).unwrap_or(len);
            out[start..end].fill(Token::Heading);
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
            out[tag_start..i].fill(Token::Keyword);

            while i < len {
                if bytes[i] == b'>' {
                    out[i] = Token::Keyword;
                    i += 1;
                    break;
                }
                if i + 1 < len && matches!(bytes[i], b'/' | b'?') && bytes[i + 1] == b'>' {
                    out[i..i + 2].fill(Token::Keyword);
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
                    out[s..i].fill(Token::String);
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
                    out[s..i].fill(Token::Number);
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
                out[start..=j].fill(Token::Number);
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
        let doc = "See https://roars.dev#top and (http://example.com) #strong[hi] // note\n\\// literal";
        let toks = highlight_slice(Lang::Typst, doc, 0, doc.len());

        let url = doc.find("https://roars.dev#top").unwrap();
        assert!(toks[url..url + "https://roars.dev#top".len()]
            .iter()
            .all(|&t| t == Token::Default));

        let http_url = doc.find("http://example.com").unwrap();
        assert!(toks[http_url..http_url + "http://example.com".len()]
            .iter()
            .all(|&t| t == Token::Default));

        let kw = doc.find("#strong").unwrap();
        assert_eq!(toks[kw], Token::Keyword);

        let comment = doc.find("// note").unwrap();
        assert!(toks[comment..comment + "// note".len()]
            .iter()
            .all(|&t| t == Token::Comment));

        let esc = doc.find("\\// literal").unwrap();
        assert!(toks[esc..].iter().all(|&t| t == Token::Default));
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
