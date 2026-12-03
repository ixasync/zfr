use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

mod embedded;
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
    ) -> Result<()>;
    fn set_identity(&self, repo_dir: &Path, name: &str, email: &str) -> Result<()>;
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
