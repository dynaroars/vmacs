# Project Instructions (`vmacs`)

## Core Principles
- **Minimize both maintained code and dependencies.**
  Start with the standard library and `libc`.
  Use an established, well-maintained crate when it substantially simplifies the code or handles a difficult problem more reliably.
  Weigh that benefit against the crate's dependencies, integration work, and ongoing maintenance.
- **Lean, clean code:** Prefer small, direct, readable implementations over heavy abstractions, frameworks, or feature creep. Optimize for code simplicity and low maintenance burden rather than binary size.
- **Pragmatic Emacs feel:** Match standard Emacs keybindings and muscle memory where it is simple and clean, but skip heavy Emacs subsystems (no Lisp, no backup `~` or `.#` lockfiles, no full AST/LSP engines).
- **Before adding features:** Ask whether the complexity is worth the value; prefer trimming or simplifying existing code over layering on more state.
- **Install after changes:** After every code change, run `./install.sh` to rebuild and install `vmacs`.

## Sibling Repo (`../vex`)
`vex` (`../vex`) is the companion Wayland terminal emulator that `vmacs.desktop` launches `vmacs` inside by default (`vex -i vmacs -- vmacs %F`). Whenever changing terminal I/O, escape sequences, colors/OSC queries, key/mouse handling, bracketed paste, or resizing:
- Check `../vex/src/term.rs`, `../vex/src/wayland.rs`, and `../vex/src/main.rs` to make sure `vex` supports the sequences and behavior `vmacs` relies on (initial PTY `winsize` & `SIGWINCH`, OSC 10/11, `?1049h`, `?2004h`, `?1000h`/`?1006h`, key encoding).
- Run `cargo test` in both `vmacs` and `../vex` (and reinstall both via `./install.sh` if both changed).
