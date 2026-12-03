use std::fs;

use crate::config::Config;
use crate::vcs::gitw::{GitWrap, create_git_wrap};

pub fn prepare_workspace(
    config: &Config,
    repo: &str,
    gitwrap: &dyn GitWrap,
    identity: Option<(&str, &str)>,
) -> Result<(), String> {
    let workspace = config.workspace();
    let set_identity = |directory: &std::path::Path| -> anyhow::Result<()> {
        if let Some((name, email)) = identity {
            gitwrap.set_identity(directory, name, email)?;
        }
        Ok(())
    };
    if workspace.join(".git").exists() {
        return crate::progress::report("Updating workspace origin", gitwrap.name(), || {
            gitwrap.ensure_repo_config(&workspace)?;
            gitwrap.set_origin(&workspace, repo)?;
            set_identity(&workspace)
        })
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
    if let Err(error) = crate::progress::report("Cloning workspace", gitwrap.name(), || {
        gitwrap.clone_repo(repo, &temporary, None)?;
        set_identity(&temporary)
    }) {
        let _ = fs::remove_dir_all(&temporary);
        return Err(format!("{} clone failed: {error:#}", gitwrap.name()));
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
    let settings = config.workspace_settings()?;
    settings
        .repo
        .ok_or("configure a personal repository with zfr config first")?;
    let workspace = config.workspace();
    if !workspace.join(".git").exists() {
        return Err("workspace is not a Git repository; run zfr config".into());
    }
    let gitwrap = create_git_wrap(config.force_embedded_git()?, settings.auth);
    let branch = gitwrap
        .current_branch(&workspace)
        .map_err(|error| format!("cannot read branch: {error:#}"))?;
    match operation {
        "pull" => gitwrap.pull_rebase(&workspace, &branch),
        "push" => {
            gitwrap.add_commit_push(&workspace, &[], "Update workspace scripts", &branch, true)
        }
        _ => return Err(format!("unsupported Git operation: {operation}")),
    }
    .map_err(|error| format!("{} {operation} failed: {error:#}", gitwrap.name()))
}
