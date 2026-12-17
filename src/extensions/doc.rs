use std::env;
use std::fs;
use std::io::{BufRead, BufReader};
#[cfg(unix)]
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocKind {
    LaTeX,
    Typst,
}

impl DocKind {
    pub fn from_filename(path: &str) -> Option<Self> {
        let ext = Path::new(path)
            .extension()
            .and_then(|e| e.to_str())?
            .to_ascii_lowercase();
        match ext.as_str() {
            "tex" | "ltx" => Some(DocKind::LaTeX),
            "typ" => Some(DocKind::Typst),
            _ => None,
        }
    }

    pub fn log_buffer_name(self) -> &'static str {
        match self {
            DocKind::LaTeX => "*TeX output*",
            DocKind::Typst => "*Typst output*",
        }
    }
}

pub enum DocEvent {
    BuildDone {
        kind: DocKind,
        root: PathBuf,
        cmd_label: String,
        ok: bool,
        output: String,
    },
    WatchLine {
        line: String,
        status_msg: Option<String>,
    },
    WatchExited {
        root: PathBuf,
        status_msg: String,
    },
}

struct WatchHandle {
    root: PathBuf,
    child: Child,
}

pub struct DocRunner {
    tx: Sender<DocEvent>,
    rx: Receiver<DocEvent>,
    building: bool,
    watch: Option<WatchHandle>,
    watch_disabled: bool,
    pub last_output: String,
    pub last_kind: Option<DocKind>,
    last_good_root: Option<PathBuf>,
    last_good_time: Option<SystemTime>,
    #[cfg(unix)]
    sync_sock: Option<(PathBuf, UnixListener)>,
}

