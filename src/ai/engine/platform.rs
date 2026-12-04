use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use super::download::{self, Progress};

#[derive(Deserialize)]
pub(super) struct Manifest {
    pub tokenizer: ModelFile,
    pub weights: ModelFile,
}

#[derive(Deserialize)]
pub(super) struct ModelFile {
    source: String,
    sha256: String,
    size: u64,
}

impl Manifest {
    pub(super) fn read() -> Result<Self> {
        serde_json::from_str(include_str!("../../../resources/ai-manifest.json"))
            .context("invalid AI assets manifest")
    }
}

impl ModelFile {
    pub(super) fn acquire(
        &self,
        dir: &Path,
        adjacent: Option<&Path>,
        progress: &mut Progress,
    ) -> Result<PathBuf> {
        let name = self
            .source
            .rsplit('/')
            .next()
            .context("missing asset name")?;
        // The downloader verifies the digest before publishing into this digest-specific directory.
        let dest = dir.join(&self.sha256).join(name);
        if dest
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() == self.size)
        {
            return Ok(dest);
        }
        if let Some(dir) = adjacent {
            let path = dir.join(name);
            if download::verified(&path, &self.sha256)? {
                return Ok(path);
            }
        }
        let urls = download::sources(
            name,
            [
                format!("https://hf-mirror.com/{}", self.source),
                format!("https://huggingface.co/{}", self.source),
            ],
        )?;
        download::fetch(&dest, &urls, &self.sha256, self.size, name, progress)?;
        Ok(dest)
    }
}
