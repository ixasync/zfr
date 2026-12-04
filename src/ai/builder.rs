use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow};
use git2::{ErrorCode, Repository};
use sha2::{Digest, Sha256};

use super::{
    card,
    engine::Engine,
    store::{Embeddings, Index, Record},
};
use crate::{config::Config, types::Tool, workspace};

// Capture the bytes for extraction and the digest in the same pass, including for large binaries.
fn snapshot(path: &Path) -> Result<(String, Vec<u8>)> {
    const PREFIX: usize = 64 * 1024;
    let mut file = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    let mut hash = Sha256::new();
    let mut prefix = Vec::new();
    let mut buf = [0; 16384];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        let keep = (PREFIX - prefix.len()).min(n);
        prefix.extend_from_slice(&buf[..keep]);
    }
    Ok((format!("{:x}", hash.finalize()), prefix))
}

pub(super) fn workspace_commit(root: &Path) -> Result<String> {
    let repo = Repository::open(root)?;
    match repo.head() {
        Ok(head) => Ok(head.peel_to_commit()?.id().to_string()),
        Err(e) if e.code() == ErrorCode::UnbornBranch => Ok(String::new()),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn index_lock(config: &Config) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(config.root.join("ai/index.lock"))
}

pub fn rebuild(config: &Config) -> Result<()> {
    let lock = index_lock(config)?;
    lock.lock()?;
    eprintln!("Updating the search index.");
    build(config, &mut None)?;
    Ok(())
}

pub fn schedule(config: &Config) -> io::Result<()> {
    let log_path = config.root.join("ai/index.log");
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(["update", "index-worker"])
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.spawn()?;
    println!(
        "Index update started in the background. Log: {}",
        log_path.display()
    );
    Ok(())
}

// The caller holds the index lock. Release the workspace lock after taking a snapshot.
pub fn build(config: &Config, engine: &mut Option<Engine>) -> Result<Index> {
    let workspace_lock = config.lock().map_err(anyhow::Error::msg)?;
    let ai = config.root.join("ai");
    let root = config.workspace();
    let commit = workspace_commit(&root)?;
    let previous = match Index::read(&ai) {
        Ok(index) => index,
        Err(error) => {
            eprintln!("Rebuilding the search index because the cache could not be read: {error:#}");
            None
        }
    };
    let same_commit = previous
        .as_ref()
        .is_some_and(|index| index.last_git_commit == commit);
    let mut cache: HashMap<_, _> = previous
        .into_iter()
        .flat_map(|index| index.tools)
        .map(|t| (t.id.clone(), t))
        .collect();
    let mut records = Vec::new();
    let mut reused = 0;
    for tool in workspace::scan(config).map_err(anyhow::Error::msg)? {
        let Some(entry) = &tool.entrypoint else {
            continue;
        };
        let path = entry
            .to_str()
            .context("non-UTF-8 entry point")?
            .replace(std::path::MAIN_SEPARATOR, "/");
        let (hash, prefix) = snapshot(&root.join(entry))?;
        if let Some(old) = cache
            .remove(&tool.id())
            .filter(|r| r.file_hash == hash && r.entrypoint == path)
        {
            records.push((old, false));
            reused += 1;
            continue;
        }
        let record = card::extract(&tool, path, hash, &prefix);
        records.push((record, true));
    }
    drop(workspace_lock);
    for (record, _) in records
        .iter_mut()
        .filter(|(_, needs_embedding)| *needs_embedding)
    {
        let model = match engine {
            Some(model) => model,
            None => engine.insert(Engine::load(&ai)?),
        };
        record.embeddings =
            embed_record(model, record).with_context(|| format!("cannot embed {}", record.id))?;
    }
    let index = Index::new(
        commit,
        records.into_iter().map(|(record, _)| record).collect(),
    );
    let embedded = index.tools.len() - reused;
    if !same_commit || embedded > 0 || !cache.is_empty() {
        index.save(&ai)?;
    }
    eprintln!(
        "Indexed {} tools ({} embedded, {} reused).",
        index.tools.len(),
        embedded,
        reused
    );
    Ok(index)
}

fn embed_record(model: &mut Engine, record: &Record) -> Result<Embeddings> {
    let summary = model.embed(&card::summary(record))?;
    let mut optional = |text: &str| (!text.is_empty()).then(|| model.embed(text)).transpose();
    Ok(Embeddings {
        summary,
        comments: optional(&record.comments)?,
        keywords: optional(&record.keywords.join(" "))?,
        pinyin: if record.pinyin.full.is_empty() {
            None
        } else {
            Some(model.embed(&format!(
                "{} {}",
                record.pinyin.full, record.pinyin.initials
            ))?)
        },
    })
}

// Cold offline search has no persisted vectors. Build only the lexical cards in memory.
pub fn offline_cards(config: &Config, tools: &[Tool]) -> Result<Vec<Record>> {
    tools
        .iter()
        .filter_map(|tool| tool.entrypoint.as_ref().map(|entry| (tool, entry)))
        .map(|(tool, entry)| read_card(config, tool, entry))
        .collect()
}

pub(super) fn read_card(config: &Config, tool: &Tool, entry: &Path) -> Result<Record> {
    let mut prefix = Vec::new();
    File::open(config.workspace().join(entry))?
        .take(64 * 1024)
        .read_to_end(&mut prefix)?;
    let relative = entry
        .to_str()
        .ok_or_else(|| anyhow!("non-UTF-8 entry point"))?
        .replace(std::path::MAIN_SEPARATOR, "/");
    Ok(card::extract(tool, relative, String::new(), &prefix))
}
