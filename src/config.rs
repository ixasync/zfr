use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use toml::{Table, Value};

pub struct Config {
    pub root: PathBuf,
}

impl Config {
    pub fn ensure() -> Result<Self, String> {
        let home = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .ok_or("cannot find the home directory")?;
        let root = PathBuf::from(home).join(".zfr");
        for name in ["self", "workspace", "cache", "ai"] {
            let path = root.join(name);
            fs::create_dir_all(&path)
                .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
        }
        let config = Self { root };
        let _lock = config.lock()?;
        let path = config.root.join("config.toml");
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && path.is_file() => {}
            Err(error) => return Err(format!("cannot create {}: {error}", path.display())),
        }
        Ok(config)
    }

    pub fn workspace(&self) -> PathBuf {
        self.root.join("workspace")
    }

    pub fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }

    pub fn lock(&self) -> Result<File, String> {
        let path = self.root.join("config.lock");
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(&path)
            .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        file.lock()
            .map_err(|e| format!("cannot lock {}: {e}", path.display()))?;
        Ok(file)
    }

    pub fn workspace_settings(&self) -> Result<(Option<String>, Option<String>), String> {
        let table = self.read_table()?;
        let workspace = table.get("workspace").and_then(Value::as_table);
        let repo = workspace
            .and_then(|table| table.get("repo"))
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned);
        let token = workspace
            .and_then(|table| table.get("token"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        Ok((repo, token))
    }

    pub fn force_embedded_git(&self) -> Result<bool, String> {
        if std::env::var("ZFR_GIT_BACKEND").is_ok_and(|value| value == "embedded") {
            return Ok(true);
        }
        let table = self.read_table()?;
        Ok(table
            .get("workspace")
            .and_then(Value::as_table)
            .and_then(|workspace| workspace.get("git_backend"))
            .and_then(Value::as_str)
            == Some("embedded"))
    }

    pub fn save_workspace(&self, repo: &str, token: Option<&str>) -> Result<(), String> {
        let mut table = self.read_table()?;
        let workspace = table
            .entry("workspace".to_owned())
            .or_insert_with(|| Value::Table(Table::new()))
            .as_table_mut()
            .ok_or("[workspace] must be a TOML table")?;
        workspace.insert("repo".to_owned(), Value::String(repo.to_owned()));
        match token {
            Some(token) if !token.is_empty() => {
                workspace.insert("token".to_owned(), Value::String(token.to_owned()));
            }
            _ => {
                workspace.remove("token");
            }
        }
        let text =
            toml::to_string_pretty(&table).map_err(|e| format!("cannot encode config: {e}"))?;
        let temporary = self
            .root
            .join(format!("config.toml.{}.tmp", std::process::id()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|e| format!("cannot stage config: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|e| format!("cannot protect config: {e}"))?;
        }
        file.write_all(text.as_bytes())
            .map_err(|e| format!("cannot write config: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("cannot sync config: {e}"))?;
        drop(file);
        let path = self.root.join("config.toml");
        let backup = self
            .root
            .join(format!("config.toml.{}.bak", std::process::id()));
        fs::rename(&path, &backup).map_err(|e| format!("cannot back up config: {e}"))?;
        if let Err(error) = fs::rename(&temporary, &path) {
            let _ = fs::rename(&backup, &path);
            return Err(format!("cannot install config: {error}"));
        }
        let _ = fs::remove_file(backup);
        Ok(())
    }

    fn read_table(&self) -> Result<Table, String> {
        let path = self.root.join("config.toml");
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if text.trim().is_empty() {
            return Ok(Table::new());
        }
        toml::from_str(&text).map_err(|e| format!("invalid {}: {e}", path.display()))
    }
}
