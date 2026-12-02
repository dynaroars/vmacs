# vmacs

A minimalist, terminal-only Emacs variant written in Rust — zero `ncurses` dependency (uses raw POSIX `termios` and ANSI escape sequences).

`vmacs` started as a fork of Hugh Barney's [Atto Emacs](https://github.com/hughbarney/atto) (originally derived from Anthony Howe's public domain *Anthony's Editor*) and was migrated to Rust.

## Install

No root required (installs to `~/.local/bin/vmacs`, with automatic self-updates):

```sh
curl -fsSL https://raw.githubusercontent.com/dynaroars/vmacs/master/install.sh | sh
```

### Build from Source

Requires only a Rust toolchain (`cargo`):

```sh
cargo build --release
./target/release/vmacs [filename]
```

## Features

* **Fast & tiny:** ~350 KB stripped binary, zero `ncurses` dependency, single-flush ANSI rendering
* **Split panes (Emacs windows):** Horizontal (`C-x 2`) and vertical (`C-x 3`) splits, focus switching (`C-x o`), close current (`C-x 0`) or others (`C-x 1`), with independent files or synchronized views of the same buffer
* **Multi-buffer editing:** Open files (`C-x C-f` with Tab completion), insert files (`C-x i`), write-as (`C-x C-w`), switch buffers (`C-x b` with Tab completion and previous-buffer default), kill (`C-x k`)
* **Per-buffer undo & redo (`C-_` / `M-_`):** Coalescing undo/redo stack with exact cursor and modified-flag restoration
* **Auto-indent on `Enter`:** Preserves leading indentation and indents one extra level after `{`, `[`, `(`, `:`
* **Line:Col modeline:** Live `L{line}:{col}` position indicator in every window's modeline
* **Copilot-style ghost-text autosuggest:** Instant offline buffer-word completion in dim gray (`Tab` to accept, `ESC` to dismiss), plus optional non-blocking cloud AI completion when `GEMINI_API_KEY` or `OPENAI_API_KEY` is set (override model via `VMACS_AI_MODEL`)
* **Live incremental search (`C-s`, `C-r`):** Searches as you type with highlighted matches, wrap-around, and `C-s C-s` recall
* **Visual region selection:** Live reverse-video highlight after `C-SPC` (`C-g` to cancel), with `C-w` cut, `M-w` copy, `C-y` yank, and `Tab` / `Shift+Tab` block indent/unindent
* **Language-aware tabs:** Soft tabs (4 spaces by default; 2 spaces in Markdown/YAML/JSON/JS/TS/CSS/HTML/Ruby; literal `\t` in `Makefile`/Go)
* **File-type-aware syntax highlighting:** Markdown, LaTeX, Typst, Rust, C/C++/JS/TS/Go/Java/Zig, Python/Shell/TOML/YAML, and clean plain text
* **LaTeX & Typst build/watch/preview (`C-c C-c`):** AUCTeX-style smart compile & PDF view (`latexmk`/`pdflatex`/`bibtex`/`clean` for `.tex` with `% !TEX root` & `TeX-master` support; `typst compile` and live background `typst watch` for `.typ`), non-blocking builds with `*TeX output*` / `*Typst output*` log buffer (`C-c C-l`), and detached PDF preview (`C-c C-v`; override viewer via `VMACS_PDF_VIEWER` or LaTeX engine via `VMACS_LATEX_CMD`)
* **Auto-update on startup:** Checks the latest rolling `master` build in the background (no GitHub API rate limit, no manual releases needed), downloads and atomically replaces the binary if a newer commit exists, and shows `"Updated vmacs to <sha> (restart to use)"` (set `VMACS_NO_AUTOUPDATE=1` to disable)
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
    C-g           Quit / cancel active region or prompt
    C-w           Kill (cut) region
    M-w           Copy region
    C-y           Yank (paste)
    C-_           Undo (Ctrl+Shift+-)
    M-_           Redo (Alt+Shift+-)
    Tab           Accept ghost suggestion, soft tab, or indent selected region
    Shift+Tab     Unindent current line (or selected region)
    M-n           Next / alternative ghost suggestion
    M-p           Previous ghost suggestion
    ESC           Dismiss ghost suggestion
    C-l           Redraw screen

### Search

    C-s           Incremental search forward (live match highlight; C-s again for next / recall last)
    C-r           Incremental search backward
    Enter / ESC   Accept current match
    C-g           Abort search and return to starting point

### Files, Buffers & Windows

    C-x C-f       Find file (Tab completion, ~ expansion)
    C-x C-s       Save current buffer
    C-x C-w       Write buffer to a new filename
    C-x i         Insert file at point
    C-x b         Switch buffer (Tab completion; Enter toggles to previous buffer)
    C-x k         Kill buffer
    C-x 2         Split window horizontally (top / bottom)
    C-x 3         Split window vertically (left / right)
    C-x o         Switch to other window
    C-x 0         Delete current window
    C-x 1         Delete other windows
    C-x C-c       Exit (prompts if modified buffers exist)

### LaTeX & Typst (`.tex`, `.typ`)

    C-c C-c       Smart build/view prompt (auto-switches default to View after clean build; Tab completes commands)
    C-c C-v       Open generated PDF in system viewer (or `VMACS_PDF_VIEWER`)
    C-c C-w       Toggle live `typst watch` background compiler (for `.typ` files)
    C-c C-l       Show `*TeX output*` / `*Typst output*` compiler log buffer

## License & Attribution

Released to the public domain.

Derived from [Atto Emacs](https://github.com/hughbarney/atto) by Hugh Barney (2015–2020), which was derived from *Anthony's Editor* by Anthony Howe (1991–1993).