impl DocRunner {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            building: false,
            watch: None,
            watch_disabled: false,
            last_output: String::new(),
            last_kind: None,
            last_good_root: None,
            last_good_time: None,
            #[cfg(unix)]
            sync_sock: None,
        }
    }

    pub fn is_active(&self) -> bool {
        #[cfg(unix)]
        if self.sync_sock.is_some() {
            return true;
        }
        self.building || self.watch.is_some()
    }

    #[cfg(unix)]
    pub fn ensure_sync_sock(&mut self) -> Option<PathBuf> {
        if let Some((ref p, _)) = self.sync_sock {
            return Some(p.clone());
        }
        let dir = env::var("XDG_RUNTIME_DIR")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let path = dir.join(format!("vmacs-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&path).ok()?;
        listener.set_nonblocking(true).ok()?;
        self.sync_sock = Some((path.clone(), listener));
        Some(path)
    }

    #[cfg(not(unix))]
    pub fn ensure_sync_sock(&mut self) -> Option<PathBuf> {
        None
    }

    #[cfg(unix)]
    pub fn has_sync_sock(&self) -> bool {
        self.sync_sock.is_some()
    }

    #[cfg(not(unix))]
    pub fn has_sync_sock(&self) -> bool {
        false
    }

    #[cfg(unix)]
    pub fn poll_inverse_sync(&self) -> Option<(PathBuf, usize)> {
        let (_, listener) = self.sync_sock.as_ref()?;
        let mut latest = None;
        while let Ok((stream, _)) = listener.accept() {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
            let reader = BufReader::new(stream);
            for line in reader.lines().map_while(Result::ok) {
                let mut parts = line.splitn(3, '\t');
                if parts.next() == Some("GOTO") {
                    if let (Some(l_s), Some(f_s)) = (parts.next(), parts.next()) {
                        if let Ok(l) = l_s.parse::<usize>() {
                            latest = Some((PathBuf::from(f_s), l));
                        }
                    }
                }
            }
        }
        latest
    }

    #[cfg(not(unix))]
    pub fn poll_inverse_sync(&self) -> Option<(PathBuf, usize)> {
        None
    }

    pub fn is_watching(&self, root: &Path) -> bool {
        self.watch.as_ref().is_some_and(|w| w.root == root)
    }

    /// Returns the default command name for `C-c C-c` (AUCTeX-style).
    pub fn default_command(&self, kind: DocKind, root: &Path, buf_modified: bool) -> &'static str {
        let pdf = root.with_extension("pdf");
        let pdf_fresh = !buf_modified && is_pdf_fresh(root, &pdf);

        match kind {
            DocKind::LaTeX => {
                if pdf_fresh
                    && self
                        .last_good_root
                        .as_deref()
                        .is_none_or(|r| r == root)
                {
                    "View"
                } else {
                    "LaTeX"
                }
            }
            DocKind::Typst => {
                if self.is_watching(root) {
                    if pdf.exists() { "View" } else { "Stop" }
                } else if pdf_fresh {
                    "View"
                } else {
                    "Typst"
                }
            }
        }
    }

    pub fn command_choices(&self, kind: DocKind, root: &Path) -> Vec<&'static str> {
        match kind {
            DocKind::LaTeX => vec![
                "LaTeX", "View", "BibTeX", "Clean", "pdflatex", "xelatex", "lualatex", "latexmk",
            ],
            DocKind::Typst => {
                if self.is_watching(root) {
                    vec!["View", "Stop", "Typst"]
                } else {
                    vec!["Typst", "Watch", "View"]
                }
            }
        }
    }

    pub fn start_build(&mut self, kind: DocKind, root: PathBuf, action: &str) -> Result<String, String> {
        if self.building {
            return Err("A build is already running...".to_string());
        }

        let work_dir = root
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let file_name = root
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| "Invalid filename".to_string())?
            .to_string();
        let stem = root
            .file_stem()
            .and_then(|n| n.to_str())
            .ok_or_else(|| "Invalid filename".to_string())?
            .to_string();

        let (prog, args, label): (String, Vec<String>, String) = match action.to_ascii_lowercase().as_str() {
            "latex" => {
                if let Ok(custom) = env::var("VMACS_LATEX_CMD") {
                    let custom = custom.trim().to_string();
                    if !custom.is_empty() {
                        (
                            custom.clone(),
                            vec![
                                "-interaction=nonstopmode".into(),
                                "-file-line-error".into(),
                                file_name,
                            ],
                            custom,
                        )
                    } else {
                        default_latex_cmd(file_name)
                    }
                } else {
                    default_latex_cmd(file_name)
                }
            }
            "latexmk" => (
                "latexmk".into(),
                vec![
                    "-pdf".into(),
                    "-synctex=1".into(),
                    "-interaction=nonstopmode".into(),
                    "-file-line-error".into(),
                    file_name,
                ],
                "latexmk".into(),
            ),
            "pdflatex" | "xelatex" | "lualatex" => {
                let bin = action.to_ascii_lowercase();
                (
                    bin.clone(),
                    vec![
                        "-synctex=1".into(),
                        "-interaction=nonstopmode".into(),
                        "-file-line-error".into(),
                        file_name,
                    ],
                    bin,
                )
            }
            "bibtex" => ("bibtex".into(), vec![stem], "bibtex".into()),
            "typst" | "compile" => (
                "typst".into(),
                vec!["compile".into(), file_name],
                "typst compile".into(),
            ),
            other => return Err(format!("Unknown command: {}", other)),
        };

        self.building = true;
        self.last_kind = Some(kind);
        let tx = self.tx.clone();
        let label_for_msg = label.clone();

        thread::spawn(move || {
            let res = Command::new(&prog)
                .args(&args)
                .current_dir(&work_dir)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output();

            let (ok, output) = match res {
                Ok(out) => {
                    let mut combined = String::new();
                    combined.push_str(&String::from_utf8_lossy(&out.stdout));
                    if !out.stderr.is_empty() {
                        if !combined.is_empty() && !combined.ends_with('\n') {
                            combined.push('\n');
                        }
                        combined.push_str(&String::from_utf8_lossy(&out.stderr));
                    }
                    (out.status.success(), combined)
                }
                Err(e) => (
                    false,
                    format!("Failed to execute `{}`: {}\n", prog, e),
                ),
            };

            let _ = tx.send(DocEvent::BuildDone {
                kind,
                root,
                cmd_label: label,
                ok,
                output,
            });
        });

        Ok(format!("Running {}...", label_for_msg))
    }

    pub fn start_typst_watch(&mut self, root: PathBuf) -> Result<String, String> {
        self.stop_watch();

        let work_dir = root
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let file_name = root
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| "Invalid filename".to_string())?
            .to_string();

        let mut child = Command::new("typst")
            .args(["watch", &file_name])
            .current_dir(&work_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Failed to start `typst watch`: {}", e))?;

        let stderr = child.stderr.take();
        let stdout = child.stdout.take();
        let tx = self.tx.clone();
        let watch_root = root.clone();

        self.last_kind = Some(DocKind::Typst);
        self.last_output = format!("=== typst watch {} ===\n", file_name);

        if let Some(err_stream) = stderr {
            let tx_err = tx.clone();
            let r = watch_root.clone();
            thread::spawn(move || {
                let reader = BufReader::new(err_stream);
                for line in reader.lines().map_while(Result::ok) {
                    let clean = strip_ansi(&line);
                    let status_msg = summarize_typst_watch_line(&clean);
                    let _ = tx_err.send(DocEvent::WatchLine {
                        line: clean,
                        status_msg,
                    });
                }
                let _ = tx_err.send(DocEvent::WatchExited {
                    root: r,
                    status_msg: "typst watch stopped (C-c C-l for log)".to_string(),
                });
            });
        }

        if let Some(out_stream) = stdout {
            thread::spawn(move || {
                let reader = BufReader::new(out_stream);
                for line in reader.lines().map_while(Result::ok) {
                    let clean = strip_ansi(&line);
                    let status_msg = summarize_typst_watch_line(&clean);
                    let _ = tx.send(DocEvent::WatchLine {
                        line: clean,
                        status_msg,
                    });
                }
            });
        }

        self.watch_disabled = false;
        self.watch = Some(WatchHandle { root, child });
        Ok(format!(
            "Started typst watch {} (C-c C-v to view)",
            file_name
        ))
    }

    pub fn maybe_auto_watch(&mut self, root: PathBuf) -> Option<String> {
        if self.watch.is_some()
            || self.watch_disabled
            || env::var("VMACS_NO_TYPST_WATCH").is_ok_and(|v| v == "1")
            || !command_exists("typst")
        {
            return None;
        }
        self.start_typst_watch(root).ok()
    }

    pub fn stop_watch(&mut self) -> bool {
        if let Some(mut handle) = self.watch.take() {
            let _ = handle.child.kill();
            let _ = handle.child.wait();
            true
        } else {
            false
        }
    }

    pub fn stop_watch_manual(&mut self) -> bool {
        self.watch_disabled = true;
        self.stop_watch()
    }

    /// Polls background build/watch events.
    /// Returns `(status_message, log_updated, finished_latex_root)`.
    pub fn poll(&mut self) -> (Option<String>, bool, Option<PathBuf>) {
        let mut msg: Option<String> = None;
        let mut log_updated = false;
        let mut built_latex_root: Option<PathBuf> = None;

        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                DocEvent::BuildDone {
                    kind,
                    root,
                    cmd_label,
                    ok,
                    output,
                } => {
                    self.building = false;
                    self.last_kind = Some(kind);
                    self.last_output = output;
                    log_updated = true;

                    if ok {
                        if kind == DocKind::LaTeX {
                            built_latex_root = Some(root.clone());
                        }
                        self.last_good_root = Some(root);
                        self.last_good_time = Some(SystemTime::now());
                        msg = Some(format!(
                            "{} finished — C-c C-c to view PDF",
                            cmd_label
                        ));
                    } else {
                        let summary = first_error_line(&self.last_output);
                        msg = Some(match summary {
                            Some(err) => format!("{} failed: {} (C-c C-l)", cmd_label, err),
                            None => format!("{} failed (C-c C-l for log)", cmd_label),
                        });
                    }
                }
                DocEvent::WatchLine { line, status_msg } => {
                    self.last_output.push_str(&line);
                    self.last_output.push('\n');
                    // Cap watch log buffer to ~64 KB so long sessions stay tiny
                    if self.last_output.len() > 65536 {
                        let cut = self.last_output.len() - 32768;
                        let start = self.last_output[cut..]
                            .find('\n')
                            .map(|i| cut + i + 1)
                            .unwrap_or(cut);
                        self.last_output.drain(..start);
                    }
                    log_updated = true;
                    if let Some(s) = status_msg {
                        msg = Some(s);
                    }
                }
                DocEvent::WatchExited { root, status_msg } => {
                    if self.watch.as_ref().is_some_and(|w| w.root == root) {
                        if let Some(mut handle) = self.watch.take() {
                            let _ = handle.child.wait();
                        }
                        msg = Some(status_msg);
                    }
                }
            }
        }

        (msg, log_updated, built_latex_root)
    }
}

