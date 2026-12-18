# <img src="vmacs.png" width="36" align="absmiddle" alt=""> vmacs

A minimalist, terminal-only Emacs variant written in Rust — zero `ncurses` dependency (uses raw POSIX `termios` and ANSI escape sequences).

`vmacs` started as a fork of Hugh Barney's [Atto Emacs](https://github.com/hughbarney/atto) (originally derived from Anthony Howe's public domain *Anthony's Editor*) and was migrated to Rust.

## Install

No root required (installs to `~/.local/bin/vmacs`, with automatic self-updates):

```sh
curl -fsSL https://raw.githubusercontent.com/dynaroars/vmacs/master/install.sh | sh
```

### Build & Install from Source

Requires only a Rust toolchain (`cargo`):

```sh
./install.sh            # builds release binary and installs to ~/.local/bin/vmacs
./install.sh --remote   # download prebuilt binary from GitHub instead
```

Or build without installing:

```sh
cargo build --release
./target/release/vmacs [filename]
```

Run `vmacs [--] [FILE]` to open one file or start with a scratch buffer.
Use `C-x C-f` to open another file in the same session.
The desktop launcher opens one window per file in `vex` when available.
Use `-h` or `--help` for options and `-v` or `--version` for the version.

## Features

* The editor writes each frame in one flush using the standard library and `libc`.
  AI completion uses `serde_json` for requests and responses.
* **Split panes (Emacs windows):** Horizontal (`C-x 2`) and vertical (`C-x 3`) splits, focus switching (`C-x o`), close current (`C-x 0`) or others (`C-x 1`), with independent files or synchronized views of the same buffer
* **Multi-buffer editing:** Open files (`C-x C-f` with Tab completion), insert files (`C-x i`), write-as (`C-x C-w`), switch buffers (`C-x b` with Tab completion and previous-buffer default), kill (`C-x k`)
* **Auto-reload external file changes:** Unmodified buffers automatically reload when changed on disk; modified buffers prompt `(o)verwrite, (r)eload, (c)ancel` on save
* **Per-buffer Emacs undo ring (`C-_`):** Coalescing undo ring where any non-undo key breaks the chain so `C-_` reverses to redo, with exact cursor and modified-flag restoration
* **Auto-indent on `Enter`:** Preserves leading indentation and indents one extra level after `{`, `[`, `(`, `:`
* **Line:Col modeline:** Live `L{line}:{col}` position indicator in every window's modeline
* **Copilot-style ghost-text autosuggest:** Optional non-blocking cloud AI completion in dim gray (`Tab` to accept, `ESC` to dismiss, `M-n`/`M-p` to cycle) when `GEMINI_API_KEY` or `OPENAI_API_KEY` is set (override model via `VMACS_AI_MODEL`)
* **Live incremental search (`C-s`, `C-r`):** Searches as you type with highlighted matches, wrap-around, and `C-s C-s` recall
* **Visual region selection:** Live reverse-video highlight after `C-SPC` (`C-g` to cancel, `C-x h` select all), with `C-w` cut, `M-w` copy, `C-y` yank (synced with Wayland `wl-copy`/`wl-paste` and macOS `pbcopy`/`pbpaste`), bracketed paste mode, `Tab` / `Shift+Tab` block indent/unindent, and `M-;` language-aware comment/uncomment
* **Recent files & cursor memory:** Persistent recent-files picker (`C-x C-r`) and remembered last cursor position per file
* **Language-aware tabs:** Soft tabs (4 spaces by default; 2 spaces in Markdown/YAML/JSON/JS/TS/CSS/HTML/Ruby; literal `\t` in `Makefile`/Go)
* **File-type-aware syntax highlighting:** Markdown, LaTeX, Typst, Rust, C/C++/JS/TS/Go/Java/Zig, Python/Shell/TOML/YAML, and clean plain text
* **LaTeX & Typst build/watch/preview (`C-c C-c`):** AUCTeX-style smart compile & PDF view (`latexmk`/`pdflatex`/`bibtex`/`clean` for `.tex` with `% !TEX root` & `TeX-master` support; `typst watch` auto-starts on first save of `.typ` files and stops on exit), non-blocking builds with `*TeX output*` / `*Typst output*` log buffer (`C-c C-l`), and detached PDF preview (`C-c C-v`; override viewer via `VMACS_PDF_VIEWER` or LaTeX engine via `VMACS_LATEX_CMD`)
* **Auto-update on startup:** Checks the latest release build in the background (no GitHub API rate limit), downloads and atomically replaces the binary if a newer build exists, and shows `"Updated vmacs to <sha> (restart to use)"` (set `VMACS_NO_AUTOUPDATE=1` to disable)
* **Native UTF-8 support**

