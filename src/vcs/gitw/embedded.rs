use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use git2::{
    Cred, CredentialType, FetchOptions, IndexAddOption, PushOptions, RemoteCallbacks, Repository,
    Signature, StatusOptions,
    build::{CheckoutBuilder, RepoBuilder},
};

use super::{AuthConfig, GitWrap};

pub(super) struct EmbeddedGit {
    auth: AuthConfig,
}

impl EmbeddedGit {
    pub(super) fn new(auth: AuthConfig) -> Self {
        Self { auth }
    }

    fn callbacks(&self) -> RemoteCallbacks<'_> {
        let mut attempts = 0;
        let mut tried_agent = false;
        let mut callbacks = RemoteCallbacks::new();
        callbacks.credentials(move |_url, username_from_url, allowed| {
            attempts += 1;
            if attempts > 3 {
                return Err(git2::Error::from_str(
                    "Git authentication failed after 3 attempts",
                ));
            }
            let username = self
                .auth
                .username
                .as_deref()
                .or(username_from_url)
                .unwrap_or("git");
            // HTTPS 优先使用显式 token，再读取常见环境变量。
            if allowed.contains(CredentialType::USER_PASS_PLAINTEXT) {
                let token = self
                    .auth
                    .token
                    .clone()
                    .filter(|value| !value.is_empty())
                    .or_else(|| {
                        ["GIT_TOKEN", "GITHUB_TOKEN", "GITEE_TOKEN"]
                            .iter()
                            .find_map(|name| {
                                std::env::var(name).ok().filter(|value| !value.is_empty())
                            })
                    });
                if let Some(token) = token {
                    return Cred::userpass_plaintext(username, &token);
                }
            }
            // SSH agent 失败后，下一次认证回调改用私钥，避免反复提交同一凭证。
            if allowed.contains(CredentialType::SSH_KEY) {
                if !tried_agent {
                    tried_agent = true;
                    if let Ok(cred) = Cred::ssh_key_from_agent(username) {
                        return Ok(cred);
                    }
                }
                let key = self
                    .auth
                    .ssh_key_path
                    .clone()
                    .or_else(default_ssh_key)
                    .ok_or_else(|| git2::Error::from_str("SSH key not found"))?;
                return Cred::ssh_key(username, None, &key, self.auth.ssh_passphrase.as_deref());
            }
            if allowed.contains(CredentialType::USERNAME) {
                return Cred::username(username);
            }
            if allowed.contains(CredentialType::DEFAULT) {
                return Cred::default();
            }
            Err(git2::Error::from_str(
                "no supported Git credential available",
            ))
        });
        callbacks
    }

    fn fetch_options(&self) -> FetchOptions<'_> {
        let mut options = FetchOptions::new();
        let mut callbacks = self.callbacks();
        let mut last = None::<std::time::Instant>;
        let mut finished = false;
        callbacks.transfer_progress(move |stats| {
            let total = stats.total_objects();
            let received = stats.received_objects();
            if total > 0
                && !finished
                && (received == total || last.is_none_or(|time| time.elapsed().as_secs() >= 1))
            {
                eprintln!(
                    "Received {received}/{total} objects ({} bytes).",
                    stats.received_bytes()
                );
                last = Some(std::time::Instant::now());
                finished = received == total;
            }
            true
        });
        options.remote_callbacks(callbacks);
        options
    }
}

fn default_ssh_key() -> Option<PathBuf> {
    let ssh = dirs::home_dir()?.join(".ssh");
    ["id_ed25519", "id_rsa"]
        .iter()
        .map(|name| ssh.join(name))
        .find(|path| path.is_file())
}

