use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, ensure};
use git2::{AttrCheckFlags, AttrValue, Repository, StatusOptions};

pub(super) const CONFIG: &[(&str, &str)] = &[
    ("core.autocrlf", "false"),
    ("core.eol", "lf"),
    ("core.quotepath", "false"),
    ("i18n.commitEncoding", "utf-8"),
    ("i18n.logOutputEncoding", "utf-8"),
];

pub(super) fn configure(repo: &Repository) -> Result<(), git2::Error> {
    let mut local = repo.config()?.open_level(git2::ConfigLevel::Local)?;
    for &(key, value) in CONFIG {
        if local.get_string(key).ok().as_deref() != Some(value) {
            local.set_str(key, value)?;
        }
    }
    Ok(())
}

fn script_path(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == "run")
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "sh" | "bash" | "zsh" | "fish" | "py" | "ps1" | "bat" | "cmd" | "pl" | "rb"
                )
            })
}

fn binary_bytes(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .any(|&b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0c))
}

// 去除 UTF-8 BOM，并将 CRLF 和单独的 CR 统一为 LF。
fn clean(text: &str) -> std::borrow::Cow<'_, str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        text.into()
    }
}

fn normalize_file(path: &Path, executable: bool) -> Result<bool> {
    let mut input = BufReader::new(fs::File::open(path)?);
    let prefix = input.fill_buf()?;
    if script_path(path) && (prefix.starts_with(&[0xff, 0xfe]) || prefix.starts_with(&[0xfe, 0xff]))
    {
        anyhow::bail!("script is UTF-16; save it as UTF-8 before committing");
    }
    if binary_bytes(prefix) || prefix.starts_with(b"%PDF-") {
        return Ok(false);
    }
    let mut bytes = Vec::new();
    input.read_to_end(&mut bytes)?;
    drop(input);
    if binary_bytes(&bytes) {
        return Ok(false);
    }
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(_) if !script_path(path) => return Ok(false),
        Err(_) => anyhow::bail!("script is not encoded in UTF-8"),
    };
    let cleaned = clean(text);
    let script = executable && (script_path(path) || cleaned.starts_with("#!"));
    if cleaned.as_bytes() != bytes {
        let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("missing parent")?)?;
        temp.write_all(cleaned.as_bytes())?;
        temp.as_file()
            .set_permissions(fs::metadata(path)?.permissions())?;
        temp.persist(path)?;
    }
    #[cfg(unix)]
    if script {
        use std::os::unix::fs::PermissionsExt;
        let permissions = fs::metadata(path)?.permissions();
        let mode = permissions.mode();
        if mode & 0o100 == 0 {
            fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o100))?;
        }
    }
    Ok(script)
}

// 使用 Git 的文件列表，跳过忽略项、子模块、符号链接和已删除的路径。
pub(super) fn prepare(root: &Path, selected: &[&Path], executable: bool) -> Result<Vec<PathBuf>> {
    for path in selected {
        ensure!(
            path.components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir)),
            "expected a repository-relative path"
        );
    }
    let repo = Repository::open(root)?;
    let index = repo.index()?;
    ensure!(
        !index.has_conflicts(),
        "resolve index conflicts before committing"
    );
    let mut opts = StatusOptions::new();
    opts.include_unmodified(true)
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .exclude_submodules(true);
    let mut scripts = Vec::new();
    for status in repo.statuses(Some(&mut opts))?.iter() {
        #[cfg(unix)]
        let rel = {
            use std::os::unix::ffi::OsStrExt;
            Path::new(std::ffi::OsStr::from_bytes(status.path_bytes()))
        };
        #[cfg(not(unix))]
        let rel = Path::new(status.path().context("invalid UTF-8 repository path")?);
        if !selected.is_empty()
            && !selected
                .iter()
                .any(|p| rel.starts_with(p.strip_prefix(".").unwrap_or(p)))
        {
            continue;
        }
        if index
            .get_path(rel, 0)
            .is_some_and(|e| matches!(e.mode, 0o120000 | 0o160000))
        {
            continue;
        }
        let path = root.join(rel);
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            continue;
        }
        if rel.ancestors().skip(1).any(|p| root.join(p).is_symlink()) {
            continue;
        }
        if matches!(
            AttrValue::from_bytes(repo.get_attr_bytes(
                rel,
                "text",
                AttrCheckFlags::FILE_THEN_INDEX
            )?),
            AttrValue::False
        ) {
            continue;
        }
        if normalize_file(&path, executable)
            .with_context(|| format!("cannot normalize {}", rel.display()))?
        {
            scripts.push(rel.to_owned());
        }
    }
    Ok(scripts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_script_without_touching_binary_data() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("run.sh");
        fs::write(&path, "\u{feff}#!/bin/sh\r\necho 一\recho 二\n")?;
        assert!(normalize_file(&path, true)?);
        assert_eq!(fs::read_to_string(&path)?, "#!/bin/sh\necho 一\necho 二\n");
        fs::write(&path, b"asset\0\r\n")?;
        assert!(!normalize_file(&path, true)?);
        assert_eq!(fs::read(&path)?, b"asset\0\r\n");
        Ok(())
    }
}
