use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

mod cli;
mod embedded;

pub use cli::CliGitBackend;
pub use embedded::EmbeddedGitBackend;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct AuthConfig {
    pub username: Option<String>,
    pub token: Option<String>,
    pub ssh_key_path: Option<PathBuf>,
    pub ssh_passphrase: Option<String>,
}

pub trait GitBackend {
    fn name(&self) -> &'static str;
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
    fn set_origin(&self, repo_dir: &Path, url: &str) -> Result<()>;
    fn current_branch(&self, repo_dir: &Path) -> Result<String>;
}

/// Git 的统一入口，调用方无需关心 CLI 与内置引擎的选择。
pub struct Gitw {
    backend: Box<dyn GitBackend>,
}

impl Gitw {
    pub fn new(force_embedded: bool, auth_config: AuthConfig) -> Self {
        Self {
            backend: create_git_backend(force_embedded, auth_config),
        }
    }

    pub fn name(&self) -> &'static str {
        self.backend.name()
    }

    pub fn clone_repo(&self, url: &str, dest: &Path, branch: Option<&str>) -> Result<()> {
        self.backend.clone_repo(url, dest, branch)
    }

    pub fn pull_rebase(&self, repo_dir: &Path, branch: &str) -> Result<()> {
        self.backend.pull_rebase(repo_dir, branch)
    }

    pub fn has_changes(&self, repo_dir: &Path, rel_path: Option<&Path>) -> Result<bool> {
        self.backend.has_changes(repo_dir, rel_path)
    }

    pub fn add_commit_push(
        &self,
        repo_dir: &Path,
        rel_paths: &[&Path],
        commit_msg: &str,
        branch: &str,
    ) -> Result<()> {
        self.backend
            .add_commit_push(repo_dir, rel_paths, commit_msg, branch)
    }

    pub fn set_origin(&self, repo_dir: &Path, url: &str) -> Result<()> {
        self.backend.set_origin(repo_dir, url)
    }

    pub fn current_branch(&self, repo_dir: &Path) -> Result<String> {
        self.backend.current_branch(repo_dir)
    }
}

pub fn create_git_backend(force_embedded: bool, auth_config: AuthConfig) -> Box<dyn GitBackend> {
    if !force_embedded {
        if let Ok(git_bin) = which::which("git") {
            return Box::new(CliGitBackend::new(git_bin, auth_config));
        }
    }
    Box::new(EmbeddedGitBackend::new(auth_config))
}