impl Drop for DocRunner {
    fn drop(&mut self) {
        self.stop_watch();
        #[cfg(unix)]
        if let Some((path, _)) = self.sync_sock.take() {
            let _ = fs::remove_file(path);
        }
    }
}

/// Resolves the master/root document path from magic comments if present.
/// Supports `% !TEX root = ...`, AUCTeX `TeX-master: "..."`, and `// !TYPST root = ...`.
pub fn resolve_root(file_path: &str, text: &str, kind: DocKind) -> PathBuf {
    let cur = PathBuf::from(file_path);
    let parent = cur
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    match kind {
        DocKind::LaTeX => {
            for line in text.lines().take(25) {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix('%') {
                    let rest = rest.trim_start();
                    let lower = rest.to_ascii_lowercase();
                    if lower.starts_with("!tex") {
                        if let Some(eq) = rest.find('=') {
                            let lhs = rest[4..eq].trim().to_ascii_lowercase();
                            if lhs == "root" {
                                let target = rest[eq + 1..].trim();
                                if !target.is_empty() {
                                    return parent.join(target);
                                }
                            }
                        }
                    }
                }
            }
            // AUCTeX Local Variables footer: %%% TeX-master: "main"
            for line in text.lines().rev().take(25) {
                let trimmed = line.trim();
                if let Some(idx) = trimmed.find("TeX-master:") {
                    let after = trimmed[idx + "TeX-master:".len()..].trim();
                    if let Some(quoted) = after.strip_prefix('"') {
                        if let Some(end) = quoted.find('"') {
                            let name = &quoted[..end];
                            if !name.is_empty() {
                                let mut p = parent.join(name);
                                if p.extension().is_none() {
                                    p.set_extension("tex");
                                }
                                return p;
                            }
                        }
                    }
                }
            }
        }
        DocKind::Typst => {
            for line in text.lines().take(25) {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("//") {
                    let rest = rest.trim_start();
                    let lower = rest.to_ascii_lowercase();
                    if lower.starts_with("!typst") {
                        if let Some(eq) = rest.find('=') {
                            let lhs = rest[6..eq].trim().to_ascii_lowercase();
                            if lhs == "root" {
                                let target = rest[eq + 1..].trim();
                                if !target.is_empty() {
                                    return parent.join(target);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    cur
}

fn default_pdf_viewer() -> String {
    if let Ok(v) = env::var("VMACS_PDF_VIEWER") {
        let v = v.trim();
        if !v.is_empty() {
            return v.to_string();
        }
    }
    if command_exists("vue") {
        "vue".to_string()
    } else if cfg!(target_os = "macos") {
        "open".to_string()
    } else if command_exists("zathura") {
        "zathura".to_string()
    } else {
        "xdg-open".to_string()
    }
}

fn is_vue_viewer(viewer: &str) -> bool {
    Path::new(viewer)
        .file_name()
        .and_then(|n| n.to_str())
        == Some("vue")
}

/// Opens the generated PDF in a detached viewer so it never blocks or pollutes the terminal.
/// When using `vue`, passes SyncTeX forward-search target and `vmacs` inverse-search socket.
pub fn open_pdf(
    root: &Path,
    sync_target: Option<(&Path, usize)>,
    vmacs_sock: Option<&Path>,
) -> Result<String, String> {
    let pdf = root.with_extension("pdf");
    if !pdf.exists() {
        return Err(format!(
            "PDF not found: {} (compile first)",
            pdf.display()
        ));
    }

    let viewer = default_pdf_viewer();
    let mut cmd = Command::new(&viewer);
    if is_vue_viewer(&viewer) {
        if let Some(sock) = vmacs_sock {
            cmd.arg("--vmacs-sock").arg(sock);
        }
        if let Some((src_file, line)) = sync_target {
            cmd.arg("--sync")
                .arg(format!("{}:{}", src_file.display(), line));
        }
    }
    cmd.arg(&pdf)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    cmd.spawn()
        .map_err(|e| format!("Failed to launch `{}`: {}", viewer, e))?;

    Ok(format!("Viewing {} ({})", pdf.display(), viewer))
}

/// Removes common LaTeX auxiliary files next to `root`.
pub fn clean_latex_aux(root: &Path) -> String {
    const AUX_EXTS: &[&str] = &[
        "aux",
        "log",
        "out",
        "toc",
        "lof",
        "lot",
        "bbl",
        "blg",
        "fls",
        "fdb_latexmk",
        "synctex.gz",
        "nav",
        "snm",
        "vrb",
    ];

    let Some(stem) = root.file_stem().and_then(|s| s.to_str()) else {
        return "Nothing to clean".to_string();
    };
    let dir = root
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let mut removed = 0usize;
    for ext in AUX_EXTS {
        let p = dir.join(format!("{}.{}", stem, ext));
        if p.exists() && fs::remove_file(&p).is_ok() {
            removed += 1;
        }
    }
    format!("Cleaned {} auxiliary file(s)", removed)
}

fn default_latex_cmd(file_name: String) -> (String, Vec<String>, String) {
    if command_exists("latexmk") {
        (
            "latexmk".into(),
            vec![
                "-pdf".into(),
                "-synctex=1".into(),
                "-interaction=nonstopmode".into(),
                "-file-line-error".into(),
                file_name,
            ],
            "latexmk".into(),
        )
    } else {
        (
            "pdflatex".into(),
            vec![
                "-synctex=1".into(),
                "-interaction=nonstopmode".into(),
                "-file-line-error".into(),
                file_name,
            ],
            "pdflatex".into(),
        )
    }
}

fn command_exists(name: &str) -> bool {
    let Some(path_var) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&path_var).any(|dir| dir.join(name).is_file())
}

fn is_pdf_fresh(src: &Path, pdf: &Path) -> bool {
    let Ok(pdf_meta) = fs::metadata(pdf) else {
        return false;
    };
    let Ok(pdf_mtime) = pdf_meta.modified() else {
        return false;
    };
    let Ok(src_meta) = fs::metadata(src) else {
        return true;
    };
    let Ok(src_mtime) = src_meta.modified() else {
        return true;
    };
    pdf_mtime >= src_mtime
}

fn first_error_line(output: &str) -> Option<String> {
    for line in output.lines() {
        let t = line.trim();
        if t.starts_with('!') || t.starts_with("error:") || t.contains(".tex:") {
            let truncated: String = t.chars().take(60).collect();
            return Some(truncated);
        }
    }
    None
}

fn summarize_typst_watch_line(line: &str) -> Option<String> {
    let t = line.trim();
    if t.is_empty() {
        return None;
    }
    if t.contains("compiled successfully") {
        Some(format!("Typst watch: {}", t))
    } else if t.contains("compiled with errors") {
        Some("Typst watch: compiled with errors (C-c C-l for log)".to_string())
    } else if t.starts_with("error:") {
        let short: String = t.chars().take(60).collect();
        Some(format!("Typst watch: {}", short))
    } else {
        None
    }
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for nc in chars.by_ref() {
                if ('@'..='~').contains(&nc) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

impl crate::editor::Editor {
    pub(crate) fn on_doc_saved(&mut self, id: usize, path: &str) -> Option<String> {
        if DocKind::from_filename(path) == Some(DocKind::Typst) {
            let root = resolve_root(path, &self.buf(id).text, DocKind::Typst);
            return self.doc.maybe_auto_watch(root);
        }
        None
    }

    pub(crate) fn poll_doc(&mut self) -> bool {
        let (msg, log_updated, built_latex_root) = self.doc.poll();
        let mut changed = false;
        if log_updated {
            self.sync_doc_log_buffer();
            changed = true;
        }
        if let Some(m) = msg {
            self.set_msg(m);
            changed = true;
        }
        // If a LaTeX build succeeded while vue is linked, forward-sync automatically.
        if let Some(root) = built_latex_root {
            if self.doc.has_sync_sock() && is_vue_viewer(&default_pdf_viewer()) {
                let target = self.current_sync_target();
                let sock = self.doc.ensure_sync_sock();
                let _ = open_pdf(
                    &root,
                    target.as_ref().map(|(p, l)| (p.as_path(), *l)),
                    sock.as_deref(),
                );
            }
        }
        // Handle inverse-search jumps sent from vue (Ctrl+Click).
        if let Some((file, line)) = self.doc.poll_inverse_sync() {
            if let Some(path_str) = file.to_str() {
                if !self.open_file(path_str) {
                    return true;
                }
                let id = self.cur_buf_id();
                if let Some(pt) = self.buf(id).line_to_point(line) {
                    self.windows[self.cur_win].point = pt;
                    self.windows[self.cur_win].reframe = true;
                }
                let fname = file
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path_str.to_string());
                self.set_msg(format!("SyncTeX -> {}:{}", fname, line));
                changed = true;
            }
        }
        changed
    }

    fn current_sync_target(&self) -> Option<(PathBuf, usize)> {
        let id = self.cur_buf_id();
        let b = self.buf(id);
        let fname = b.fname.as_deref()?;
        let pt = self.windows[self.cur_win].point.min(b.text.len());
        let line = b.text[..pt].bytes().filter(|&c| c == b'\n').count() + 1;
        let path = fs::canonicalize(fname).unwrap_or_else(|_| PathBuf::from(fname));
        Some((path, line))
    }

    fn open_doc_pdf(&mut self, root: &Path) -> Result<String, String> {
        let target = self.current_sync_target();
        let sock = if is_vue_viewer(&default_pdf_viewer()) {
            self.doc.ensure_sync_sock()
        } else {
            None
        };
        open_pdf(
            root,
            target.as_ref().map(|(p, l)| (p.as_path(), *l)),
            sock.as_deref(),
        )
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
        self.save_buffer_with_conflict_check(id, &path)
    }

    pub(crate) fn doc_command(&mut self) {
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
            "view" => match self.open_doc_pdf(&root) {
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
                if self.doc.stop_watch_manual() {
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

    pub(crate) fn doc_view(&mut self) {
        let Some((_, root)) = self.current_doc() else {
            self.set_msg("Not a LaTeX (.tex) or Typst (.typ) file");
            return;
        };
        match self.open_doc_pdf(&root) {
            Ok(m) | Err(m) => self.set_msg(m),
        }
    }

    pub(crate) fn doc_show_log(&mut self) {
        let Some(kind) = self
            .doc
            .last_kind
            .or_else(|| self.current_doc().map(|(k, _)| k))
        else {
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
        self.prompt_line(&prompt, "", Some(default), |prefix| {
            let low = prefix.to_ascii_lowercase();
            choices
                .iter()
                .filter(|c| c.to_ascii_lowercase().starts_with(&low))
                .map(|c| (*c).to_string())
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_tex_magic_root() {
        let src = "% !TEX root = ../main.tex\n\\section{Intro}\n";
        let root = resolve_root("chapters/intro.tex", src, DocKind::LaTeX);
        assert_eq!(root, PathBuf::from("chapters/../main.tex"));
    }

    #[test]
    fn resolves_auctex_master() {
        let src = "\\section{Intro}\n%%% Local Variables:\n%%% TeX-master: \"thesis\"\n%%% End:\n";
        let root = resolve_root("paper/ch1.tex", src, DocKind::LaTeX);
        assert_eq!(root, PathBuf::from("paper/thesis.tex"));
    }

    #[test]
    fn strips_ansi_codes() {
        assert_eq!(
            strip_ansi("\x1b[32mcompiled successfully\x1b[0m in 12ms"),
            "compiled successfully in 12ms"
        );
    }
}
