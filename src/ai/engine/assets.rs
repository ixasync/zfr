use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
#[cfg(not(feature = "bundled-ai"))]
use memmap2::Mmap;

pub(super) enum WeightData {
    #[cfg(feature = "bundled-ai")]
    Embedded(&'static [u8]),
    #[cfg(not(feature = "bundled-ai"))]
    Mapped(Mmap),
}

impl AsRef<[u8]> for WeightData {
    fn as_ref(&self) -> &[u8] {
        match self {
            #[cfg(feature = "bundled-ai")]
            Self::Embedded(bytes) => bytes,
            #[cfg(not(feature = "bundled-ai"))]
            Self::Mapped(map) => map,
        }
    }
}

pub(super) fn acquire(ai: &Path) -> Result<(Vec<u8>, Arc<WeightData>)> {
    #[cfg(feature = "bundled-ai")]
    {
        let _ = ai;
        let tokenizer = include_bytes!(env!("ZFR_AI_TOKENIZER"));
        let weights = include_bytes!(env!("ZFR_AI_WEIGHTS"));
        Ok((tokenizer.to_vec(), Arc::new(WeightData::Embedded(weights))))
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
        let file = File::open(weights)?;
        // SAFETY: zfr publishes verified weights atomically and never modifies a mapped file.
        let mapped = unsafe { Mmap::map(&file)? };
        Ok((fs::read(tokenizer)?, Arc::new(WeightData::Mapped(mapped))))
    }
}
