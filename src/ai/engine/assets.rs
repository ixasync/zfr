use std::io::{Read, Seek};
use std::path::Path;

use anyhow::Result;

pub(super) trait ModelReader: Read + Seek {}
impl<T: Read + Seek> ModelReader for T {}

pub(super) fn acquire(ai: &Path) -> Result<(Vec<u8>, Box<dyn ModelReader>)> {
    #[cfg(feature = "bundled-ai")]
    {
        let _ = ai;
        let tokenizer = include_bytes!(env!("ZFR_AI_TOKENIZER"));
        let weights = include_bytes!(env!("ZFR_AI_WEIGHTS"));
        Ok((
            tokenizer.to_vec(),
            Box::new(std::io::Cursor::new(&weights[..])),
        ))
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
        Ok((fs::read(tokenizer)?, Box::new(File::open(weights)?)))
    }
}
