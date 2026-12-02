mod buffer;
mod display;
mod doc;
mod editor;
mod hilite;
mod key;
mod suggest;
mod term;
mod update;

use std::env;
use std::process;

fn main() {
    let arg = env::args().nth(1);
    if matches!(arg.as_deref(), Some("--version" | "-V")) {
        println!("{}", update::version_string());
        return;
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
