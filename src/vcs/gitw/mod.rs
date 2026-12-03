use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

mod embedded;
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
    fn pull_rebase(&self, repo_dir: &Path, branch: &str) -> Result<()>;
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

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;
    use git2::Repository;
    use std::fs;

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
