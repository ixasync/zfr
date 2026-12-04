use std::fs::{self, File};
use std::io::{BufReader, BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MODEL: &str = "BAAI/bge-small-zh-v1.5";
pub const DIM: usize = 512;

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
            version: "1.0".into(),
            last_git_commit: commit,
            model_name: MODEL.into(),
            tools,
        }
    }

    pub fn read(ai: &Path) -> Result<Option<Self>> {
        let file = match File::open(ai.join("index.json")) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let index: Self = serde_json::from_reader(BufReader::new(file))
            .context("invalid index.json; run zfr update --rebuild")?;
        ensure!(
            index.version == "1.0" && index.model_name == MODEL,
            "incompatible index; run zfr update --rebuild"
        );
        for tool in &index.tools {
            let norm2: f64 = tool.embedding.iter().map(|&x| f64::from(x).powi(2)).sum();
            ensure!(
                tool.embedding.len() == DIM && (norm2 - 1.).abs() < 1e-4,
                "invalid embedding for {}; run zfr update --rebuild",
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
    ai.join("models/bge-small-zh-v1.5")
}

pub fn file_digest(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}
