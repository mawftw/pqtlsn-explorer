//! Checks the published API table before the hourly page build publishes it again, with the same code as the weekly
//! measurement (`apis/src/history.rs`):
//!
//!     apis-history <published apis.json> > apis.json

#[path = "../../../apis/src/history.rs"]
mod history;

use std::io::Read;

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: apis-history <published apis.json>");
        std::process::exit(2);
    };
    let mut text = String::new();
    let read = std::fs::File::open(&path).and_then(|f| f.take(history::MAX_BYTES + 1).read_to_string(&mut text));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    match read.ok().filter(|_| text.len() as u64 <= history::MAX_BYTES).map(|_| history::history(Some(&text), None, now)) {
        Some(Ok(h)) => println!("{h}"),
        Some(Err(e)) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
        None => {
            eprintln!("cannot be read, or too large");
            std::process::exit(1);
        }
    }
}
