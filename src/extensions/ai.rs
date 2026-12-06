use std::env;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use crate::buffer::Buffer;
use crate::display::lnstart;

const DEBOUNCE_MS: u64 = 350;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effort {
    Off,
    Low,
    Medium,
    High,
}

impl Effort {
    pub const ALL: [Effort; 4] = [Effort::Off, Effort::Low, Effort::Medium, Effort::High];

    pub fn as_str(self) -> &'static str {
        match self {
            Effort::Off => "off",
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "0" => Some(Effort::Off),
            "low" => Some(Effort::Low),
            "medium" | "med" => Some(Effort::Medium),
            "high" => Some(Effort::High),
            _ => None,
        }
    }
}

fn load_ai_config(path: &Path) -> (Option<String>, Option<Effort>) {
    let Ok(content) = fs::read_to_string(path) else {
        return (None, None);
    };
    let mut model = None;
    let mut effort = None;
    for line in content.lines() {
        if let Some((k, v)) = line.split_once('=') {
            let v = v.trim();
            match k.trim() {
                "model" if !v.is_empty() => model = Some(v.to_string()),
                "effort" => effort = Effort::from_str(v),
                _ => {}
            }
        }
    }
    (model, effort)
}

fn save_ai_config(path: &Path, model: Option<&str>, effort: Effort) {
    if let Some(parent) = path.parent() {
        if fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let mut data = String::new();
    if let Some(m) = model {
        data.push_str("model=");
        data.push_str(m);
        data.push('\n');
    }
    data.push_str("effort=");
    data.push_str(effort.as_str());
    data.push('\n');
    let _ = fs::write(path, data);
}

enum Provider {
    Gemini { key: String, model: String },
    OpenAI { key: String, model: String },
    None,
}

impl Provider {
    fn detect(saved_model: Option<String>) -> Self {
        let model_override = env::var("VMACS_AI_MODEL")
            .ok()
            .filter(|s| !s.is_empty())
            .or(saved_model);
        if let Ok(key) = env::var("GEMINI_API_KEY") {
            if !key.is_empty() {
                return Provider::Gemini {
                    key,
                    model: model_override
                        .unwrap_or_else(|| "gemini-flash-lite-latest".to_string()),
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
        Provider::None
    }

    fn has_ai(&self) -> bool {
        !matches!(self, Provider::None)
    }

    fn model(&self) -> Option<&str> {
        match self {
            Provider::Gemini { model, .. } | Provider::OpenAI { model, .. } => Some(model),
            Provider::None => None,
        }
    }

    fn set_model(&mut self, new_model: String) {
        match self {
            Provider::Gemini { model, .. } | Provider::OpenAI { model, .. } => *model = new_model,
            Provider::None => {}
        }
    }
}

struct PendingAi {
    req_id: u64,
    ready_at: Instant,
    filename: String,
    prefix: String,
    suffix: String,
    rejected: Vec<String>,
    temperature: f32,
}

pub struct AiAssistant {
    provider: Provider,
    effort: Effort,
    pub ghost: Option<String>,
    history: Vec<String>,
    idx: usize,
    req_id: u64,
    pending: Option<PendingAi>,
    rx: Option<Receiver<(u64, String)>>,
    last_context: Option<(String, String, String)>,
}

impl AiAssistant {
    pub fn new() -> Self {
        let (saved_model, saved_effort) = super::state_path("ai")
            .map(|p| load_ai_config(&p))
            .unwrap_or((None, None));
        let effort = env::var("VMACS_AI_EFFORT")
            .ok()
            .and_then(|s| Effort::from_str(&s))
            .or(saved_effort)
            .unwrap_or(Effort::Off);
        Self {
            provider: Provider::detect(saved_model),
            effort,
            ghost: None,
            history: Vec::new(),
            idx: 0,
            req_id: 0,
            pending: None,
            rx: None,
            last_context: None,
        }
    }

    pub fn has_ai(&self) -> bool {
        self.provider.has_ai()
    }

    pub fn current_model(&self) -> Option<&str> {
        self.provider.model()
    }

    pub fn current_effort(&self) -> Effort {
        self.effort
    }

    pub fn set_model(&mut self, model: String) {
        self.provider.set_model(model);
        self.clear();
        if let Some(p) = super::state_path("ai") {
            save_ai_config(&p, self.provider.model(), self.effort);
        }
    }

    pub fn set_effort(&mut self, effort: Effort) {
        self.effort = effort;
        self.clear();
        if let Some(p) = super::state_path("ai") {
            save_ai_config(&p, self.provider.model(), self.effort);
        }
    }

    pub fn edit_text(
        &self,
        filename: &str,
        before: &str,
        target: &str,
        after: &str,
        instruction: &str,
    ) -> Result<String, String> {
        let prompt = build_edit_prompt(filename, before, target, after, instruction);
        let raw = match &self.provider {
            Provider::None => {
                return Err(
                    "No AI API key set (set GEMINI_API_KEY or OPENAI_API_KEY)".to_string()
                );
            }
            Provider::Gemini { key, model } => {
                call_gemini_prompt(key, model, self.effort, &prompt, 0.2, 4096, "45")
                    .ok_or_else(|| format!("AI request failed ({})", model))?
            }
            Provider::OpenAI { key, model } => {
                call_openai_prompt(key, model, self.effort, &prompt, 0.2, 4096, "45")
                    .ok_or_else(|| format!("AI request failed ({})", model))?
            }
        };
        Ok(clean_edit_response(&raw, target))
    }

    pub fn fetch_models(&self) -> Result<Vec<String>, String> {
        match &self.provider {
            Provider::None => {
                Err("No AI API key set (set GEMINI_API_KEY or OPENAI_API_KEY)".to_string())
            }
            Provider::Gemini { key, .. } => fetch_gemini_models(key),
            Provider::OpenAI { key, .. } => fetch_openai_models(key),
        }
    }

    pub fn clear(&mut self) {
        self.ghost = None;
        self.history.clear();
        self.idx = 0;
        self.pending = None;
        self.rx = None;
        self.last_context = None;
    }

    pub fn is_active(&self) -> bool {
        self.pending.is_some() || self.rx.is_some()
    }

    fn push_suggestion(&mut self, text: String) {
        if let Some(pos) = self.history.iter().position(|s| s == &text) {
            self.idx = pos;
        } else {
            self.history.push(text);
            self.idx = self.history.len() - 1;
        }
        self.ghost = self.history.get(self.idx).cloned();
    }

    pub fn on_edit(&mut self, buffers: &[Buffer], cur_buf_id: usize, pt: usize) {
        self.req_id += 1;
        self.pending = None;
        self.rx = None;
        self.history.clear();
        self.idx = 0;
        self.ghost = None;
        self.last_context = None;

        if !self.provider.has_ai() {
            return;
        }
        let Some(cur) = buffers.iter().find(|b| b.id == cur_buf_id) else {
            return;
        };
        let at_eol = pt >= cur.len() || cur.char_at(pt) == Some('\n');
        if !at_eol {
            return;
        }

        let start = cur.clamp_boundary(pt.saturating_sub(2000));
        let end = cur.clamp_boundary((pt + 512).min(cur.len()));
        let filename = cur.display_name().to_string();
        let prefix = cur.text[start..pt].to_string();
        let suffix = cur.text[pt..end].to_string();
        self.last_context = Some((filename.clone(), prefix.clone(), suffix.clone()));

        self.pending = Some(PendingAi {
            req_id: self.req_id,
            ready_at: Instant::now() + Duration::from_millis(DEBOUNCE_MS),
            filename,
            prefix,
            suffix,
            rejected: Vec::new(),
            temperature: 0.1,
        });
    }

    pub fn next_alternative(
        &mut self,
        buffers: &[Buffer],
        cur_buf_id: usize,
        pt: usize,
    ) -> Option<&'static str> {
        if self.idx + 1 < self.history.len() {
            self.idx += 1;
            self.ghost = Some(self.history[self.idx].clone());
            return None;
        }
        if !self.provider.has_ai() {
            return None;
        }

        let (filename, prefix, suffix) = if let Some(ctx) = &self.last_context {
            ctx.clone()
        } else {
            let cur = buffers.iter().find(|b| b.id == cur_buf_id)?;
            let start = cur.clamp_boundary(pt.saturating_sub(2000));
            let end = cur.clamp_boundary((pt + 512).min(cur.len()));
            let ctx = (
                cur.display_name().to_string(),
                cur.text[start..pt].to_string(),
                cur.text[pt..end].to_string(),
            );
            self.last_context = Some(ctx.clone());
            ctx
        };

        self.req_id += 1;
        self.pending = None;
        self.ghost = None;
        self.spawn_ai(PendingAi {
            req_id: self.req_id,
            ready_at: Instant::now(),
            filename,
            prefix,
            suffix,
            rejected: self.history.clone(),
            temperature: 0.7,
        });
        Some("Fetching alternative...")
    }

    pub fn prev_alternative(&mut self) {
        if self.idx > 0 {
            self.idx -= 1;
            self.ghost = Some(self.history[self.idx].clone());
        }
    }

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
                        self.push_suggestion(suggestion);
                        return true;
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.rx = None,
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
            Provider::None => return,
        };
        let effort = self.effort;

        thread::spawn(move || {
            let prompt = build_prompt(&p.filename, &p.prefix, &p.suffix, &p.rejected);
            let result = if kind == 0 {
                let timeout = if effort == Effort::Off { "6" } else { "20" };
                call_gemini_prompt(&key, &model, effort, &prompt, p.temperature, 64, timeout)
            } else {
                let timeout = if effort == Effort::Off { "4" } else { "20" };
                call_openai_prompt(&key, &model, effort, &prompt, p.temperature, 64, timeout)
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

impl crate::editor::Editor {
    pub(crate) fn pick_ai_model(&mut self) {
        self.set_msg("Fetching AI models...");
        self.render(None);
        let models = match self.ai.fetch_models() {
            Ok(m) => m,
            Err(e) => {
                self.set_msg(e);
                return;
            }
        };
        let current = self.ai.current_model().map(str::to_string);
        let initial = current
            .as_deref()
            .and_then(|cur| models.iter().position(|m| m == cur))
            .unwrap_or(0);
        let labels: Vec<String> = models
            .iter()
            .map(|m| {
                let mark = if current.as_deref() == Some(m.as_str()) {
                    '*'
                } else {
                    ' '
                };
                format!("{} {}", mark, m)
            })
            .collect();
        if let Some(idx) = self.pick_from_list("*AI Models*", labels, initial) {
            let chosen = models[idx].clone();
            self.ai.set_model(chosen.clone());
            self.set_msg(format!("AI model: {}", chosen));
        }
    }

    pub(crate) fn pick_ai_effort(&mut self) {
        let current = self.ai.current_effort();
        let initial = Effort::ALL
            .iter()
            .position(|&e| e == current)
            .unwrap_or(0);
        let labels: Vec<String> = Effort::ALL
            .iter()
            .map(|&e| {
                let mark = if e == current { '*' } else { ' ' };
                format!("{} {}", mark, e.as_str())
            })
            .collect();
        if let Some(idx) = self.pick_from_list("*AI Effort*", labels, initial) {
            let chosen = Effort::ALL[idx];
            self.ai.set_effort(chosen);
            self.set_msg(format!("AI effort: {}", chosen.as_str()));
        }
    }

    pub(crate) fn ai_edit_region(&mut self) {
        if !self.ai.has_ai() {
            self.set_msg("No AI API key set (set GEMINI_API_KEY or OPENAI_API_KEY)");
            return;
        }
        let id = self.cur_buf_id();
        let pt = self.windows[self.cur_win].point;
        let mark = self.windows[self.cur_win].mark;
        let (start, end, prompt_label) = match mark {
            Some(m) if m != pt => (pt.min(m), pt.max(m), "AI edit region: "),
            _ => {
                let b = self.buf(id);
                let ls = lnstart(b, pt);
                let le = match b.text[ls..].find('\n') {
                    Some(rel) => ls + rel,
                    None => b.len(),
                };
                if b.text[ls..le].trim().is_empty() {
                    (pt, pt, "AI insert: ")
                } else {
                    (ls, le, "AI edit line: ")
                }
            }
        };

        let Some(instruction) = self.prompt_input(prompt_label, "") else {
            self.set_msg("Quit");
            return;
        };

        let model = self.ai.current_model().unwrap_or("AI").to_string();
        self.set_msg(format!("AI editing ({})...", model));
        self.render(None);

        let (filename, before, target, after) = {
            let b = self.buf(id);
            let ctx_start = b.clamp_boundary(start.saturating_sub(1500));
            let ctx_end = b.clamp_boundary((end + 1000).min(b.len()));
            (
                b.display_name().to_string(),
                b.text[ctx_start..start].to_string(),
                b.text[start..end].to_string(),
                b.text[end..ctx_end].to_string(),
            )
        };

        match self
            .ai
            .edit_text(&filename, &before, &target, &after, &instruction)
        {
            Ok(replacement) => {
                let delta = self
                    .buf_mut(id)
                    .replace_range(start, end, &replacement, pt);
                let new_pt = start + replacement.len();
                let w = &mut self.windows[self.cur_win];
                w.point = new_pt;
                w.mark = None;
                w.reframe = true;
                self.adjust_other_windows(id, start, delta);
                self.ai.clear();
                self.set_msg("AI edit applied (C-_ to undo)");
            }
            Err(e) => self.set_msg(e),
        }
    }
}

fn curl_request(url: &str, timeout: &str, auth_hdr: &str, body: Option<&str>) -> Option<String> {
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "--max-time", timeout, "-H", auth_hdr]);
    if let Some(payload) = body {
        cmd.args(["-H", "Content-Type: application/json", "-d", payload]);
    }
    let out = cmd
        .arg(url)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn build_prompt(filename: &str, prefix: &str, suffix: &str, rejected: &[String]) -> String {
    let mut prompt = format!(
        "Complete the code at <CURSOR> in file `{}`. Output ONLY the exact text to insert at <CURSOR> (at most 1 short line, no markdown fences, no explanation).",
        filename
    );
    if !rejected.is_empty() {
        prompt.push_str(" Give a DIFFERENT alternative; do NOT repeat any of: ");
        for (i, r) in rejected.iter().enumerate() {
            if i > 0 {
                prompt.push_str(", ");
            }
            prompt.push('`');
            prompt.push_str(r);
            prompt.push('`');
        }
        prompt.push('.');
    }
    prompt.push_str("\n\n");
    prompt.push_str(prefix);
    prompt.push_str("<CURSOR>");
    prompt.push_str(suffix);
    prompt
}

fn build_edit_prompt(
    filename: &str,
    before: &str,
    target: &str,
    after: &str,
    instruction: &str,
) -> String {
    if target.is_empty() {
        format!(
            "You are editing file `{}`.\nInstruction: {}\nOutput ONLY the exact text to insert at <INSERT_HERE>. Do not wrap in markdown code fences and do not include any explanation.\n\n{}<INSERT_HERE>{}",
            filename, instruction, before, after
        )
    } else {
        format!(
            "You are editing file `{}`.\nInstruction: {}\nOutput ONLY the replacement text for the <TARGET>...</TARGET> section. Do not wrap in markdown code fences and do not include any explanation or tags.\n\n{}<TARGET>{}</TARGET>{}",
            filename, instruction, before, target, after
        )
    }
}

fn call_gemini_prompt(
    key: &str,
    model: &str,
    effort: Effort,
    prompt: &str,
    temperature: f32,
    base_max_tokens: usize,
    timeout: &str,
) -> Option<String> {
    let (max_tokens, thinking_cfg) = match effort {
        Effort::Off => (base_max_tokens, String::new()),
        Effort::Low | Effort::Medium | Effort::High => {
            let max_tok = base_max_tokens.max(1024);
            if model.starts_with("gemini-3") || model.contains("-3-") {
                let level = match effort {
                    Effort::Low => "LOW",
                    Effort::Medium => "MEDIUM",
                    Effort::High => "HIGH",
                    Effort::Off => unreachable!(),
                };
                (
                    max_tok,
                    format!(r#","thinkingConfig":{{"thinkingLevel":"{}"}}"#, level),
                )
            } else {
                let budget = match effort {
                    Effort::Low => 1024,
                    Effort::Medium => 4096,
                    Effort::High => 8192,
                    Effort::Off => unreachable!(),
                };
                (
                    max_tok,
                    format!(r#","thinkingConfig":{{"thinkingBudget":{}}}"#, budget),
                )
            }
        }
    };
    let body = format!(
        r#"{{"contents":[{{"parts":[{{"text":"{}"}}]}}],"generationConfig":{{"maxOutputTokens":{},"temperature":{:.1}{}}}}}"#,
        json_escape(prompt),
        max_tokens,
        temperature,
        thinking_cfg
    );
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
        model
    );
    let key_hdr = format!("x-goog-api-key: {}", key);
    let resp = curl_request(&url, timeout, &key_hdr, Some(&body))?;
    extract_last_json_string_field(&resp, "\"text\"")
}

fn call_openai_prompt(
    key: &str,
    model: &str,
    effort: Effort,
    prompt: &str,
    temperature: f32,
    base_max_tokens: usize,
    timeout: &str,
) -> Option<String> {
    let body = if effort == Effort::Off {
        format!(
            r#"{{"model":"{}","max_tokens":{},"temperature":{:.1},"messages":[{{"role":"user","content":"{}"}}]}}"#,
            json_escape(model),
            base_max_tokens,
            temperature,
            json_escape(prompt)
        )
    } else {
        let max_tok = base_max_tokens.max(512);
        format!(
            r#"{{"model":"{}","max_completion_tokens":{},"reasoning_effort":"{}","messages":[{{"role":"user","content":"{}"}}]}}"#,
            json_escape(model),
            max_tok,
            effort.as_str(),
            json_escape(prompt)
        )
    };
    let auth = format!("Authorization: Bearer {}", key);
    let resp = curl_request(
        "https://api.openai.com/v1/chat/completions",
        timeout,
        &auth,
        Some(&body),
    )?;
    extract_json_string_field(&resp, "\"content\"")
}

fn fetch_gemini_models(key: &str) -> Result<Vec<String>, String> {
    let key_hdr = format!("x-goog-api-key: {}", key);
    let resp = curl_request(
        "https://generativelanguage.googleapis.com/v1beta/models?pageSize=100",
        "8",
        &key_hdr,
        None,
    )
    .ok_or_else(|| "Failed to fetch Gemini models".to_string())?;
    let models = parse_gemini_models(&resp);
    if models.is_empty() {
        return Err("No Gemini models returned (check GEMINI_API_KEY)".to_string());
    }
    Ok(models)
}

fn fetch_openai_models(key: &str) -> Result<Vec<String>, String> {
    let auth = format!("Authorization: Bearer {}", key);
    let resp = curl_request("https://api.openai.com/v1/models", "8", &auth, None)
        .ok_or_else(|| "Failed to fetch OpenAI models".to_string())?;
    let models = parse_openai_models(&resp);
    if models.is_empty() {
        return Err("No OpenAI models returned (check OPENAI_API_KEY)".to_string());
    }
    Ok(models)
}

fn parse_gemini_models(json: &str) -> Vec<String> {
    let mut models = Vec::new();
    let mut rest = json;
    while let Some(pos) = rest.find("\"name\"") {
        let after = &rest[pos + 6..];
        let next_pos = after.find("\"name\"").unwrap_or(after.len());
        let chunk = &after[..next_pos];
        if chunk.contains("\"generateContent\"") {
            if let Some(full) =
                extract_json_string_field(&rest[pos..pos + 6 + next_pos], "\"name\"")
            {
                let id = full.strip_prefix("models/").unwrap_or(&full);
                if !id.is_empty() && !models.iter().any(|m| m == id) {
                    models.push(id.to_string());
                }
            }
        }
        rest = &after[next_pos..];
    }
    models
}

fn parse_openai_models(json: &str) -> Vec<String> {
    let mut models = Vec::new();
    let mut rest = json;
    while let Some(pos) = rest.find("\"id\"") {
        if let Some(id) = extract_json_string_field(&rest[pos..], "\"id\"") {
            if (id.starts_with("gpt-")
                || id.starts_with("o1")
                || id.starts_with("o3")
                || id.starts_with("o4")
                || id.starts_with("chatgpt-"))
                && !models.iter().any(|m| m == &id)
            {
                models.push(id);
            }
        }
        rest = &rest[pos + 4..];
    }
    models.sort();
    models
}

fn clean_edit_response(raw: &str, original_target: &str) -> String {
    let mut t = raw.trim_matches('\r');
    if !original_target.trim_start().starts_with("```") {
        let trimmed = t.trim();
        if let Some(rest) = trimmed.strip_prefix("```") {
            if let Some(nl) = rest.find('\n') {
                let inner = &rest[nl + 1..];
                if let Some(stripped) = inner.strip_suffix("```") {
                    t = stripped.strip_suffix('\n').unwrap_or(stripped);
                }
            }
        }
    }
    if original_target.ends_with('\n') {
        if t.ends_with('\n') {
            t.to_string()
        } else {
            format!("{}\n", t)
        }
    } else {
        t.trim_end_matches(['\r', '\n']).to_string()
    }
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
    let mut line = t.split('\n').find(|l| !l.trim().is_empty()).unwrap_or("");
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

fn extract_last_json_string_field(json: &str, key: &str) -> Option<String> {
    let mut last = None;
    let mut rest = json;
    while let Some(pos) = rest.find(key) {
        if let Some(val) = extract_json_string_field(&rest[pos..], key) {
            last = Some(val);
        }
        rest = &rest[pos + key.len()..];
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_config_roundtrip() {
        let dir = env::temp_dir().join(format!("vmacs_ai_cfg_{}", std::process::id()));
        let path = dir.join("ai");
        let _ = fs::remove_dir_all(&dir);

        save_ai_config(&path, Some("gemini-2.5-flash"), Effort::Medium);
        let (m, e) = load_ai_config(&path);
        assert_eq!(m.as_deref(), Some("gemini-2.5-flash"));
        assert_eq!(e, Some(Effort::Medium));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_gemini_models_filters_generate_content() {
        let sample = r#"{"models":[
            {"name":"models/embedding-001","supportedGenerationMethods":["embedContent"]},
            {"name":"models/gemini-2.5-flash","supportedGenerationMethods":["generateContent","countTokens"]},
            {"name":"models/gemini-2.5-pro","supportedGenerationMethods":["generateContent"]}
        ]}"#;
        assert_eq!(
            parse_gemini_models(sample),
            vec!["gemini-2.5-flash", "gemini-2.5-pro"]
        );
    }

    #[test]
    fn extract_last_text_skips_earlier_thought_part() {
        let resp = r#"{"candidates":[{"content":{"parts":[{"text":"thinking...","thought":true},{"text":"real answer"}]}}]}"#;
        assert_eq!(
            extract_last_json_string_field(resp, "\"text\"").as_deref(),
            Some("real answer")
        );
    }

    #[test]
    fn clean_edit_response_strips_fences_and_matches_trailing_newline() {
        assert_eq!(
            clean_edit_response("```rust\nlet x = 1;\n```\n", "let x = 0;"),
            "let x = 1;"
        );
        assert_eq!(
            clean_edit_response("hello world", "old line\n"),
            "hello world\n"
        );
        assert_eq!(
            clean_edit_response("hello world\n", "old line"),
            "hello world"
        );
    }
}
