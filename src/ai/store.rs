use std::fs::{self, File};
use std::io::{BufReader, BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MODEL: &str = "BAAI/bge-base-zh-v1.5";
pub const DIM: usize = 768;
pub(super) const INDEX_VERSION: &str = "1.1";

#[derive(Serialize, Deserialize)]
pub struct Index {
    pub version: String,
    pub last_git_commit: String,
    pub model_name: String,
    pub tools: Vec<Record>,
}

#[derive(Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body_excerpt: String,
    pub tags: Vec<String>,
    pub entrypoint: String,
    pub usage: String,
    pub file_hash: String,
    pub embedding: Vec<f32>,
    #[serde(default)]
    pub extracted_commands: Vec<String>,
}

impl Index {
    pub fn new(commit: String, tools: Vec<Record>) -> Self {
        Self {
            version: INDEX_VERSION.into(),
            last_git_commit: commit,
            model_name: MODEL.into(),
            tools,
        }
    }

    pub fn read(ai: &Path) -> Result<Option<Self>> {
        Ok(Self::read_cache(ai)?.filter(|index| index.version == INDEX_VERSION))
    }

    pub(super) fn read_cache(ai: &Path) -> Result<Option<Self>> {
        let file = match File::open(ai.join("index.json")) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let index: Self = serde_json::from_reader(BufReader::new(file))
            .context("invalid index.json; run zfr update")?;
        if index.model_name != MODEL {
            return Ok(None);
        }
        ensure!(
            matches!(index.version.as_str(), "1.0" | INDEX_VERSION),
            "incompatible index; run zfr update"
        );
        for tool in &index.tools {
            let norm2: f64 = tool.embedding.iter().map(|&x| f64::from(x).powi(2)).sum();
            ensure!(
                tool.embedding.len() == DIM && (norm2 - 1.).abs() < 1e-4,
                "invalid embedding for {}; run zfr update",
                tool.id
            );
        }
        Ok(Some(index))
    }

    pub fn save(&self, ai: &Path) -> Result<()> {
        let mut stage = tempfile::NamedTempFile::new_in(ai)?;
        {
            let mut writer = BufWriter::new(&mut stage);
            serde_json::to_writer(&mut writer, self)?;
            writer.flush()?;
        }
        stage.as_file().sync_all()?;
        stage
            .persist(ai.join("index.json"))
            .context("cannot replace index.json")?;
        #[cfg(unix)]
        File::open(ai)?.sync_all()?;
        Ok(())
    }
}

pub fn model_dir(ai: &Path) -> PathBuf {
    ai.join("models/bge-base-zh-v1.5")
}

pub fn file_digest(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_model_index_is_a_cache_miss() -> Result<()> {
        let ai = tempfile::tempdir()?;
        let tool = crate::types::Tool {
            category: "git".into(),
            action: "encoding".into(),
            entrypoint: None,
        };
        let mut record =
            crate::ai::card::extract(&tool, "git/encoding/run.py".into(), String::new(), b"");
        record.embedding = vec![0.; 512];
        record.embedding[0] = 1.;
        let mut index = Index::new(String::new(), vec![record]);
        index.model_name = "BAAI/bge-small-zh-v1.5".into();
        index.save(ai.path())?;

        assert!(Index::read(ai.path())?.is_none());
        assert!(Index::read_cache(ai.path())?.is_none());
        Ok(())
    }
}
