use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use toml::{Table, Value};

use crate::vcs::gitw::AuthConfig;

pub struct Config {
    pub root: PathBuf,
}

#[derive(Default)]
pub struct WorkspaceSettings {
    pub repo: Option<String>,
    pub email: Option<String>,
    pub auth: AuthConfig,
}

impl Config {
    pub fn root_path() -> Result<PathBuf, String> {
        let home = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .ok_or("cannot find the home directory")?;
        Ok(PathBuf::from(home).join(".zfr"))
    }

    pub fn ensure() -> Result<Self, String> {
        let root = Self::root_path()?;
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

    pub fn workspace_settings(&self) -> Result<WorkspaceSettings, String> {
        let table = self.read_table()?;
        let Some(workspace) = table.get("workspace") else {
            return Ok(WorkspaceSettings::default());
        };
        let workspace = workspace
            .as_table()
            .ok_or("[workspace] must be a TOML table")?;
        let field = |key| {
            workspace
                .get(key)
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .map(str::to_owned)
        };
        Ok(WorkspaceSettings {
            repo: field("repo"),
            email: field("email"),
            auth: AuthConfig {
                username: field("username"),
                token: field("token"),
                ssh_key_path: field("ssh_key_path").map(PathBuf::from),
                ..Default::default()
            },
        })
    }

    pub fn external_repositories(&self) -> Result<Vec<String>, String> {
        let table = self.read_table()?;
        let entries = table
            .get("externals")
            .or_else(|| table.get("workspace")?.get("externals"));
        let Some(entries) = entries else {
            return Ok(Vec::new());
        };
        let mut repos = Vec::new();
        for entry in entries.as_array().ok_or("externals must be an array")? {
            let repo = entry
                .as_str()
                .or_else(|| entry.get("repo")?.as_str())
                .filter(|repo| !repo.trim().is_empty())
                .ok_or("each external tool needs a repository URL")?;
            if !repos.iter().any(|existing| existing == repo) {
                repos.push(repo.to_owned());
            }
        }
        Ok(repos)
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

    pub fn save_workspace(
        &self,
        repo: &str,
        email: Option<&str>,
        auth: &AuthConfig,
    ) -> Result<(), String> {
        let mut table = self.read_table()?;
        let workspace = table
            .entry("workspace".to_owned())
            .or_insert_with(|| Value::Table(Table::new()))
            .as_table_mut()
            .ok_or("[workspace] must be a TOML table")?;
        workspace.insert("repo".to_owned(), Value::String(repo.to_owned()));
        if let Some(email) = email {
            workspace.insert("email".to_owned(), Value::String(email.to_owned()));
        }
        let ssh_key_path = auth
            .ssh_key_path
            .as_ref()
            .map(|path| path.to_str().ok_or("SSH key path is not valid UTF-8"))
            .transpose()?;
        for (key, value) in [
            ("username", auth.username.as_deref()),
            ("token", auth.token.as_deref()),
            ("ssh_key_path", ssh_key_path),
        ] {
            if let Some(value) = value {
                workspace.insert(key.to_owned(), Value::String(value.to_owned()));
            } else {
                workspace.remove(key);
            }
        }
        self.write_table(&table)
    }

    pub fn save_email(&self, email: &str) -> Result<(), String> {
        let mut table = self.read_table()?;
        let workspace = table
            .entry("workspace".to_owned())
            .or_insert_with(|| Value::Table(Table::new()))
            .as_table_mut()
            .ok_or("[workspace] must be a TOML table")?;
        workspace.insert("email".to_owned(), Value::String(email.to_owned()));
        self.write_table(&table)
    }

    fn write_table(&self, table: &Table) -> Result<(), String> {
        let text =
            toml::to_string_pretty(&table).map_err(|e| format!("cannot encode config: {e}"))?;
        let mut stage = tempfile::NamedTempFile::new_in(&self.root)
            .map_err(|e| format!("cannot stage config: {e}"))?;
        {
            #[cfg(windows)]
            protect_windows_config(stage.path())?;
            stage
                .write_all(text.as_bytes())
                .map_err(|e| format!("cannot write config: {e}"))?;
            stage
                .as_file()
                .sync_all()
                .map_err(|e| format!("cannot sync config: {e}"))?;
        }
        stage
            .persist(self.root.join("config.toml"))
            .map_err(|error| format!("cannot install config: {error}"))?;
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

#[cfg(windows)]
fn protect_windows_config(path: &std::path::Path) -> Result<(), String> {
    let script = r#"
$ErrorActionPreference = 'Stop'
$path = $env:ZFR_STAGED_CONFIG_PATH
$user = [System.Security.Principal.WindowsIdentity]::GetCurrent().User
$acl = Get-Acl -LiteralPath $path
$acl.SetAccessRuleProtection($true, $false)
foreach ($rule in $acl.Access) { $acl.RemoveAccessRuleSpecific($rule) }
$acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($user, 'FullControl', 'Allow'))
Set-Acl -LiteralPath $path -AclObject $acl
"#;
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("ZFR_STAGED_CONFIG_PATH", path)
        .output()
        .map_err(|error| format!("cannot protect config: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cannot protect config: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}
