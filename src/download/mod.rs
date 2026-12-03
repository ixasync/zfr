use std::fs;

use crate::config::Config;
use crate::git_backend::{AuthConfig, create_git_backend};

pub fn prepare_workspace(config: &Config, repo: &str, token: Option<&str>) -> Result<(), String> {
    let backend = create_git_backend(
        config.force_embedded_git()?,
        AuthConfig {
            token: token.map(str::to_owned),
            ..Default::default()
        },
    );
    let workspace = config.workspace();
    if workspace.join(".git").exists() {
        return backend
            .set_origin(&workspace, repo)
            .map_err(|error| error.to_string());
    }
    if fs::read_dir(&workspace)
        .map_err(|error| error.to_string())?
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
    if let Err(error) = backend.clone_repo(repo, &temporary, None) {
        let _ = fs::remove_dir_all(&temporary);
        return Err(format!("{} clone failed: {error:#}", backend.name()));
    }
    fs::remove_dir(&workspace)
        .map_err(|error| format!("cannot replace empty workspace: {error}"))?;
    if let Err(error) = fs::rename(&temporary, &workspace) {
        let _ = fs::create_dir(&workspace);
        return Err(format!("cannot install cloned workspace: {error}"));
    }
    Ok(())
}

pub fn sync_workspace(config: &Config, operation: &str) -> Result<(), String> {
    let _lock = config.lock()?;
    let (repo, token) = config.workspace_settings()?;
    repo.ok_or("configure a personal repository with zfr config first")?;
    let workspace = config.workspace();
    if !workspace.join(".git").exists() {
        return Err("workspace is not a Git repository; run zfr config".into());
    }
    let backend = create_git_backend(
        config.force_embedded_git()?,
        AuthConfig {
            token,
            ..Default::default()
        },
    );
    let branch = backend
        .current_branch(&workspace)
        .map_err(|error| format!("cannot read branch: {error:#}"))?;
    match operation {
        "pull" => backend.pull_rebase(&workspace, &branch),
        "push" => backend.add_commit_push(&workspace, &[], "Update workspace scripts", &branch),
        _ => return Err(format!("unsupported Git operation: {operation}")),
    }
    .map_err(|error| format!("{} {operation} failed: {error:#}", backend.name()))
}
