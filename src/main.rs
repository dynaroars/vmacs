mod buffer;
mod display;
mod editor;
mod extensions;
mod key;
mod term;

use std::env;
use std::process;

fn main() {
    let arg = env::args().nth(1);
    if matches!(arg.as_deref(), Some("--version" | "-V")) {
        println!("{}", extensions::update::version_string());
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
