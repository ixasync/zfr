use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub(super) fn acquire(ai: &Path) -> Result<(Vec<u8>, PathBuf)> {
    #[cfg(feature = "bundled-ai")]
    {
        use std::fs::{self, File};
        use std::io::Write;
        use tempfile::NamedTempFile;

        let tokenizer = include_bytes!(env!("ZFR_AI_TOKENIZER"));
        let weights = include_bytes!(env!("ZFR_AI_WEIGHTS"));
        let dir = ai.join("models/qwen2.5-coder-1.5b-instruct");
        fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(ai.join("assets.lock"))?;
        lock.lock()?;
        let path = dir.join("qwen2.5-coder-1.5b-instruct-q4_k_m.gguf");
        if fs::metadata(&path).is_ok_and(|metadata| metadata.len() == weights.len() as u64) {
            return Ok((tokenizer.to_vec(), path));
        }
        eprintln!(
            "Extracting bundled AI model to {} (first use)...",
            path.display()
        );
        let mut staged = NamedTempFile::new_in(&dir)?;
        staged.write_all(weights)?;
        staged.as_file().sync_all()?;
        if path.exists() {
            fs::remove_file(&path)?;
        }
        staged.persist(&path)?;
        Ok((tokenizer.to_vec(), path))
    }
    #[cfg(not(feature = "bundled-ai"))]
    {
        use super::{download::Progress, platform::Manifest};
        use std::fs::{self, File};

        let adjacent = std::env::current_exe()?
            .parent()
            .map(|dir| dir.join("assets"));
        fs::create_dir_all(ai)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(ai.join("assets.lock"))?;
        lock.lock()?;
        let manifest = Manifest::read()?;
        let dir = ai.join("models/qwen2.5-coder-1.5b-instruct");
        let mut progress = Progress::default();
        let tokenizer = manifest
            .tokenizer
            .acquire(&dir, adjacent.as_deref(), &mut progress)?;
        let weights = manifest
            .weights
            .acquire(&dir, adjacent.as_deref(), &mut progress)?;
        Ok((fs::read(tokenizer)?, weights))
    }
}
