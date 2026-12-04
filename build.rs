//! Prepare search resources only for builds that request the bundled model.
#[path = "src/ai/engine/download.rs"]
mod download;
#[path = "src/ai/engine/platform.rs"]
mod platform;

use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use platform::{Manifest, Runtime};
use tempfile::NamedTempFile;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const NOTICES: &str = "AI-NOTICES.txt";

fn main() -> Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/ai-manifest.json");
    println!("cargo:rerun-if-changed=resources/BGE-LICENSE");
    if env::var_os("CARGO_FEATURE_BUNDLED_AI").is_none() {
        return Ok(());
    }
    println!("cargo:rerun-if-env-changed=ZFR_MIRROR_URL");
    let platform = format!(
        "{}-{}",
        env::var("CARGO_CFG_TARGET_OS")?,
        env::var("CARGO_CFG_TARGET_ARCH")?
    );
    let dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").context("missing source directory")?)
        .join("release-assets")
        .join(&platform);
    prepare(&dir, &platform).with_context(|| format!("could not prepare bundled AI for {platform}"))
}

fn prepare(dir: &Path, platform: &str) -> Result<()> {
    let manifest = Manifest::read()?;
    let runtime = manifest.runtime(platform)?;
    fs::create_dir_all(dir)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("assets.lock"))?;
    lock.lock()?;

    let mut progress = download::Progress::default();
    for (variable, model) in [
        ("ZFR_AI_TOKENIZER", &manifest.tokenizer),
        ("ZFR_AI_WEIGHTS", &manifest.weights),
    ] {
        let name = file_name(&model.path)?;
        let path = dir.join(name);
        if !download::verified(&path, &model.sha256)? {
            let source = format!("{}/{}", manifest.model_root, model.path);
            let urls = download::sources(
                name,
                [
                    format!("https://hf-mirror.com/{source}"),
                    format!("https://huggingface.co/{source}"),
                ],
            )?;
            download::fetch(&path, &urls, &model.sha256, model.size, name, &mut progress)?;
        }
        embed(variable, &path);
    }
    let model_name = manifest
        .model_root
        .split('/')
        .nth(1)
        .context("missing model name")?;
    let notices_prefix = format!(
        "BAAI/{model_name} (Xenova quantized ONNX export)\n\n{}",
        include_str!("resources/BGE-LICENSE")
    );
    let bundle = dir.join("runtime.zip");
    let notices = match read_notices(&bundle, runtime, notices_prefix.as_bytes()) {
        Ok(notices) => notices,
        Err(_) => create_bundle(
            dir,
            &bundle,
            runtime,
            notices_prefix.into_bytes(),
            &mut progress,
        )?,
    };
    let notice_path = dir.join(NOTICES);
    if fs::read(&notice_path).ok().as_deref() != Some(notices.as_slice()) {
        let mut staged = NamedTempFile::new_in(dir)?;
        staged.write_all(&notices)?;
        staged.persist(&notice_path)?;
    }
    println!("cargo:rerun-if-changed={}", notice_path.display());
    embed("ZFR_AI_LIBRARY", &bundle);
    Ok(())
}

fn file_name(url_or_path: &str) -> Result<&str> {
    url_or_path
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .context("missing asset file name")
}

fn embed(variable: &str, path: &Path) {
    println!("cargo:rerun-if-changed={}", path.display());
    println!("cargo:rustc-env={variable}={}", path.display());
}

fn read_notices(bundle: &Path, runtime: &Runtime, prefix: &[u8]) -> Result<Vec<u8>> {
    let mut archive = ZipArchive::new(File::open(bundle)?)?;
    ensure!(
        download::sha256(archive.by_name("runtime.bin")?)? == runtime.library_sha256,
        "invalid cached ONNX Runtime library"
    );
    let mut notices = Vec::new();
    archive.by_name(NOTICES)?.read_to_end(&mut notices)?;
    ensure!(notices.starts_with(prefix), "outdated bundled AI notices");
    Ok(notices)
}

fn create_bundle(
    dir: &Path,
    bundle: &Path,
    runtime: &Runtime,
    mut notices: Vec<u8>,
    progress: &mut download::Progress,
) -> Result<Vec<u8>> {
    let name = file_name(&runtime.url)?;
    let wheel = dir.join(name);
    if !download::verified(&wheel, &runtime.sha256)? {
        let mirror = runtime.url.replacen(
            "https://files.pythonhosted.org/",
            "https://mirrors.tuna.tsinghua.edu.cn/pypi/web/",
            1,
        );
        let urls = download::sources(name, [mirror, runtime.url.clone()])?;
        download::fetch(
            &wheel,
            &urls,
            &runtime.sha256,
            runtime.size,
            "ONNX Runtime",
            progress,
        )?;
    }

    let mut source = ZipArchive::new(File::open(wheel)?)?;
    let mut library = Vec::new();
    source.by_name(&runtime.member)?.read_to_end(&mut library)?;
    ensure!(
        download::sha256(library.as_slice())? == runtime.library_sha256,
        "extracted ONNX Runtime has an unexpected SHA-256"
    );
    for license in ["onnxruntime/LICENSE", "onnxruntime/ThirdPartyNotices.txt"] {
        notices.extend_from_slice(b"\n\n");
        notices.extend_from_slice(license.as_bytes());
        notices.extend_from_slice(b"\n\n");
        source.by_name(license)?.read_to_end(&mut notices)?;
    }
    let mut staged = NamedTempFile::new_in(dir)?;
    let mut archive = ZipWriter::new(staged.as_file_mut());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    archive.start_file("runtime.bin", options)?;
    archive.write_all(&library)?;
    archive.start_file(NOTICES, options)?;
    archive.write_all(&notices)?;
    archive.finish()?;
    staged.persist(bundle)?;
    Ok(notices)
}
