mod buffer;
mod display;
mod editor;
mod extensions;
mod key;
mod term;

use std::env;
use std::process;

fn main() {
    let mut args = env::args().skip(1);
    let first = args.next();
    let arg = match first.as_deref() {
        Some("-v" | "-V" | "--version") => {
            println!("{}", extensions::update::version_string());
            return;
        }
        Some("-h" | "--help") => {
            println!("Usage: vmacs [--] [FILE]\nC-x C-f open    C-x C-s save    C-x C-c quit");
            return;
        }
        Some("--") => args.next(),
        Some(flag) if flag.starts_with('-') && flag != "-" => {
            eprintln!("vmacs: unknown option '{flag}' (use -- before a filename)");
            process::exit(1);
        }
        _ => first,
    };
    if args.next().is_some() {
        eprintln!("vmacs: expected one file (use C-x C-f to open another)");
        process::exit(1);
    }
    let mut ed = match editor::Editor::new(arg.as_deref()) {
        Ok(ed) => ed,
        Err(e) => {
            eprintln!("vmacs: failed to initialize terminal: {}", e);
            process::exit(1);
        }
    };
    ed.run();
}
