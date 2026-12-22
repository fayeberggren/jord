fn main() {
    if let Err(error) = jord::app::run() {
        eprintln!("Jord: {error}");
        std::process::exit(1);
    }
}
