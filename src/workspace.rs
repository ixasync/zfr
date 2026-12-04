use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::{config::Config, types::Tool};

const RESERVED: &[&str] = &[
    "add", "config", "list", "remove", "publish", "mount", "sync", "clean", "update",
];
pub(crate) const ENTRIES: &[&str] = &["run", "run.exe", "run.sh", "run.ps1", "run.bat", "run.py"];

pub fn is_reserved(name: &str) -> bool {
    RESERVED.contains(&name.to_ascii_lowercase().as_str())
}

pub enum AddOutcome {
    Added(PathBuf),
    Overwritten(PathBuf),
}

pub struct Import<'a> {
    source: &'a Path,
    pub category: &'a str,
    pub action: &'a str,
    entry: Option<&'static str>,
}

pub fn prepare_import<'a>(source: &'a Path, alias: &'a str) -> Result<Import<'a>, String> {
    let metadata = fs::symlink_metadata(source)
        .map_err(|e| format!("cannot read {}: {e}", source.display()))?;
    if metadata.file_type().is_symlink() || (!metadata.is_file() && !metadata.is_dir()) {
        return Err("source must be a regular file or directory".into());
    }
    let (category, action) = match alias.split_once('/') {
        Some(parts) => parts,
        None => {
            let name = if metadata.is_dir() {
                source.file_name()
            } else {
                source.file_stem()
            };
            let action = name
                .and_then(|name| name.to_str())
                .filter(|name| valid_name(name))
                .ok_or("cannot derive a command name from this path; specify category/action")?;
            (alias, action)
        }
    };
    if !valid_name(category) || !valid_name(action) {
        return Err("category and action must use letters, digits, '-' or '_'".into());
    }
    if is_reserved(category) {
        return Err(format!("{category} is a reserved category name"));
    }
    let entry = if metadata.is_file() {
        Some(entry_name(source)?)
    } else {
        if !has_entry(source) {
            return Err("tool directory has no run entry point".into());
        }
        None
    };
    Ok(Import {
        source,
        category,
        action,
        entry,
    })
}

