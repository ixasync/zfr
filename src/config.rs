use std::env;
use std::fs::{self, OpenOptions};
use std::path::PathBuf;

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
        let path = root.join("config.toml");
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && path.is_file() => {}
            Err(error) => return Err(format!("cannot create {}: {error}", path.display())),
        }
        Ok(Self { root })
    }

    pub fn workspace(&self) -> PathBuf {
        self.root.join("workspace")
    }

    pub fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }
}
