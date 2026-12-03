use std::{env, fs, path::Path, process::Command};

use anyhow::{Context, Result, bail, ensure};

use crate::config::Config;

pub fn update(config: &Config) -> Result<(), String> {
    let _lock = config.lock()?;
    crate::progress::report("Updating zfr", "GitHub Releases", || {
        install(&config.root.join("self"))
    })
    .map_err(|e| format!("self-update failed: {e:#}"))
}

fn install(directory: &Path) -> Result<()> {
    let platform = match env::consts::OS {
        os @ ("windows" | "macos" | "linux") => os,
        os => bail!("unsupported operating system: {os}"),
    };
    let arch = match env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        arch => bail!("unsupported architecture: {arch}"),
    };
    let suffix = env::consts::EXE_SUFFIX;
    let url = format!(
        "https://github.com/ixasync/zfr/releases/latest/download/zfr-{platform}-{arch}{suffix}"
    );
    let stage = tempfile::tempdir_in(directory)?;
    let binary = stage.path().join("zfr.tmp");
    let status = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" })
        .args([
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--output",
        ])
        .arg(&binary)
        .arg(url)
        .status()
        .context("cannot start curl")?;
    ensure!(status.success(), "release download failed ({status})");
    ensure!(fs::metadata(&binary)?.len() > 0, "release binary is empty");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755))?;
    }
    let destination = directory.join(format!("zfr{suffix}"));
    #[cfg(windows)]
    {
        // Windows allows renaming a running executable but prevents overwriting it.
        let backup = directory.join("zfr.old.exe");
        if backup.exists() && destination.exists() {
            fs::remove_file(&backup).context("cannot remove previous zfr backup")?;
        }
        if destination.exists() {
            fs::rename(&destination, &backup)?;
        }
        if let Err(error) = fs::rename(&binary, &destination) {
            if backup.exists() {
                fs::rename(&backup, &destination).context("cannot restore zfr.old.exe")?;
            }
            return Err(error.into());
        }
    }
    #[cfg(not(windows))]
    fs::rename(binary, destination)?;
    Ok(())
}