impl GitWrap for EmbeddedGit {
    fn name(&self) -> &'static str {
        "embedded"
    }

    fn check_remote(&self, _cwd: &Path, url: &str) -> Result<()> {
        let mut remote = git2::Remote::create_detached(url)?;
        eprintln!("Connecting to the remote with libgit2...");
        let connection =
            remote.connect_auth(git2::Direction::Fetch, Some(self.callbacks()), None)?;
        let refs = connection.list()?.len();
        eprintln!("Remote advertised {refs} references.");
        Ok(())
    }

    fn clone_repo(&self, url: &str, dest: &Path, branch: Option<&str>) -> Result<()> {
        let mut builder = RepoBuilder::new();
        builder.fetch_options(self.fetch_options());
        if let Some(branch) = branch {
            builder.branch(branch);
        }
        builder
            .clone(url, dest)
            .with_context(|| format!("cannot clone {url}"))?;
        Ok(())
    }

    fn pull_rebase(&self, repo_dir: &Path, branch: &str) -> Result<()> {
        let repo = Repository::open(repo_dir)?;
        if self.has_changes(repo_dir, None)? {
            bail!("workspace has local changes; commit them before pulling");
        }
        let current = repo
            .head()?
            .shorthand()
            .context("detached HEAD")?
            .to_owned();
        if current != branch {
            bail!("current branch {current} differs from requested branch {branch}");
        }
        let mut remote = repo.find_remote("origin")?;
        remote.fetch(&[branch], Some(&mut self.fetch_options()), None)?;
        let mut fetched_id = None;
        repo.fetchhead_foreach(|name, _, oid, _| {
            if name == format!("refs/heads/{branch}") {
                fetched_id = Some(*oid);
            }
            true
        })?;
        let fetched =
            repo.find_annotated_commit(fetched_id.context("branch missing from FETCH_HEAD")?)?;
        let (analysis, _) = repo.merge_analysis(&[&fetched])?;
        if analysis.is_up_to_date() {
            return Ok(());
        }
        if analysis.is_fast_forward() {
            // 工作区已确认干净，更新分支引用后将工作树切到远端提交。
            let refname = format!("refs/heads/{branch}");
            repo.find_reference(&refname)?
                .set_target(fetched.id(), "fast-forward origin")?;
            repo.set_head(&refname)?;
            repo.checkout_head(Some(CheckoutBuilder::new().force()))?;
            return Ok(());
        }
        bail!(
            "local and origin/{branch} have diverged; resolve the conflict with Git before pulling"
        )
    }

    fn has_changes(&self, repo_dir: &Path, rel_path: Option<&Path>) -> Result<bool> {
        let repo = Repository::open(repo_dir)?;
        let mut options = StatusOptions::new();
        options.include_untracked(true).recurse_untracked_dirs(true);
        if let Some(path) = rel_path {
            options.pathspec(path);
        }
        Ok(!repo.statuses(Some(&mut options))?.is_empty())
    }

    fn add_commit_push(
        &self,
        repo_dir: &Path,
        rel_paths: &[&Path],
        commit_msg: &str,
        branch: &str,
    ) -> Result<()> {
        let repo = Repository::open(repo_dir)?;
        let current = repo
            .head()
            .ok()
            .and_then(|head| head.shorthand().map(str::to_owned));
        if current.as_deref().is_some_and(|name| name != branch) {
            bail!("current branch differs from requested branch {branch}");
        }
        let mut index = repo.index()?;
        if rel_paths.is_empty() {
            index.add_all(["*"], IndexAddOption::DEFAULT, None)?;
            index.update_all(["*"], None)?;
        } else {
            for path in rel_paths {
                if repo_dir.join(path).exists() {
                    index.add_path(path)?;
                } else {
                    index.remove_path(path)?;
                }
            }
        }
        index.write()?;
        let tree_id = index.write_tree()?;
        let tree = repo.find_tree(tree_id)?;
        let parent = repo.head().ok().and_then(|head| head.peel_to_commit().ok());
        if parent
            .as_ref()
            .is_none_or(|commit| commit.tree_id() != tree_id)
        {
            let config = repo.config()?;
            let name = config
                .get_string("user.name")
                .unwrap_or_else(|_| "ScriptManager".into());
            let email = config
                .get_string("user.email")
                .unwrap_or_else(|_| "tool@local".into());
            let signature = Signature::now(&name, &email)?;
            let parents: Vec<&git2::Commit<'_>> = parent.iter().collect();
            repo.commit(
                Some(&format!("refs/heads/{branch}")),
                &signature,
                &signature,
                commit_msg,
                &tree,
                &parents,
            )?;
        }
        let mut remote = repo.find_remote("origin")?;
        let mut callbacks = self.callbacks();
        // 服务端可在传输完成后拒绝单个引用，需显式检查回调状态。
        callbacks.push_update_reference(|reference, status| {
            if let Some(reason) = status {
                return Err(git2::Error::from_str(&format!(
                    "push rejected for {reference}: {reason}"
                )));
            }
            Ok(())
        });
        let mut options = PushOptions::new();
        options.remote_callbacks(callbacks);
        let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
        remote
            .push(&[&refspec], Some(&mut options))
            .context("cannot push origin")?;
        Ok(())
    }

    fn set_identity(&self, repo_dir: &Path, name: &str, email: &str) -> Result<()> {
        let mut local = Repository::open(repo_dir)?
            .config()?
            .open_level(git2::ConfigLevel::Local)?;
        local.set_str("user.name", name)?;
        local.set_str("user.email", email)?;
        Ok(())
    }

    fn set_origin(&self, repo_dir: &Path, url: &str) -> Result<()> {
        let repo = Repository::open(repo_dir)?;
        if repo.find_remote("origin").is_ok() {
            repo.remote_set_url("origin", url)?;
        } else {
            repo.remote("origin", url)?;
        }
        Ok(())
    }

    fn current_branch(&self, repo_dir: &Path) -> Result<String> {
        let repo = Repository::open(repo_dir)?;
        let head = repo.find_reference("HEAD")?;
        let target = head.symbolic_target().context("detached HEAD")?;
        Ok(target
            .strip_prefix("refs/heads/")
            .context("HEAD is not a local branch")?
            .to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clone_commit_push_local_bare() -> Result<()> {
        let root = std::env::temp_dir().join(format!(
            "zfr-git-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir_all(&root)?;
        let result = (|| -> Result<()> {
            let remote = root.join("remote.git");
            Repository::init_bare(&remote)?;
            let local = root.join("local");
            let backend = EmbeddedGit::new(AuthConfig::default());
            backend.clone_repo(
                remote.to_str().context("non-UTF-8 test path")?,
                &local,
                None,
            )?;
            std::fs::write(local.join("hello.sh"), "echo hello\n")?;
            let branch = backend.current_branch(&local)?;
            backend.add_commit_push(&local, &[Path::new("hello.sh")], "Add script", &branch)?;
            let bare = Repository::open_bare(&remote)?;
            assert!(bare.find_reference(&format!("refs/heads/{branch}")).is_ok());
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(root);
        result
    }
}
