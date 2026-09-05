fn main() {
    if let Err(error) = jord::renderer::run() {
        eprintln!("Jord: {error}");
        std::process::exit(1);
    }
}
