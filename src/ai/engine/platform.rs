use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize)]
pub(super) struct Manifest {
    pub model_root: String,
    pub tokenizer: ModelFile,
    pub weights: ModelFile,
    runtimes: HashMap<String, Runtime>,
}

#[derive(Deserialize)]
pub(super) struct ModelFile {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Deserialize)]
pub(super) struct Runtime {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub member: String,
    pub library_sha256: String,
}

impl Manifest {
    pub fn read() -> Result<Self> {
        Ok(serde_json::from_str(include_str!(
            "../../../resources/ai-manifest.json"
        ))?)
    }

    pub fn runtime(&self) -> Result<&Runtime> {
        let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        self.runtimes
            .get(&platform)
            .with_context(|| format!("unsupported ONNX Runtime platform: {platform}"))
    }
}
