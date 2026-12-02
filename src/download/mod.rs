use std::fs;
use std::path::Path;
use std::process::Command;

use crate::config::Config;

pub fn prepare_workspace(config: &Config, repo: &str, token: Option<&str>) -> Result<(), String> {
    let workspace = config.workspace();
    if workspace.join(".git").exists() {
        return set_remote(&workspace, repo);
    }
    if fs::read_dir(&workspace)
        .map_err(|e| e.to_string())?
        .next()
        .is_some()
    {
        return Err(format!(
            "{} contains local tools but is not a Git repository; move or commit them before configuring a remote",
            workspace.display()
        ));
    }
    let temporary = config.root.join("workspace.tmp");
    if temporary.exists() {
        return Err(format!(
            "remove or resolve pending clone: {}",
            temporary.display()
        ));
    }
    let mut command = Command::new("git");
    apply_token(&mut command, config, repo, token)?;
    command.arg("clone").arg("--").arg(repo).arg(&temporary);
    let status = command
        .status()
        .map_err(|e| format!("cannot start git: {e}"))?;
    if !status.success() {
        let _ = fs::remove_dir_all(&temporary);
        return Err(format!("git clone failed with status {status}"));
    }
    fs::remove_dir(&workspace).map_err(|e| format!("cannot replace empty workspace: {e}"))?;
    if let Err(error) = fs::rename(&temporary, &workspace) {
        let _ = fs::create_dir(&workspace);
        return Err(format!("cannot install cloned workspace: {error}"));
    }
    Ok(())
}

pub fn sync_workspace(config: &Config, operation: &str) -> Result<(), String> {
    let _lock = config.lock()?;
    let (repo, token) = config.workspace_settings()?;
    let repo = repo.ok_or("configure a personal repository with zfr config first")?;
    let workspace = config.workspace();
    if !workspace.join(".git").exists() {
        return Err("workspace is not a Git repository; run zfr config".into());
    }
    let mut command = Command::new("git");
    apply_token(&mut command, config, &repo, token.as_deref())?;
    command.arg("-C").arg(&workspace).arg(operation);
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

fn set_remote(workspace: &Path, repo: &str) -> Result<(), String> {
    let exists = Command::new("git")
        .arg("-C")
        .arg(workspace)
        .args(["remote", "get-url", "origin"])
        .output()
        .map_err(|e| format!("cannot start git: {e}"))?
        .status
        .success();
    let mut command = Command::new("git");
    command.arg("-C").arg(workspace).arg("remote");
    if exists {
        command.arg("set-url");
    } else {
        command.arg("add");
    }
    let status = command
        .arg("origin")
        .arg(repo)
        .status()
        .map_err(|e| format!("cannot start git: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("cannot configure origin: {status}"))
    }
}

fn apply_token(
    command: &mut Command,
    config: &Config,
    repo: &str,
    token: Option<&str>,
) -> Result<(), String> {
    let Some(token) = token.filter(|value| !value.is_empty() && repo.starts_with("https://"))
    else {
        return Ok(());
    };
    let helper = config.root.join("self").join(if cfg!(windows) {
        "git-askpass.cmd"
    } else {
        "git-askpass.sh"
    });
    if !helper.exists() {
        let script = if cfg!(windows) {
            "@echo off\r\nset \"ZFR_GIT_PROMPT=%~1\"\r\npowershell.exe -NoProfile -Command \"if ($env:ZFR_GIT_PROMPT -match 'Username') { [Console]::Out.Write('x-access-token') } else { [Console]::Out.Write($env:ZFR_GIT_TOKEN) }\"\r\n"
        } else {
            "#!/bin/sh\ncase \"$1\" in\n  *Username*|*username*) printf '%s\\n' 'x-access-token' ;;\n  *) printf '%s\\n' \"$ZFR_GIT_TOKEN\" ;;\nesac\n"
        };
        fs::write(&helper, script)
            .map_err(|e| format!("cannot create Git credential helper: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&helper, fs::Permissions::from_mode(0o700))
                .map_err(|e| format!("cannot set Git credential helper permissions: {e}"))?;
        }
    }
    command.arg("-c").arg("credential.helper=");
    command
        .env("GIT_ASKPASS", helper)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("ZFR_GIT_TOKEN", token);
    Ok(())
}
