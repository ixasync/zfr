use std::{
    fs::{self, File},
    io::{self, Cursor},
    path::{Path, PathBuf},
};

use super::{
    download::{self, Progress, verified},
    platform::{Manifest, ModelFile, Runtime},
};
use crate::ai::store::model_dir;
use anyhow::{Context, Result, ensure};
use tempfile::NamedTempFile;

pub(super) enum ModelSource {
    Memory(&'static [u8]),
    File(PathBuf),
}

pub(super) struct Assets {
    pub tokenizer: ModelSource,
    pub weights: ModelSource,
    pub library: PathBuf,
}

#[cfg(feature = "bundled-ai")]
const EMBEDDED: [Option<&[u8]>; 3] = [
    Some(include_bytes!(env!("ZFR_AI_TOKENIZER"))),
    Some(include_bytes!(env!("ZFR_AI_WEIGHTS"))),
    Some(include_bytes!(env!("ZFR_AI_LIBRARY"))),
];
#[cfg(not(feature = "bundled-ai"))]
const EMBEDDED: [Option<&[u8]>; 3] = [None; 3];

struct Resolver<'a> {
    ai: &'a Path,
    adjacent: PathBuf,
    manifest: Manifest,
    progress: Progress,
    _lock: File,
}

impl<'a> Resolver<'a> {
    fn new(ai: &'a Path) -> Result<Self> {
        let exe = std::env::current_exe()?;
        let adjacent = exe
            .parent()
            .context("executable has no parent")?
            .join("assets");
        fs::create_dir_all(ai)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(ai.join("assets.lock"))?;
        lock.lock()?;
        Ok(Self {
            ai,
            adjacent,
            manifest: Manifest::read()?,
            progress: Progress::default(),
            _lock: lock,
        })
    }

    fn model(&mut self, tokenizer: bool) -> Result<ModelSource> {
        let (file, bytes) = if tokenizer {
            (&self.manifest.tokenizer, EMBEDDED[0])
        } else {
            (&self.manifest.weights, EMBEDDED[1])
        };
        if let Some(bytes) = bytes {
            return Ok(ModelSource::Memory(bytes));
        }
        let ModelFile { path, sha256, size } = file;
        let name = path.rsplit('/').next().unwrap();
        let dest = model_dir(self.ai).join(name);
        for candidate in [self.adjacent.join(name), dest.clone()] {
            if verified(&candidate, sha256)? {
                return Ok(ModelSource::File(candidate));
            }
        }
        let root = &self.manifest.model_root;
        let urls = download::sources(
            name,
            [
                format!("https://hf-mirror.com/{root}/{path}"),
                format!("https://huggingface.co/{root}/{path}"),
            ],
        )?;
        download::fetch(&dest, &urls, sha256, *size, name, &mut self.progress)?;
        Ok(ModelSource::File(dest))
    }

    fn library(&mut self) -> Result<PathBuf> {
        let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        let spec = self.manifest.runtime(&platform)?;
        let name = spec.member.rsplit('/').next().unwrap();
        let runtime = self.ai.join("runtime");
        let dir = runtime.join(&spec.library_sha256);
        let dest = dir.join(name);
        for path in [self.adjacent.join(name), dest.clone(), runtime.join(name)] {
            if verified(&path, &spec.library_sha256)? {
                return Ok(path);
            }
        }
        // A digest-specific filename also lets a running Windows process keep the old DLL open.
        fs::create_dir_all(&dir)?;
        let mut stage = NamedTempFile::new_in(&dir)?;
        if let Some(bytes) = EMBEDDED[2] {
            let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
            io::copy(&mut zip.by_name("runtime.bin")?, &mut stage)?;
        } else {
            extract_wheel(spec, &dir, stage.as_file_mut(), &mut self.progress)?;
        }
        ensure!(
            verified(stage.path(), &spec.library_sha256)?,
            "SHA-256 checksum mismatch for the ONNX Runtime library"
        );
        stage.as_file().sync_all()?;
        stage.persist(&dest)?;
        Ok(dest)
    }
}

fn extract_wheel(
    spec: &Runtime,
    dir: &Path,
    stage: &mut File,
    progress: &mut Progress,
) -> Result<()> {
    let filename = spec.url.rsplit('/').next().unwrap();
    let path = dir.join(filename);
    if !verified(&path, &spec.sha256)? {
        let mirror = spec.url.replacen(
            "https://files.pythonhosted.org/",
            "https://mirrors.tuna.tsinghua.edu.cn/pypi/web/",
            1,
        );
        let urls = download::sources(filename, [mirror, spec.url.clone()])?;
        download::fetch(
            &path,
            &urls,
            &spec.sha256,
            spec.size,
            "ONNX Runtime",
            progress,
        )?;
    }
    {
        let mut zip = zip::ZipArchive::new(File::open(&path)?)?;
        io::copy(&mut zip.by_name(&spec.member)?, stage)?;
    }
    fs::remove_file(path)?;
    Ok(())
}

pub(super) fn acquire(ai: &Path) -> Result<Assets> {
    let mut resolver = Resolver::new(ai)?;
    Ok(Assets {
        tokenizer: resolver.model(true)?,
        weights: resolver.model(false)?,
        library: resolver.library()?,
    })
}

#[cfg(test)]
pub(super) fn tokenizer(ai: &Path) -> Result<ModelSource> {
    Resolver::new(ai)?.model(true)
}
