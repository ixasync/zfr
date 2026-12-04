use std::{env, fs, path::Path, process::Command};

use anyhow::{Context, Result, bail, ensure};

use crate::config::Config;

pub fn update(config: &Config) -> Result<(), String> {
    let _lock = config.lock()?;
    crate::progress::report("Updating zfr", crate::progress::Activity::Running, || {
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
    let variant = binary_variant();
    let stage = tempfile::tempdir_in(directory)?;
    let binary = stage.path().join("zfr.tmp");
    let download = |variant| -> Result<_> {
        let url = format!(
            "https://github.com/ixasync/zfr/releases/latest/download/zfr-{platform}-{arch}{variant}{suffix}"
        );
        Command::new(if cfg!(windows) { "curl.exe" } else { "curl" })
            .args([
                "--fail",
                "--location",
                "--silent",
                "--show-error",
                "--retry",
                "3",
                "--proto",
                "=https",
                "--output",
            ])
            .arg(&binary)
            .arg(url)
            .status()
            .context("cannot start curl")
    };
    let mut status = download(variant)?;
    if !status.success() && !variant.is_empty() {
        status = download("")?;
    }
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

#[cfg(target_arch = "x86_64")]
fn binary_variant() -> &'static str {
    if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
        "-avx2"
    } else {
        ""
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn binary_variant() -> &'static str {
    ""
}
