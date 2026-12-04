pub mod client;

use std::fs::{self, OpenOptions};
use std::process::{Command, Stdio};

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

pub fn publish(config: &Config, permanent_removal: Option<&str>) -> Result<(), String> {
    let _lock = config.lock()?;
    let git = create_git_wrap(
        config.force_embedded_git()?,
        config.workspace_settings()?.auth,
    );
    let workspace = config.workspace();
    let branch = git
        .current_branch(&workspace)
        .map_err(|error| error.to_string())?;
    let has_commits =
        crate::progress::report("Updating workspace before publishing", git.name(), || {
            git.update_branch(&workspace, &branch)
        })
        .map_err(|error| format!("workspace update failed: {error:#}"))?;
    if !has_commits {
        if let Some(name) = permanent_removal {
            return Err(format!("unknown tool: {name}"));
        }
        println!("No commits to publish.");
        return Ok(());
    }
    let hidden = crate::workspace::hidden_tools(config)?;
    crate::vcs::gitw::prepare_removals(&workspace, &branch, &hidden, permanent_removal)
        .map_err(|error| format!("cannot prepare workspace for publishing: {error:#}"))?;
    crate::progress::report("Publishing workspace", git.name(), || {
        git.push_branch(&workspace, &branch)
    })
    .map_err(|error| format!("workspace push failed: {error:#}"))?;
    if let Some(name) = permanent_removal {
        // Untracked files may still supply a runnable entry after the tracked files are gone.
        if crate::workspace::has_entry(&workspace.join(name)) {
            crate::workspace::hide(config, name)?;
        } else {
            crate::workspace::unhide(config, name)?;
        }
    }
    Ok(())
}

pub fn update(config: &Config) -> Result<(), String> {
    let lock = config.lock()?;
    let settings = config.workspace_settings()?;
    let externals = config.external_repositories()?;
    let git = create_git_wrap(config.force_embedded_git()?, settings.auth);
    let workspace = config.workspace();
    crate::progress::report("Updating workspace", git.name(), || {
        let branch = git.current_branch(&workspace)?;
        git.update_branch(&workspace, &branch)
    })
    .map_err(|error| format!("workspace update failed: {error:#}"))?;

    for url in externals {
        crate::progress::report("Updating external tool repository", "git", || {
            update_external(&config.cache(), &url)
        })
        .map_err(|error| format!("external repository update failed for {url}: {error:#}"))?;
    }
    drop(lock);
    let log_path = config.root.join("ai/index.log");
    start_index_worker(&log_path)
        .map_err(|error| format!("workspace synced; could not start index rebuild: {error}"))?;
    println!(
        "Index rebuild started in the background. Log: {}",
        log_path.display()
    );
    Ok(())
}

fn start_index_worker(log_path: &std::path::Path) -> std::io::Result<()> {
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)?;
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(["update", "index-worker"])
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.spawn()?;
    Ok(())
}

fn update_external(cache: &std::path::Path, url: &str) -> anyhow::Result<()> {
    // External repositories have their own cache and never use workspace credentials.
    let root = cache.join("repositories");
    fs::create_dir_all(&root)?;
    let key = git2::Oid::hash_object(git2::ObjectType::Blob, url.as_bytes())?;
    let destination = root.join(key.to_string());
    if !destination.exists() {
        let staged = tempfile::tempdir_in(&root)?;
        drop(git2::Repository::clone(url, staged.path())?);
        fs::rename(staged.path(), destination)?;
        return Ok(());
    }
    let repo = git2::Repository::open(&destination)?;
    let head = repo.head()?;
    let branch = head
        .shorthand()
        .filter(|_| head.is_branch())
        .ok_or_else(|| anyhow::anyhow!("external repository has no checked-out branch"))?;
    let mut remote = repo.find_remote("origin")?;
    anyhow::ensure!(
        remote.url() == Some(url),
        "external cache origin differs from configured URL"
    );
    let tracking = format!("refs/remotes/origin/{branch}");
    let refspec = format!("+refs/heads/{branch}:{tracking}");
    remote.fetch(&[refspec.as_str()], None, None)?;
    let fetched = repo.find_reference(&tracking)?.peel_to_commit()?;
    let old = head.peel_to_commit()?;
    if old.id() != fetched.id() {
        anyhow::ensure!(
            repo.graph_descendant_of(fetched.id(), old.id())?,
            "external repository history diverged"
        );
        repo.checkout_tree(
            fetched.as_object(),
            Some(git2::build::CheckoutBuilder::new().safe()),
        )?;
        repo.reference(
            &format!("refs/heads/{branch}"),
            fetched.id(),
            true,
            "update external tool",
        )?;
    }
    Ok(())
}
