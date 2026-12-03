mod ai;
mod cli;
mod config;
mod download;
mod git_backend;
mod runner;
mod types;
mod workspace;

fn main() {
    if let Err(message) = cli::run() {
        eprintln!("zfr: {message}");
        std::process::exit(1);
    }
}
