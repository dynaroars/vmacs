use std::env;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use crate::buffer::Buffer;

const DEBOUNCE_MS: u64 = 350;

enum Provider {
    Gemini { key: String, model: String },
    OpenAI { key: String, model: String },
    LocalOnly,
}

impl Provider {
    fn detect() -> Self {
        let model_override = env::var("VMACS_AI_MODEL").ok().filter(|s| !s.is_empty());
        if let Ok(key) = env::var("GEMINI_API_KEY") {
            if !key.is_empty() {
                return Provider::Gemini {
                    key,
                    model: model_override.unwrap_or_else(|| "gemini-3.5-flash-lite".to_string()),
                };
            }
        }
        if let Ok(key) = env::var("OPENAI_API_KEY") {
            if !key.is_empty() {
                return Provider::OpenAI {
                    key,
                    model: model_override.unwrap_or_else(|| "gpt-4o-mini".to_string()),
                };
            }
        }
        Provider::LocalOnly
    }

    fn has_ai(&self) -> bool {
        !matches!(self, Provider::LocalOnly)
    }
}

struct PendingAi {
    req_id: u64,
    ready_at: Instant,
    filename: String,
    prefix: String,
    suffix: String,
}

pub struct Suggester {
    provider: Provider,
    pub ghost: Option<String>,
    req_id: u64,
    pending: Option<PendingAi>,
    rx: Option<Receiver<(u64, String)>>,
}

impl Suggester {
    pub fn new() -> Self {
        Self {
            provider: Provider::detect(),
            ghost: None,
            req_id: 0,
            pending: None,
            rx: None,
        }
    }

    pub fn clear(&mut self) {
        self.ghost = None;
        self.pending = None;
        self.rx = None;
    }

    pub fn is_active(&self) -> bool {
        self.pending.is_some() || self.rx.is_some()
    }

    /// Call after an edit at `pt` in `cur_buf_id`.
    /// Immediately computes local buffer-word ghost text, and schedules an optional
    /// debounced cloud AI completion if GEMINI_API_KEY or OPENAI_API_KEY is set.
    pub fn on_edit(&mut self, buffers: &[Buffer], cur_buf_id: usize, pt: usize) {
        self.req_id += 1;
        self.pending = None;
        self.rx = None;

        let Some(cur) = buffers.iter().find(|b| b.id == cur_buf_id) else {
            self.ghost = None;
            return;
        };

        let at_eol = pt >= cur.len() || cur.char_at(pt) == Some('\n');
        if !at_eol {
            self.ghost = None;
            return;
        }

        // Instant local word completion from open buffers
        self.ghost = local_word_suggest(buffers, cur, pt);

        // Schedule optional debounced AI completion
        if self.provider.has_ai() {
            let start = cur.clamp_boundary(pt.saturating_sub(2000));
            let end = cur.clamp_boundary((pt + 512).min(cur.len()));
            self.pending = Some(PendingAi {
                req_id: self.req_id,
                ready_at: Instant::now() + Duration::from_millis(DEBOUNCE_MS),
                filename: cur.display_name().to_string(),
                prefix: cur.text[start..pt].to_string(),
                suffix: cur.text[pt..end].to_string(),
            });
        }
    }

