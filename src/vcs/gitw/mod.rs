use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

mod embedded;
mod merge;
mod removal;
pub use removal::prepare_removals;
mod sanitize;
mod system;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct AuthConfig {
    pub username: Option<String>,
    pub token: Option<String>,
    pub ssh_key_path: Option<PathBuf>,
    pub ssh_passphrase: Option<String>,
}

pub trait GitWrap {
    fn name(&self) -> &'static str;
    fn check_remote(&self, cwd: &Path, url: &str) -> Result<()>;
    fn clone_repo(&self, url: &str, dest: &Path, branch: Option<&str>) -> Result<()>;
    fn fetch_workspace(&self, repo_dir: &Path) -> Result<()>;
    fn push_branch(&self, repo_dir: &Path, branch: &str) -> Result<()>;
    fn update_branch(&self, repo_dir: &Path, branch: &str) -> Result<bool> {
        self.fetch_workspace(repo_dir)?;
        merge::update_branch(repo_dir, branch)
    }
    fn has_changes(&self, repo_dir: &Path, rel_path: Option<&Path>) -> Result<bool>;
    fn add_commit_push(
        &self,
        repo_dir: &Path,
        rel_paths: &[&Path],
        commit_msg: &str,
        branch: &str,
        mark_executable: bool,
    ) -> Result<()>;
    fn set_identity(&self, repo_dir: &Path, name: &str, email: &str) -> Result<()>;
    fn ensure_repo_config(&self, repo_dir: &Path) -> Result<()> {
        sanitize::ensure_repo_standards(repo_dir)
    }
    fn set_origin(&self, repo_dir: &Path, url: &str) -> Result<()>;
    fn current_branch(&self, repo_dir: &Path) -> Result<String>;
}

pub fn create_git_wrap(force_embedded: bool, auth_config: AuthConfig) -> Box<dyn GitWrap> {
    if !force_embedded {
        if let Ok(git_bin) = which::which("git") {
            return Box::new(system::SystemGit::new(git_bin, auth_config));
        }
    }
    Box::new(embedded::EmbeddedGit::new(auth_config))
}

