#[cfg(not(target_arch = "wasm32"))]
mod cli;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    cli::main()
}

/// A browser has no command line, only the address of the page.
#[cfg(target_arch = "wasm32")]
fn main() {
    app::run();
}
