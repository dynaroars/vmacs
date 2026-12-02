mod buffer;
mod display;
mod editor;
mod hilite;
mod key;
mod suggest;
mod term;

use std::env;
use std::process;

fn main() {
    let file = env::args().nth(1);
    let mut ed = match editor::Editor::new(file.as_deref()) {
        Ok(ed) => ed,
        Err(e) => {
            eprintln!("vmacs: failed to initialize terminal: {}", e);
            process::exit(1);
        }
    };
    ed.run();
}
