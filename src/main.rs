use std::io::Write;

fn main() {
    // Lossy conversion: a non-UTF-8 argument must give an error, not a panic.
    let args = std::env::args_os().map(|a| a.to_string_lossy().into_owned());
    if let Err(e) = wardrive::config::parse_args(args).and_then(wardrive::app::run) {
        let _ = writeln!(std::io::stderr(), "wardrive: {e}");
        std::process::exit(1);
    }
}
