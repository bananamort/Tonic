#![forbid(unsafe_code)]

fn main() {
    if let Err(err) = tonic_runtime::bootstrap_smoke() {
        eprintln!("tonic-runtime bootstrap failed: {err}");
        std::process::exit(1);
    }
    println!("tonic-runtime: phase-0 baseline ok");
    println!("tonic-runtime: phase-1a headless baseline ok");
    println!("tonic-runtime: phase-1b symbol routing + android framework baseline ok");
}
