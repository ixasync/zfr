use std::fs;
use std::path::Path;
use std::process::Command;

pub fn clone_workspace(repo: &str, temporary: &Path) -> Result<(), String> {
    let status = Command::new("git")
        .arg("clone")
        .arg("--")
        .arg(repo)
        .arg(temporary)
        .status()
        .map_err(|e| format!("cannot start git: {e}"))?;
    if !status.success() {
        let _ = fs::remove_dir_all(temporary);
        return Err(format!("git clone failed with status {status}"));
    }
    Ok(())
}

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
