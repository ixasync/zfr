mod ai;
mod cli;
mod config;
mod download;
mod progress;
mod runner;
mod setup;
mod types;
mod vcs;
mod workspace;

fn main() {
    let _ = ai::configure_threads_early();
    if let Err(message) = cli::run() {
        eprintln!("zfr: {message}");
        std::process::exit(1);
    }
}