## Key Bindings

### Movement

    C-a / Home    Beginning of screen line
    C-e / End     End of screen line
    C-b / Left    Backward character
    C-f / Right   Forward character
    C-p / Up      Previous line
    C-n / Down    Next line
    M-b           Backward word
    M-f           Forward word
    C-v / PgDn    Page down
    M-v / PgUp    Page up
    M-<           Beginning of buffer
    M->           End of buffer
    C-c g / M-g   Goto line

### Editing & Region

    C-d / Del     Delete character forward
    C-h / Bksp    Delete character backward
    C-k           Kill to end of line
    C-SPC         Set mark (starts live region highlight)
    C-x h         Select whole buffer (`mark-whole-buffer`)
    C-g           Quit / cancel active region or prompt
    C-w           Kill (cut) region
    M-w           Copy region
    C-y           Yank (paste)
    M-;           Toggle comment on highlighted region (or current line)
    C-_           Undo (Ctrl+Shift+-; break chain with C-g / movement to redo)
    Tab           Accept ghost suggestion, soft tab, or indent selected region
    Shift+Tab     Unindent current line (or selected region)
    M-n           Next / alternative ghost suggestion
    M-p           Previous ghost suggestion
    ESC           Dismiss ghost suggestion
    M-x           Extended command prompt (Tab completion: `goto-line`, `insert-date`, `version`, ...)
    C-l           Recenter screen (center → top → bottom)

### Search

    C-s           Incremental search forward (live match highlight; C-s again for next / recall last)
    C-r           Incremental search backward
    Enter / ESC   Accept current match
    C-g           Abort search and return to starting point
    M-%           Query replace (`y` replace, `n` skip, `!` replace all, `q` quit)

### Files, Buffers & Windows

    C-x C-f       Find file (Tab completion, ~ expansion)
    C-x C-r       Recent files (interactive: C-n/C-p move, Enter open, d remove, q quit)
    C-x C-v       Find alternate file / reload current file from disk (`Enter` reloads current)
    C-x C-s       Save current buffer
    C-x C-w       Write buffer to a new filename
    C-x i         Insert file at point
    C-x b         Switch buffer (Tab completion; Enter toggles to previous buffer)
    C-x C-b       List buffers (interactive: C-n/C-p move, Enter switch, k kill, q quit)
    C-x k         Kill buffer
    C-x 2         Split window horizontally (top / bottom)
    C-x 3         Split window vertically (left / right)
    C-x o         Switch to other window
    C-x 0         Delete current window
    C-x 1         Delete other windows
    C-x C-c       Exit (prompts if modified buffers exist)

### Markdown TODOs (`.md`)

    C-c C-t       Toggle/cycle TODO state (`- [ ]` ↔ `- [x]`, `# foo` → `# TODO foo` → `# DONE foo` → `# foo`)
    C-c C-c       Toggle TODO state in `.md` buffers
    C-c t         Interactive buffer TODO list (`C-n`/`C-p` move, `Enter` jump, `t`/`Space` toggle, `q` quit)
    Enter         Auto-continue `- [ ] ` on task lines (clears empty checkbox line)

### LaTeX & Typst (`.tex`, `.typ`)

    C-c C-c       Smart build/view prompt (auto-switches default to View after clean build; Tab completes commands)
    C-c C-v       Open generated PDF (prefers `zathura` on Linux, else system viewer; override via `VMACS_PDF_VIEWER`)
    C-c C-l       Show `*TeX output*` / `*Typst output*` compiler log buffer

## Architecture & Releasing

* **Core (`src/`):** `main.rs`, `term.rs`, `key.rs`, `buffer.rs`, `display.rs`, `editor.rs`
* **Extensions (`src/extensions/`):** `ai.rs` (AI ghost-text autocomplete), `clipboard.rs` (Wayland/macOS clipboard), `doc.rs` (LaTeX/Typst), `hilite.rs` (syntax highlighting & tab config), `recent.rs` (recent files & cursor places), `todo.rs` (Markdown TODOs), `update.rs` (self-updater)
* **Publishing a release:** CI does not run on regular pushes; run `./publish.sh [patch|minor|major|X.Y.Z]` to run tests, bump `Cargo.toml`, commit & tag `vX.Y.Z`, install locally, and push the tag so GitHub Actions builds Linux + macOS binaries for both `vX.Y.Z` and `latest`.

## License & Attribution

Released to the public domain.

Derived from [Atto Emacs](https://github.com/hughbarney/atto) by Hugh Barney (2015–2020), which was derived from *Anthony's Editor* by Anthony Howe (1991–1993).