pub fn add(config: &Config, import: Import<'_>) -> Result<AddOutcome, String> {
    let Import {
        source,
        category,
        action,
        entry,
    } = import;
    let parent = config.workspace().join(category);
    fs::create_dir_all(&parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    let destination = parent.join(action);
    let temporary = parent.join(format!(".{action}.tmp"));
    if entry.is_none() {
        let source = fs::canonicalize(source).map_err(|e| e.to_string())?;
        let parent = fs::canonicalize(&parent).map_err(|e| e.to_string())?;
        if parent.starts_with(&source) {
            return Err("cannot import a directory into itself".into());
        }
    }
    fs::create_dir(&temporary).map_err(|e| format!("cannot stage tool: {e}"))?;
    install_tool(source, entry, &temporary, &destination).inspect_err(|_| {
        let _ = fs::remove_dir_all(&temporary);
    })
}

fn install_tool(
    source: &Path,
    entry: Option<&str>,
    temporary: &Path,
    destination: &Path,
) -> Result<AddOutcome, String> {
    let mut target = destination.to_path_buf();
    match fs::symlink_metadata(destination) {
        Ok(metadata) => {
            let Some(name) = entry.filter(|_| metadata.is_dir() && has_entry(destination)) else {
                return Err(format!("tool already exists: {}", destination.display()));
            };
            target.push(name);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot inspect {}: {e}", destination.display())),
    }
    if let Some(name) = entry {
        let staged = temporary.join(name);
        fs::copy(source, &staged).map_err(|e| format!("cannot copy tool: {e}"))?;
        if target != destination {
            let existed = match fs::symlink_metadata(&target) {
                Ok(_) => true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(e) => return Err(format!("cannot inspect {}: {e}", target.display())),
            };
            fs::rename(staged, &target).map_err(|e| format!("cannot install tool entry: {e}"))?;
            let _ = fs::remove_dir(temporary);
            return Ok(if existed {
                AddOutcome::Overwritten(target)
            } else {
                AddOutcome::Added(target)
            });
        }
    } else {
        copy_directory(source, temporary)?;
    }
    fs::rename(temporary, destination).map_err(|e| format!("cannot install tool: {e}"))?;
    Ok(AddOutcome::Added(match entry {
        Some(name) => destination.join(name),
        None => destination.to_owned(),
    }))
}

pub fn command_name(category: &str, action: &str) -> Result<String, String> {
    if !valid_name(category) || !valid_name(action) || is_reserved(category) {
        return Err("expected a tool name in the form category/action".into());
    }
    Ok(format!("{category}/{action}"))
}

fn hidden_directory(config: &Config) -> PathBuf {
    config.workspace().join(".git/zfr-hidden")
}

pub fn hidden_tools(config: &Config) -> Result<BTreeSet<String>, String> {
    let entries = match fs::read_dir(hidden_directory(config)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut hidden = BTreeSet::new();
    for entry in entries {
        let name = entry.map_err(|e| e.to_string())?.file_name();
        if let Some((category, action)) = name.to_str().and_then(|name| name.split_once('!')) {
            hidden.insert(command_name(category, action)?);
        }
    }
    Ok(hidden)
}

pub fn hide(config: &Config, alias: &str) -> Result<(), String> {
    let dir = hidden_directory(config);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    fs::write(dir.join(alias.replace('/', "!")), []).map_err(|e| e.to_string())
}

pub fn unhide(config: &Config, alias: &str) -> Result<(), String> {
    match fs::remove_file(hidden_directory(config).join(alias.replace('/', "!"))) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result.map_err(|e| e.to_string()),
    }
}

pub fn remove_local(config: &Config, alias: &str) -> Result<(), String> {
    let _lock = config.lock()?;
    if !has_entry(&config.workspace().join(alias)) {
        return Err(format!("unknown tool: {}", alias.replace('/', "-")));
    }
    hide(config, alias)?;
    println!("Removed {} locally.", alias.replace('/', "-"));
    Ok(())
}

// Order matches the command runner's platform preference.
const WINDOWS_ENTRIES: &[&str] = &["run.exe", "run.ps1", "run.bat", "run.py"];
const UNIX_ENTRIES: &[&str] = &["run", "run.sh", "run.py"];
const PLATFORM_ENTRIES: &[&str] = if cfg!(windows) {
    WINDOWS_ENTRIES
} else {
    UNIX_ENTRIES
};

pub fn scan(config: &Config) -> Result<Vec<Tool>, String> {
    let root = config.workspace();
    discover(&root, &hidden_tools(config)?, PLATFORM_ENTRIES)
        .map_err(|e| format!("cannot scan {}: {e}", root.display()))
}

pub struct ListedTool {
    pub tool: Tool,
    pub windows: bool,
    pub unix: bool,
}

pub fn list(config: &Config) -> Result<Vec<ListedTool>, String> {
    let root = config.workspace();
    let hidden = hidden_tools(config)?;
    let mut listed = BTreeMap::new();
    // Discover the host first so descriptions can use the same entry as the runner.
    for windows in [cfg!(windows), !cfg!(windows)] {
        let preferred = if windows {
            WINDOWS_ENTRIES
        } else {
            UNIX_ENTRIES
        };
        let tools = discover(&root, &hidden, preferred)
            .map_err(|e| format!("cannot scan {}: {e}", root.display()))?;
        for mut tool in tools {
            let supported = tool.entrypoint.is_some();
            if windows != cfg!(windows) {
                tool.entrypoint = None;
            }
            let row = listed
                .entry((tool.category.clone(), tool.action.clone()))
                .or_insert_with(|| ListedTool {
                    tool,
                    windows: false,
                    unix: false,
                });
            if windows {
                row.windows = supported;
            } else {
                row.unix = supported;
            }
        }
    }
    Ok(listed.into_values().collect())
}

fn discover(
    root: &Path,
    hidden: &BTreeSet<String>,
    preferred: &[&str],
) -> std::io::Result<Vec<Tool>> {
    let mut tools = Vec::new();
    for category in fs::read_dir(root)? {
        let category = category?;
        let name = category.file_name().to_string_lossy().into_owned();
        if !category.file_type()?.is_dir() || name.starts_with('.') || is_reserved(&name) {
            continue;
        }
        // A packaged tool takes precedence over a loose script of the same name.
        let mut entries = BTreeMap::new();
        for item in fs::read_dir(category.path())? {
            let item = item?;
            let kind = item.file_type()?;
            let filename = item.file_name().to_string_lossy().into_owned();
            if filename.starts_with('.') {
                continue;
            }
            let relative = Path::new(&name).join(&filename);
            let (action, priority, entry) = if kind.is_dir() && has_entry(&item.path()) {
                let entry = preferred
                    .iter()
                    .find(|entry| regular_file(&item.path().join(entry)))
                    .map(|entry| relative.join(entry));
                (filename, 0, entry)
            } else if kind.is_file() {
                let Some((stem, ext)) = filename.rsplit_once('.') else {
                    continue;
                };
                let Some(rank) = preferred
                    .iter()
                    .position(|entry| entry.strip_prefix("run.") == Some(ext))
                else {
                    continue;
                };
                if !valid_name(stem) {
                    continue;
                }
                (stem.to_owned(), rank + 1, Some(relative))
            } else {
                continue;
            };
            if hidden.contains(&format!("{name}/{action}")) {
                continue;
            }
            let slot = entries.entry(action).or_insert((usize::MAX, None));
            if priority < slot.0 {
                *slot = (priority, entry);
            }
        }
        tools.extend(entries.into_iter().map(|(action, (_, entrypoint))| Tool {
            category: name.clone(),
            action,
            entrypoint,
        }));
    }
    tools.sort_by(|a, b| (&a.category, &a.action).cmp(&(&b.category, &b.action)));
    Ok(tools)
}

fn regular_file(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_file())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn entry_name(path: &Path) -> Result<&'static str, String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("invalid script file name")?;
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match extension.as_str() {
        "sh" => Ok("run.sh"),
        "ps1" => Ok("run.ps1"),
        "bat" => Ok("run.bat"),
        "py" => Ok("run.py"),
        "exe" => Ok("run.exe"),
        "" if !name.starts_with('.') => Ok(if cfg!(windows) { "run.exe" } else { "run" }),
        _ => Err(format!("unsupported script type: {}", path.display())),
    }
}

pub(crate) fn has_entry(path: &Path) -> bool {
    ENTRIES.iter().any(|name| regular_file(&path.join(name)))
}

fn copy_directory(source: &Path, destination: &Path) -> Result<(), String> {
    for item in
        fs::read_dir(source).map_err(|e| format!("cannot read {}: {e}", source.display()))?
    {
        let item = item.map_err(|e| e.to_string())?;
        let kind = item.file_type().map_err(|e| e.to_string())?;
        if kind.is_symlink() {
            return Err(format!(
                "symbolic links are not supported: {}",
                item.path().display()
            ));
        }
        let target = destination.join(item.file_name());
        if kind.is_dir() {
            fs::create_dir(&target).map_err(|e| e.to_string())?;
            copy_directory(&item.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(item.path(), &target).map_err(|e| e.to_string())?;
        } else {
            return Err(format!("unsupported file type: {}", item.path().display()));
        }
    }
    Ok(())
}

pub fn description(config: &Config, tool: &Tool) -> String {
    let path = config.workspace().join(&tool.category).join(&tool.action);
    if let Some(entry) = &tool.entrypoint {
        if entry.components().count() == 2 {
            return fs::read_to_string(config.workspace().join(entry))
                .ok()
                .and_then(|text| first_comment(&text))
                .unwrap_or_default();
        }
    }
    let preferred: &[&str] = if cfg!(windows) {
        &["run.ps1", "run.bat", "run.py"]
    } else {
        &["run.sh", "run.py"]
    };
    for name in preferred {
        if let Ok(text) = fs::read_to_string(path.join(name)) {
            if let Some(comment) = first_comment(&text) {
                return comment;
            }
        }
    }
    if let Ok(text) = fs::read_to_string(path.join("README.md")) {
        if let Some(line) = text.lines().map(str::trim).find(|line| !line.is_empty()) {
            return line.trim_start_matches('#').trim().to_owned();
        }
    }
    String::new()
}

fn first_comment(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("#!") {
            continue;
        }
        let comment = line
            .strip_prefix('#')
            .or_else(|| line.strip_prefix("::"))
            .or_else(|| {
                let lower = line.to_ascii_lowercase();
                if lower.starts_with("rem ") {
                    Some(&line[4..])
                } else if lower.starts_with("@rem ") {
                    Some(&line[5..])
                } else {
                    None
                }
            });
        match comment.map(str::trim) {
            Some(comment) if !comment.is_empty() => return Some(comment.to_owned()),
            Some(_) => continue,
            None => break,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_reports_platforms_without_changing_host_discovery() -> anyhow::Result<()> {
        let temporary = tempfile::tempdir()?;
        let config = Config {
            root: temporary.path().to_path_buf(),
        };
        let root = config.workspace();
        fs::create_dir_all(root.join("git/author"))?;
        for file in [
            "git/author/run.sh",
            "git/author.ps1", // The packaged tool takes precedence on both platforms.
            "git/showme.ps1",
            "git/shared.py",
        ] {
            fs::write(root.join(file), [])?;
        }
        let listed = list(&config).map_err(anyhow::Error::msg)?;
        let platforms: Vec<_> = listed
            .iter()
            .map(|row| (row.tool.action.as_str(), row.windows, row.unix))
            .collect();
        assert_eq!(
            platforms,
            [
                ("author", false, true),
                ("shared", true, true),
                ("showme", true, false),
            ]
        );
        let indexed: Vec<_> = scan(&config)
            .map_err(anyhow::Error::msg)?
            .into_iter()
            .filter_map(|tool| tool.entrypoint)
            .collect();
        let listed_entries: Vec<_> = listed
            .into_iter()
            .filter_map(|row| row.tool.entrypoint)
            .collect();
        let expected = if cfg!(windows) {
            [
                PathBuf::from("git/shared.py"),
                PathBuf::from("git/showme.ps1"),
            ]
        } else {
            [
                PathBuf::from("git/author/run.sh"),
                PathBuf::from("git/shared.py"),
            ]
        };
        assert_eq!(indexed, expected);
        assert_eq!(listed_entries, expected);
        Ok(())
    }
}
