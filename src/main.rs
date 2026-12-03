mod ai;
mod cli;
mod config;
mod download;
mod runner;
mod types;
mod vcs;
mod workspace;

fn main() {
    if let Err(message) = cli::run() {
        eprintln!("zfr: {message}");
        std::process::exit(1);
    }
}