pub fn commit_tool(root: &Path, installed: &Path, alias: &str) -> Result<()> {
    let repo = git2::Repository::open(root)?;
    ensure!(
        repo.state() == git2::RepositoryState::Clean,
        "finish the pending Git operation first"
    );
    let mut index = repo.index()?;
    let selected = installed.strip_prefix(root)?;
    sanitize::validate_selection(&index, &[selected])?;
    let parent = match repo.head() {
        Ok(head) => Some(head.peel_to_commit()?),
        Err(error) if error.code() == git2::ErrorCode::UnbornBranch => None,
        Err(error) => return Err(error.into()),
    };
    // Build the commit from HEAD so unrelated staged changes stay in the index.
    let mut snapshot = git2::Index::new()?;
    if let Some(parent) = &parent {
        snapshot.read_tree(&parent.tree()?)?;
    }
    let mut pending = vec![installed.to_owned()];
    while let Some(path) = pending.pop() {
        if path.symlink_metadata()?.is_dir() {
            for item in std::fs::read_dir(path)? {
                pending.push(item?.path());
            }
            continue;
        }
        let relative = path.strip_prefix(root)?;
        #[cfg(unix)]
        if sanitize::script_path(relative) {
            use std::os::unix::fs::PermissionsExt;
            let permissions = path.metadata()?.permissions();
            if permissions.mode() & 0o100 == 0 {
                let mode = permissions.mode() | ((permissions.mode() & 0o444) >> 2) | 0o100;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))?;
            }
        }
        index.add_path(relative)?;
        let mut entry = index
            .get_path(relative, 0)
            .context("missing imported file in index")?;
        if sanitize::script_path(relative) && entry.mode == 0o100644 {
            entry.mode = 0o100755;
            index.add(&entry)?;
        }
        snapshot.add(&entry)?;
    }
    let tree = repo.find_tree(snapshot.write_tree_to(&repo)?)?;
    if parent
        .as_ref()
        .is_none_or(|commit| commit.tree_id() != tree.id())
    {
        let signature = repo.signature()?;
        let parents: Vec<_> = parent.iter().collect();
        repo.commit(
            Some("HEAD"),
            &signature,
            &signature,
            &format!("Update {alias}"),
            &tree,
            &parents,
        )?;
    }
    index.write()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;
    use git2::Repository;
    use std::fs;

    #[test]
    fn importing_a_script_commits_only_its_changes() -> Result<()> {
        let root = tempfile::tempdir()?;
        let repo = Repository::init(root.path())?;
        let mut config = repo.config()?;
        config.set_str("user.name", "tester")?;
        config.set_str("user.email", "tester@local")?;
        let staged = Path::new("other.txt");
        fs::write(root.path().join(staged), "unrelated")?;
        let mut index = repo.index()?;
        index.add_path(staged)?;
        index.write()?;

        let tool = root.path().join("test/showme");
        fs::create_dir_all(&tool)?;
        let script = tool.join("run.ps1");
        fs::write(&script, "echo first")?;
        commit_tool(root.path(), &script, "test/showme")?;
        let first = repo.head()?.peel_to_commit()?;
        assert!(first.tree()?.get_path(staged).is_err());
        assert!(repo.index()?.get_path(staged, 0).is_some());
        commit_tool(root.path(), &script, "test/showme")?;
        assert_eq!(repo.head()?.target(), Some(first.id()));
        fs::write(&script, "echo second")?;
        commit_tool(root.path(), &script, "test/showme")?;
        let second = repo.head()?.peel_to_commit()?;
        assert_eq!(second.parent_id(0)?, first.id());
        let blob = second
            .tree()?
            .get_path(Path::new("test/showme/run.ps1"))?
            .id();
        assert_eq!(repo.find_blob(blob)?.content(), b"echo second");
        Ok(())
    }

    fn verify_publish(git: &dyn GitWrap) -> Result<()> {
        let dir = tempfile::tempdir()?;
        let remote = dir.path().join("remote.git");
        let bare = Repository::init_bare(&remote)?;
        let url = remote.to_str().context("invalid test path")?;
        let first = dir.path().join("first");
        let other = dir.path().join("other");
        git.clone_repo(url, &first, None)?;
        git.set_identity(&first, "tester", "tester@local")?;
        let branch = git.current_branch(&first)?;
        assert!(!git.update_branch(&first, &branch)?);

        let path = Path::new("test/showme/run.ps1");
        fs::create_dir_all(first.join("test/showme"))?;
        fs::write(first.join(path), "base")?;
        commit_tool(&first, &first.join(path), "test/showme")?;
        assert!(git.update_branch(&first, &branch)?);
        git.push_branch(&first, &branch)?;
        git.clone_repo(url, &other, Some(&branch))?;
        git.set_identity(&other, "tester", "tester@local")?;
        fs::write(other.join(path), "remote")?;
        commit_tool(&other, &other.join(path), "test/showme")?;
        let shell = Path::new("test/showme/run.sh");
        fs::write(other.join(shell), "remote shell")?;
        commit_tool(&other, &other.join(shell), "test/showme")?;
        git.push_branch(&other, &branch)?;

        fs::write(first.join(path), "local")?;
        commit_tool(&first, &first.join(path), "test/showme")?;
        fs::write(first.join("draft.txt"), "unpublished")?;
        git.update_branch(&first, &branch)?;
        git.push_branch(&first, &branch)?;
        let commit = bare
            .find_reference(&format!("refs/heads/{branch}"))?
            .peel_to_commit()?;
        assert_eq!(commit.parent_count(), 2);
        let tree = commit.tree()?;
        assert_eq!(
            bare.find_blob(tree.get_path(path)?.id())?.content(),
            b"local"
        );
        assert_eq!(
            bare.find_blob(tree.get_path(shell)?.id())?.content(),
            b"remote shell"
        );
        assert!(tree.get_path(Path::new("draft.txt")).is_err());
        assert_eq!(fs::read(first.join(shell))?, b"remote shell");
        Ok(())
    }

    #[test]
    fn embedded_publishes_after_merging_local_scripts() -> Result<()> {
        verify_publish(&embedded::EmbeddedGit::new(AuthConfig::default()))
    }

    #[test]
    fn system_git_publishes_after_merging_local_scripts_when_installed() -> Result<()> {
        if let Ok(git) = which::which("git") {
            verify_publish(&system::SystemGit::new(git, AuthConfig::default()))?;
        }
        Ok(())
    }

    fn verify_push(backend: &dyn GitWrap, selected: &[&Path]) -> Result<()> {
        let dir = tempfile::tempdir()?;
        let remote = dir.path().join("remote.git");
        let bare = Repository::init_bare(&remote)?;
        let local = dir.path().join("local");
        backend.clone_repo(remote.to_str().context("invalid test URL")?, &local, None)?;
        backend.set_identity(&local, "tester", "tester@local")?;
        let mut config = Repository::open(&local)?
            .config()?
            .open_level(git2::ConfigLevel::Local)?;
        for &(key, expected) in sanitize::CONFIG {
            assert_eq!(config.get_string(key)?, expected);
        }
        // 模拟不跟踪 Unix 执行位的平台，验证远端树中的模式。
        config.set_bool("core.filemode", false)?;
        let script = Path::new("测试工具.sh");
        for &(name, expected) in sanitize::STANDARDS {
            assert_eq!(fs::read_to_string(local.join(name))?, expected);
        }
        fs::write(local.join(".editorconfig"), "root = false\n")?;
        let original = "#!/bin/sh\r\necho 你好\r\n".as_bytes();
        fs::write(local.join(script), original)?;
        #[cfg(unix)]
        let mode_before = {
            use std::os::unix::fs::PermissionsExt;
            fs::metadata(local.join(script))?.permissions().mode()
        };
        let branch = backend.current_branch(&local)?;
        backend.add_commit_push(&local, selected, "新增脚本", &branch, true)?;
        assert_eq!(fs::read(local.join(script))?.as_slice(), original);
        assert_eq!(
            fs::read_to_string(local.join(".editorconfig"))?,
            "root = false\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(local.join(script))?.permissions().mode(),
                mode_before
            );
        }
        let commit = bare
            .find_reference(&format!("refs/heads/{branch}"))?
            .peel_to_commit()?;
        assert_eq!(commit.message().map(str::trim_end), Some("新增脚本"));
        let tree = commit.tree()?;
        let entry = tree.get_path(script)?;
        assert_eq!(entry.filemode(), 0o100755);
        assert_eq!(
            bare.find_blob(entry.id())?.content(),
            "#!/bin/sh\necho 你好\n".as_bytes()
        );
        Ok(())
    }

    #[test]
    fn embedded_pushes_utf8_executable() -> Result<()> {
        verify_push(
            &embedded::EmbeddedGit::new(AuthConfig::default()),
            &[Path::new("测试工具.sh")],
        )
    }

    #[test]
    fn system_git_pushes_utf8_executable_when_installed() -> Result<()> {
        if let Ok(git) = which::which("git") {
            verify_push(&system::SystemGit::new(git, AuthConfig::default()), &[])?;
        }
        Ok(())
    }
}
