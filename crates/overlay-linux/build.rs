fn main() {
    #[cfg(target_os = "linux")]
    if let Err(error) = slint_build::compile("ui/region.slint") {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
