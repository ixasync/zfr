use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use anyhow::{Context, Result, bail};

use super::{AuthConfig, GitWrap};

pub(super) struct SystemGit {
    git_bin: PathBuf,
    auth: AuthConfig,
}

impl SystemGit {
    pub(super) fn new(git_bin: PathBuf, auth: AuthConfig) -> Self {
        Self { git_bin, auth }
    }

    fn command(&self, cwd: &Path, url: Option<&str>) -> Result<Command> {
        let mut command = Command::new(&self.git_bin);
        command.current_dir(cwd);
        command
            .env("LANG", "C.UTF-8")
            .env("LC_ALL", "C.UTF-8")
            .args([
                "-c",
                "core.quotepath=false",
                "-c",
                "i18n.commitEncoding=utf-8",
            ]);
        if let Some(token) =
            self.auth.token.as_deref().filter(|token| {
                !token.is_empty() && url.is_some_and(|url| url.starts_with("https://"))
            })
        {
            let helper_dir = dirs::home_dir()
                .context("cannot find home directory for Git credentials")?
                .join(".zfr/self");
            fs::create_dir_all(&helper_dir)?;
            let helper = helper_dir.join(if cfg!(windows) {
                "git-askpass.cmd"
            } else {
                "git-askpass.sh"
            });
            let username = self.auth.username.as_deref().unwrap_or("x-access-token");
            if cfg!(windows) {
                fs::write(
                    &helper,
                    "@echo off\r\nset \"ZFR_GIT_PROMPT=%~1\"\r\npowershell.exe -NoProfile -Command \"if ($env:ZFR_GIT_PROMPT -match 'Username') { [Console]::Out.Write($env:ZFR_GIT_USERNAME) } else { [Console]::Out.Write($env:ZFR_GIT_TOKEN) }\"\r\n",
                )?;
            } else {
                fs::write(
                    &helper,
                    "#!/bin/sh\ncase \"$1\" in\n  *Username*|*username*) printf '%s\\n' \"$ZFR_GIT_USERNAME\" ;;\n  *) printf '%s\\n' \"$ZFR_GIT_TOKEN\" ;;\nesac\n",
                )?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700))?;
                }
            }
            command
                .arg("-c")
                .arg("credential.helper=")
                .env("GIT_ASKPASS", helper)
                .env("GIT_TERMINAL_PROMPT", "0")
                .env("ZFR_GIT_USERNAME", username)
                .env("ZFR_GIT_TOKEN", token);
        }
        Ok(command)
    }

    fn run(&self, cwd: &Path, args: &[&str]) -> Result<Output> {
        self.run_with_remote(cwd, args, None)
    }

    fn run_with_remote(&self, cwd: &Path, args: &[&str], url: Option<&str>) -> Result<Output> {
        let output = self
            .command(cwd, url)?
            .args(args)
            .output()
            .with_context(|| format!("cannot start Git in {}", cwd.display()))?;
        if !output.status.success() {
            bail!(
                "git {} failed ({}): {}",
                args.first().copied().unwrap_or(""),
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Ok(output)
    }

    fn run_visible(command: &mut Command, operation: &str) -> Result<Output> {
        eprintln!("Running git {operation}...");
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut stream = child.stderr.take().context("cannot read Git stderr")?;
        let (output, diagnostics) = std::thread::scope(|scope| -> Result<_> {
            let reader = scope.spawn(move || -> io::Result<Vec<u8>> {
                let mut diagnostics = Vec::new();
                let mut buffer = [0; 8192];
                loop {
                    let count = stream.read(&mut buffer)?;
                    if count == 0 {
                        break;
                    }
                    let chunk = &buffer[..count];
                    let _ = io::stderr().write_all(chunk);
                    diagnostics.extend_from_slice(chunk);
                }
                Ok(diagnostics)
            });
            let output = child.wait_with_output()?;
            let diagnostics = reader
                .join()
                .map_err(|_| anyhow::anyhow!("Git output reader stopped"))??;
            Ok((output, diagnostics))
        })?;
        if !output.status.success() {
            bail!(
                "git {operation} failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&diagnostics)
            );
        }
        Ok(output)
    }

    fn origin_url(&self, cwd: &Path, push: bool) -> Result<String> {
        let mut args = vec!["remote", "get-url"];
        if push {
            args.push("--push");
        }
        args.push("origin");
        Ok(String::from_utf8(self.run(cwd, &args)?.stdout)?
            .trim()
            .to_owned())
    }
}

impl GitWrap for SystemGit {
    fn name(&self) -> &'static str {
        "cli"
    }

    fn check_remote(&self, cwd: &Path, url: &str) -> Result<()> {
        let args = ["ls-remote", "--", url];
        let mut command = self.command(cwd, Some(url))?;
        let result = Self::run_visible(command.args(args), "ls-remote")?;
        let refs = result.stdout.iter().filter(|&&byte| byte == b'\n').count();
        eprintln!("Remote advertised {refs} references.");
        Ok(())
    }

    fn clone_repo(&self, url: &str, dest: &Path, branch: Option<&str>) -> Result<()> {
        let parent = dest.parent().context("clone destination has no parent")?;
        let mut command = self.command(parent, Some(url))?;
        command.args(["clone", "--progress"]);
        for &(key, value) in super::sanitize::CONFIG {
            command.arg("--config").arg(format!("{key}={value}"));
        }
        if let Some(branch) = branch {
            command.args(["--branch", branch]);
        }
        Self::run_visible(command.arg("--").arg(url).arg(dest), "clone")?;
        self.ensure_repo_config(dest)
    }

    fn fetch_workspace(&self, repo_dir: &Path) -> Result<()> {
        let url = self.origin_url(repo_dir, false)?;
        self.run_with_remote(
            repo_dir,
            &[
                "fetch",
                "--prune",
                "origin",
                "+refs/heads/*:refs/remotes/origin/*",
            ],
            Some(&url),
        )?;
        Ok(())
    }

    fn has_changes(&self, repo_dir: &Path, rel_path: Option<&Path>) -> Result<bool> {
        let mut command = self.command(repo_dir, None)?;
        command.args(["status", "--porcelain", "--untracked-files=all"]);
        if let Some(path) = rel_path {
            command.arg("--").arg(path);
        }
        let output = command.output()?;
        if !output.status.success() {
            bail!(
                "git status failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Ok(!output.stdout.is_empty())
    }

    fn add_commit_push(
        &self,
        repo_dir: &Path,
        rel_paths: &[&Path],
        commit_msg: &str,
        branch: &str,
        mark_executable: bool,
    ) -> Result<()> {
        self.ensure_repo_config(repo_dir)?;
        let repo = git2::Repository::open(repo_dir)?;
        super::sanitize::validate_selection(&repo.index()?, rel_paths)?;
        let mut add = self.command(repo_dir, None)?;
        add.args(["--literal-pathspecs", "add", "--all", "--"]);
        if rel_paths.is_empty() {
            add.arg(".");
        } else {
            add.args(rel_paths);
        }
        let output = add.output()?;
        if !output.status.success() {
            bail!(
                "git add failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
        }
        if mark_executable {
            let mut index = repo.index()?;
            index.read(true)?;
            for script in super::sanitize::executable_paths(&index, rel_paths)? {
                let output = self
                    .command(repo_dir, None)?
                    .args(["update-index", "--chmod=+x", "--"])
                    .arg(script)
                    .output()?;
                if !output.status.success() {
                    bail!(
                        "git update-index failed ({}): {}",
                        output.status,
                        String::from_utf8_lossy(&output.stderr)
                    );
                }
            }
        }
        let staged = self.run(repo_dir, &["diff", "--cached", "--name-only"])?;
        if !staged.stdout.is_empty() {
            // 通过标准输入发送 UTF-8 字节，避免 Windows 命令行编码影响提交说明。
            let mut child = self
                .command(repo_dir, None)?
                .args(["commit", "-F", "-"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            let written = child
                .stdin
                .take()
                .context("missing Git commit stdin")?
                .write_all(commit_msg.as_bytes());
            let output = child.wait_with_output()?;
            if !output.status.success() {
                bail!(
                    "git commit failed ({}): {}",
                    output.status,
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            written?;
        }
        self.push_branch(repo_dir, branch)
    }

    fn push_branch(&self, repo_dir: &Path, branch: &str) -> Result<()> {
        let url = self.origin_url(repo_dir, true)?;
        let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
        self.run_with_remote(repo_dir, &["push", "origin", &refspec], Some(&url))?;
        Ok(())
    }

    fn set_identity(&self, repo_dir: &Path, name: &str, email: &str) -> Result<()> {
        self.run(repo_dir, &["config", "--local", "user.name", name])?;
        self.run(repo_dir, &["config", "--local", "user.email", email])?;
        Ok(())
    }

    fn set_origin(&self, repo_dir: &Path, url: &str) -> Result<()> {
        let mut probe = self.command(repo_dir, None)?;
        let exists = probe
            .args(["remote", "get-url", "origin"])
            .output()?
            .status
            .success();
        if exists {
            self.run(repo_dir, &["remote", "set-url", "origin", url])?;
        } else {
            self.run(repo_dir, &["remote", "add", "origin", url])?;
        }
        Ok(())
    }

    fn current_branch(&self, repo_dir: &Path) -> Result<String> {
        let output = self.run(repo_dir, &["symbolic-ref", "--quiet", "--short", "HEAD"])?;
        Ok(String::from_utf8(output.stdout)?.trim().to_owned())
    }
}
