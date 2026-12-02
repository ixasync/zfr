use std::path::Path;
use std::process::Command;

pub fn sync_workspace(workspace: &Path, operation: &str) -> Result<(), String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(workspace).arg(operation);
    if operation == "pull" {
        command.arg("--ff-only");
    }
    let status = command
        .status()
        .map_err(|e| format!("cannot start git: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("git {operation} failed with status {status}"))
    }
}
