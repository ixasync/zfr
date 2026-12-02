use std::env;
use std::fs;
use std::path::PathBuf;

use crate::download;

pub struct Config {
    pub root: PathBuf,
}

impl Config {
    pub fn root() -> Result<PathBuf, String> {
        let home = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .ok_or("cannot find the home directory")?;
        Ok(PathBuf::from(home).join(".zfr"))
    }

    pub fn load() -> Result<Option<Self>, String> {
        let root = Self::root()?;
        let path = root.join("config.toml");
        if !path.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if !text.lines().any(|line| line.trim() == "[workspace]")
            || !text
                .lines()
                .any(|line| line.trim_start().starts_with("repo = \""))
        {
            return Err(format!("invalid workspace config: {}", path.display()));
        }
        Ok(Some(Self { root }))
    }

    pub fn workspace(&self) -> PathBuf {
        self.root.join("workspace")
    }

    pub fn init(repo: &str) -> Result<Self, String> {
        let repo = repo.trim();
        if repo.is_empty() || repo.contains('\n') || repo.contains('\r') {
            return Err("enter a valid Git repository URL".into());
        }
        if Self::load()?.is_some() {
            return Err("already initialized".into());
        }
        let root = Self::root()?;
        let workspace = root.join("workspace");
        let temporary = root.join("workspace.tmp");
        fs::create_dir_all(&root).map_err(|e| format!("cannot create {}: {e}", root.display()))?;
        if workspace.exists() || temporary.exists() {
            return Err(
                "workspace or workspace.tmp already exists; resolve it before initializing".into(),
            );
        }
        download::clone_workspace(repo, &temporary)?;
        fs::rename(&temporary, &workspace).map_err(|e| format!("cannot install workspace: {e}"))?;
        let escaped = repo.replace('\\', "\\\\").replace('"', "\\\"");
        let config = format!("[workspace]\nrepo = \"{escaped}\"\n");
        let path = root.join("config.toml");
        let temporary_config = root.join("config.toml.tmp");
        fs::write(&temporary_config, config).map_err(|e| format!("cannot write config: {e}"))?;
        fs::rename(&temporary_config, &path).map_err(|e| format!("cannot install config: {e}"))?;
        Ok(Self { root })
    }
}
