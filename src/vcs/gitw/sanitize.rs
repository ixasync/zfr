use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Result, ensure};
use git2::{Index, Repository};

const ATTRIBUTES: &str = "* text=auto eol=lf
*.sh text eol=lf
*.bash text eol=lf
*.zsh text eol=lf
*.py text eol=lf
*.rb text eol=lf
*.pl text eol=lf
*.js text eol=lf
*.ts text eol=lf
*.lua text eol=lf
*.bat text eol=crlf
*.cmd text eol=crlf
*.ps1 text eol=crlf
*.png binary
*.jpg binary
*.jpeg binary
*.gif binary
*.zip binary
*.tar binary
*.gz binary
*.exe binary
*.bin binary
";

const EDITOR: &str = "root = true

[*]
charset = utf-8
end_of_line = lf
insert_final_newline = true

[*.{bat,cmd,ps1}]
end_of_line = crlf
";

pub(super) const STANDARDS: &[(&str, &str)] =
    &[(".gitattributes", ATTRIBUTES), (".editorconfig", EDITOR)];

pub(super) fn ensure_repo_standards(root: &Path) -> Result<()> {
    configure(&Repository::open(root)?)?;
    for &(name, contents) in STANDARDS {
        let path = root.join(name);
        match path.symlink_metadata() {
            Ok(_) => continue,
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
        // 仅创建缺失的规范文件，已有规则由仓库维护者决定。
        let mut temp = tempfile::NamedTempFile::new_in(root)?;
        temp.write_all(contents.as_bytes())?;
        match temp.persist_noclobber(path) {
            Ok(_) => {}
            Err(err) if err.error.kind() == ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

pub(super) const CONFIG: &[(&str, &str)] = &[
    ("core.autocrlf", "false"),
    ("core.eol", "lf"),
    #[cfg(windows)]
    ("core.filemode", "false"),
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

pub(super) fn script_path(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == "run")
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "sh" | "bash"
                        | "zsh"
                        | "fish"
                        | "py"
                        | "ps1"
                        | "bat"
                        | "cmd"
                        | "pl"
                        | "rb"
                        | "js"
                        | "ts"
                        | "lua"
                )
            })
}

pub(super) fn validate_selection(index: &Index, selected: &[&Path]) -> Result<()> {
    ensure!(
        !index.has_conflicts(),
        "resolve index conflicts before committing"
    );
    for path in selected {
        ensure!(
            path.components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir)),
            "expected a repository-relative path"
        );
    }
    Ok(())
}

// 只按暂存区路径和模式识别脚本。无需读取脚本内容或改变工作区权限。
pub(super) fn executable_paths(index: &Index, selected: &[&Path]) -> Result<Vec<PathBuf>> {
    let mut scripts = Vec::new();
    for entry in index.iter() {
        if entry.mode != 0o100644 {
            continue;
        }
        #[cfg(unix)]
        let path = {
            use std::os::unix::ffi::OsStrExt;
            Path::new(std::ffi::OsStr::from_bytes(&entry.path))
        };
        #[cfg(not(unix))]
        let path = Path::new(std::str::from_utf8(&entry.path)?);
        let mut paths = selected.iter().map(|p| p.strip_prefix(".").unwrap_or(p));
        if paths.clone().any(|p| p == path)
            || (script_path(path) && (selected.is_empty() || paths.any(|p| path.starts_with(p))))
        {
            scripts.push(path.to_owned());
        }
    }
    Ok(scripts)
}
