# Project Instructions (`vmacs`)

## Core Principles
- **Standard library first:** Keep dependencies minimal (`libc` only in `Cargo.toml`). Never add external crates unless explicitly requested.
- **Lean, clean code:** Prefer small, direct, readable implementations over heavy abstractions, frameworks, or feature creep. Optimize for code simplicity and low maintenance burden rather than binary size.
- **Pragmatic Emacs feel:** Match standard Emacs keybindings and muscle memory where it is simple and clean, but skip heavy Emacs subsystems (no Lisp, no backup `~` or `.#` lockfiles, no full AST/LSP engines).
- **Before adding features:** Ask whether the complexity is worth the value; prefer trimming or simplifying existing code over layering on more state.
- **Install after changes:** After every code change, run `./install.sh` to rebuild and install `vmacs`.
