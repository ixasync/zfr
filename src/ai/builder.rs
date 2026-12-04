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
    store::{Index, Record},
};
use crate::{config::Config, types::Tool, workspace};

// Capture the bytes for extraction and the digest in the same pass, including for large binaries.
pub(super) fn snapshot(path: &Path) -> Result<(String, Vec<u8>)> {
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
    build(config)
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
fn build(config: &Config) -> Result<()> {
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
            .filter(|r| r.file_hash == hash && r.entrypoint == path && r.assets.is_some())
        {
            records.push((old, None));
            reused += 1;
            continue;
        }
        let record = card::extract(&tool, path, hash, &prefix);
        records.push((record, Some(prefix)));
    }
    drop(workspace_lock);
    let mut engine = None;
    let mut generated = 0;
    let mut failed = 0;
    let mut without_source = 0;
    let to_generate = records
        .iter()
        .filter(|(_, prefix)| prefix.is_some())
        .count();
    let mut processed = 0;
    for (record, prefix) in &mut records {
        let Some(prefix) = prefix.take() else {
            continue;
        };
        processed += 1;
        eprintln!(
            "Generating search assets ({processed}/{to_generate}): {}",
            record.id
        );
        let source = card::source_text(&prefix);
        if source.trim().is_empty() {
            without_source += 1;
            continue;
        }
        let model = match &mut engine {
            Some(model) => model,
            None => {
                engine.insert(Engine::load(&ai).context("cannot initialize Qwen for indexing")?)
            }
        };
        match model.describe(&record.entrypoint, &record.usage, &source) {
            Ok(assets) => {
                card::set_assets(record, assets);
                generated += 1;
            }
            Err(error) => {
                eprintln!(
                    "Could not generate bilingual assets for {}: {error:#}",
                    record.id
                );
                failed += 1;
            }
        }
    }
    let index = Index::new(
        commit,
        records.into_iter().map(|(record, _)| record).collect(),
    );
    if !same_commit || index.tools.len() != reused || !cache.is_empty() {
        index.save(&ai)?;
    }
    eprintln!(
        "Indexed {} tools ({generated} generated, {reused} reused, {without_source} without readable source, {failed} failed).",
        index.tools.len()
    );
    anyhow::ensure!(
        failed == 0,
        "Bilingual assets are incomplete. Run zfr update to retry."
    );
    Ok(())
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
