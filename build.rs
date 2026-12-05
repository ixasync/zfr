//! Prepare search resources only for builds that request the bundled model.
#[path = "src/ai/engine/download.rs"]
mod download;
#[path = "src/ai/engine/platform.rs"]
mod platform;

use std::{
    env,
    fs::{self, File},
    io::Write,
    path::PathBuf,
};

use anyhow::{Context, Result};
use platform::Manifest;
use tempfile::NamedTempFile;

fn main() -> Result<()> {
    link_mkl()?;
    for path in [
        "resources/ai-manifest.json",
        "resources/QWEN-LICENSE",
        "src/ai/engine/download.rs",
        "src/ai/engine/platform.rs",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    if env::var_os("CARGO_FEATURE_BUNDLED_AI").is_none() {
        return Ok(());
    }
    eprintln!("Preparing bundled AI resources (model weights: 1.12 GB)...");
    println!("cargo:rerun-if-env-changed=HF_ENDPOINT");
    let platform = format!(
        "{}-{}",
        env::var("CARGO_CFG_TARGET_OS")?,
        env::var("CARGO_CFG_TARGET_ARCH")?
    );
    let dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").context("missing source directory")?)
        .join("release-assets")
        .join(platform);
    fs::create_dir_all(&dir)?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("assets.lock"))?;
    eprintln!("Waiting for AI asset cache lock...");
    lock.lock()?;
    eprintln!("Checking AI assets in {}", dir.display());

    let manifest = Manifest::read()?;
    let mut progress = download::Progress::default();
    for (variable, model) in [
        ("ZFR_AI_TOKENIZER", manifest.tokenizer),
        ("ZFR_AI_WEIGHTS", manifest.weights),
    ] {
        let path = model.acquire(&dir, None, &mut progress)?;
        println!("cargo:rerun-if-changed={}", path.display());
        println!("cargo:rustc-env={variable}={}", path.display());
    }
    let notice = concat!(
        "Qwen/Qwen2.5-Coder-1.5B-Instruct and its official Q4_K_M GGUF distribution\n",
        "https://huggingface.co/Qwen/Qwen2.5-Coder-1.5B-Instruct-GGUF\n\n",
        include_str!("resources/QWEN-LICENSE")
    );
    let notice_path = dir.join("AI-NOTICES.txt");
    if fs::read(&notice_path).ok().as_deref() != Some(notice.as_bytes()) {
        let mut staged = NamedTempFile::new_in(&dir)?;
        staged.write_all(notice.as_bytes())?;
        staged.persist(notice_path)?;
    }
    Ok(())
}

fn link_mkl() -> Result<()> {
    let target_os = env::var("CARGO_CFG_TARGET_OS")?;
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH")?;
    if target_arch != "x86_64" || !matches!(target_os.as_str(), "windows" | "linux") {
        return Ok(());
    }

    eprintln!("Locating static MKL libraries for {target_os}-x86_64...");
    println!("cargo:rerun-if-env-changed=MKLROOT");
    let config = "mkl-static-lp64-iomp".parse()?;
    if let Ok(library) = intel_mkl_tool::Library::new(config) {
        return library
            .print_cargo_metadata()
            .context("cannot link the installed MKL libraries");
    }

    let image = format!(
        "ghcr.io/rust-math/rust-mkl/{target_os}/mkl-static-lp64-iomp:{}",
        if target_os == "windows" {
            "2022.0-3038006115"
        } else {
            "2020.1-3038006115"
        }
    );
    eprintln!("Fetching static MKL libraries if needed...");
    ocipkg::link_package(&image)
        .with_context(|| format!("cannot obtain and link MKL for {target_os}-x86_64"))
}
