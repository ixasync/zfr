use std::fmt;
use std::fs::{self, File};
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::platform::platform_runtime;
use crate::ai::store::{file_digest, model_dir};
use anyhow::{Context, Result, bail, ensure};
use tempfile::NamedTempFile;

const REVISION: &str = "75c43b069aac4d136ba6bc1122f995fedcfd2781";
const TOKENIZER_SHA: &str = "48cea5d44424912a6fd1ea647bf4fe50b55ab8b1e5879c3275f80e339e8fae26";
const WEIGHTS_SHA: &str = "15b717c382bcb518ba457b93ea6850ede7f4f1cd8937454aa06972366cd19bcc";

#[derive(Debug)]
pub(crate) struct Offline(String);

impl fmt::Display for Offline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for Offline {}

pub(super) fn acquire(ai: &Path) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let _lock = asset_lock(ai)?;
    let tokenizer = tokenizer_file(ai)?;
    let weights = model_file(ai, "onnx/model_quantized.onnx", WEIGHTS_SHA)?;
    Ok((tokenizer, weights, runtime(ai)?))
}

fn asset_lock(ai: &Path) -> Result<File> {
    fs::create_dir_all(ai)?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(ai.join("assets.lock"))?;
    lock.lock()?;
    Ok(lock)
}

pub(super) fn tokenizer_file(ai: &Path) -> Result<PathBuf> {
    model_file(ai, "tokenizer.json", TOKENIZER_SHA)
}

fn model_file(ai: &Path, remote: &str, digest: &str) -> Result<PathBuf> {
    let dir = model_dir(ai);
    fs::create_dir_all(&dir)?;
    let name = remote.rsplit('/').next().unwrap();
    let dest = dir.join(name);
    if verified(&dest, digest)? {
        return Ok(dest);
    }
    let mut failures = Vec::new();
    let mut offline = true;
    for host in ["https://huggingface.co", "https://hf-mirror.com"] {
        let url = format!("{host}/Xenova/bge-small-zh-v1.5/resolve/{REVISION}/{remote}");
        match download(&dir, &url, digest, name) {
            Ok(file) => {
                file.persist(&dest)?;
                return Ok(dest);
            }
            Err(e) => {
                offline &= e.is::<Offline>();
                eprintln!("{host}: {e:#}");
                failures.push(format!("{host}: {e:#}"));
            }
        }
    }
    let message = failures.join("; ");
    if offline {
        return Err(Offline(message).into());
    }
    bail!("{message}");
}

fn verified(path: &Path, expected: &str) -> Result<bool> {
    Ok(path.try_exists()? && file_digest(path)? == expected)
}

fn download(dir: &Path, url: &str, digest: &str, label: &str) -> Result<NamedTempFile> {
    let stage = NamedTempFile::new_in(dir)?;
    eprintln!("Downloading {label} ...");
    let progress = if io::stderr().is_terminal() {
        "--progress-bar"
    } else {
        "--silent"
    };
    let status = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" })
        .args([
            "--disable",
            "--fail",
            "--location",
            "--show-error",
            progress,
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "8",
            "--max-time",
            "240",
            "--output",
        ])
        .arg(stage.path())
        .arg(url)
        .status()
        .context("cannot start curl")?;
    if matches!(status.code(), Some(5 | 6 | 7 | 28 | 52 | 55 | 56)) {
        return Err(Offline(format!("network unavailable for {label} ({status})")).into());
    }
    ensure!(status.success(), "download of {label} failed ({status})");
    ensure!(
        verified(stage.path(), digest)?,
        "SHA256 mismatch for {label}"
    );
    stage.as_file().sync_all()?;
    eprintln!(
        "Verified {label} ({} bytes).",
        stage.as_file().metadata()?.len()
    );
    Ok(stage)
}

fn runtime(ai: &Path) -> Result<PathBuf> {
    let spec = platform_runtime()?;
    let dir = ai.join("runtime");
    fs::create_dir_all(&dir)?;
    let name = spec.member.rsplit('/').next().unwrap();
    let dest = dir.join(name);
    if !verified(&dest, spec.library_sha)? {
        let archive = download(&dir, spec.url, spec.archive_sha, "ONNX Runtime")?;
        let mut zip = zip::ZipArchive::new(archive.reopen()?)?;
        let mut lib = zip.by_name(spec.member)?;
        let mut stage = NamedTempFile::new_in(&dir)?;
        io::copy(&mut lib, &mut stage)?;
        ensure!(
            verified(stage.path(), spec.library_sha)?,
            "extracted ONNX Runtime SHA256 mismatch"
        );
        stage.as_file().sync_all()?;
        stage.persist(&dest)?;
    }
    Ok(dest)
}
