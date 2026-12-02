use std::path::Path;
use std::process::Command;

pub fn command(path: &Path) -> Command {
    let mut command = Command::new("uv");
    command.arg("run").arg("--no-project").arg(path);
    command
}