    /// Advances debounce timer / polls background AI channel. Returns true if ghost changed.
    pub fn poll(&mut self) -> bool {
        if let Some(p) = self.pending.as_ref() {
            if Instant::now() >= p.ready_at {
                let p = self.pending.take().unwrap();
                self.spawn_ai(p);
            }
        }

        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok((id, suggestion)) => {
                    self.rx = None;
                    if id == self.req_id && !suggestion.is_empty() {
                        self.ghost = Some(suggestion);
                        return true;
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        false
    }

    fn spawn_ai(&mut self, p: PendingAi) {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);

        let (kind, key, model) = match &self.provider {
            Provider::Gemini { key, model } => (0u8, key.clone(), model.clone()),
            Provider::OpenAI { key, model } => (1u8, key.clone(), model.clone()),
            Provider::LocalOnly => return,
        };

        thread::spawn(move || {
            let result = if kind == 0 {
                call_gemini(&key, &model, &p.filename, &p.prefix, &p.suffix)
            } else {
                call_openai(&key, &model, &p.filename, &p.prefix, &p.suffix)
            };
            if let Some(text) = result {
                let cleaned = clean_completion(&text, &p.prefix);
                if !cleaned.is_empty() {
                    let _ = tx.send((p.req_id, cleaned));
                }
            }
        });
    }
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn local_word_suggest(buffers: &[Buffer], cur: &Buffer, pt: usize) -> Option<String> {
    let bytes = cur.text.as_bytes();
    let mut start = pt;
    while start > 0 && is_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    let prefix = &cur.text[start..pt];
    if prefix.len() < 2 || prefix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    let mut best: Option<(usize, &str)> = None;

    // Scan current buffer first, preferring nearest match to cursor
    scan_identifiers(&cur.text, prefix, Some((start, pt)), &mut best);

    // Fallback to other open buffers
    if best.is_none() {
        for b in buffers {
            if b.id != cur.id {
                scan_identifiers(&b.text, prefix, None, &mut best);
            }
        }
    }

    best.map(|(_, word)| word[prefix.len()..].to_string())
}

fn scan_identifiers<'a>(
    text: &'a str,
    prefix: &str,
    skip_range: Option<(usize, usize)>,
    best: &mut Option<(usize, &'a str)>,
) {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        if is_ident_byte(bytes[i]) {
            let wstart = i;
            while i < len && is_ident_byte(bytes[i]) {
                i += 1;
            }
            if let Some((ss, se)) = skip_range {
                if wstart == ss && i == se {
                    continue;
                }
            }
            let word = &text[wstart..i];
            if word.len() > prefix.len() && word.starts_with(prefix) {
                let dist = match skip_range {
                    Some((ss, _)) => wstart.abs_diff(ss),
                    None => wstart,
                };
                if best.is_none_or(|(d, _)| dist < d) {
                    *best = Some((dist, word));
                }
            }
        } else {
            i += 1;
        }
    }
}

fn build_prompt(filename: &str, prefix: &str, suffix: &str) -> String {
    format!(
        "Complete the code at <CURSOR> in file `{}`. Output ONLY the exact text to insert at <CURSOR> (at most 1-2 short lines, no markdown fences, no explanation).\n\n{}<CURSOR>{}",
        filename, prefix, suffix
    )
}

fn call_gemini(key: &str, model: &str, filename: &str, prefix: &str, suffix: &str) -> Option<String> {
    let prompt = build_prompt(filename, prefix, suffix);
    let body = format!(
        r#"{{"contents":[{{"parts":[{{"text":"{}"}}]}}],"generationConfig":{{"maxOutputTokens":64,"temperature":0.1}}}}"#,
        json_escape(&prompt)
    );
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
        model
    );
    let key_hdr = format!("x-goog-api-key: {}", key);
    let out = Command::new("curl")
        .args([
            "-sS",
            "--max-time",
            "6",
            "-H",
            "Content-Type: application/json",
            "-H",
            &key_hdr,
            "-d",
            &body,
            &url,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let resp = String::from_utf8_lossy(&out.stdout);
    extract_json_string_field(&resp, "\"text\"")
}

fn call_openai(key: &str, model: &str, filename: &str, prefix: &str, suffix: &str) -> Option<String> {
    let prompt = build_prompt(filename, prefix, suffix);
    let body = format!(
        r#"{{"model":"{}","max_tokens":64,"temperature":0.1,"messages":[{{"role":"user","content":"{}"}}]}}"#,
        json_escape(model),
        json_escape(&prompt)
    );
    let auth = format!("Authorization: Bearer {}", key);
    let out = Command::new("curl")
        .args([
            "-sS",
            "--max-time",
            "4",
            "-H",
            "Content-Type: application/json",
            "-H",
            &auth,
            "-d",
            &body,
            "https://api.openai.com/v1/chat/completions",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let resp = String::from_utf8_lossy(&out.stdout);
    extract_json_string_field(&resp, "\"content\"")
}

fn clean_completion(s: &str, prefix: &str) -> String {
    let mut t = s.trim_end_matches(['\r', '\n']);
    if let Some(rest) = t.strip_prefix("```") {
        if let Some(nl) = rest.find('\n') {
            t = &rest[nl + 1..];
        }
        if let Some(stripped) = t.strip_suffix("```") {
            t = stripped.trim_end_matches(['\r', '\n']);
        }
    }
    // Keep first non-empty line for clean single-line ghost preview
    let mut line = t.split('\n').next().unwrap_or("");
    // Strip duplicated leading indentation already present on the current line
    let cur_line = prefix.rsplit('\n').next().unwrap_or("");
    if !cur_line.is_empty() && cur_line.chars().all(|c| c == ' ' || c == '\t') {
        if let Some(stripped) = line.strip_prefix(cur_line) {
            line = stripped;
        }
    }
    line.to_string()
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

fn extract_json_string_field(json: &str, key: &str) -> Option<String> {
    let pos = json.find(key)? + key.len();
    let rest = &json[pos..];
    let colon = rest.find(':')?;
    let after_colon = rest[colon + 1..].trim_start();
    let content = after_colon.strip_prefix('"')?;

    let mut out = String::new();
    let mut chars = content.chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            return Some(out);
        }
        if c == '\\' {
            match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    if let Ok(code) = u32::from_str_radix(&hex, 16) {
                        if let Some(uc) = char::from_u32(code) {
                            out.push(uc);
                        }
                    }
                }
                other => out.push(other),
            }
        } else {
            out.push(c);
        }
    }
    None
}
