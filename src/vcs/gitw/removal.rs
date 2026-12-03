use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use git2::{ErrorCode, Repository, Tree, build::CheckoutBuilder};

fn directory<'a>(
    repo: &'a Repository,
    tree: Option<&Tree>,
    path: &Path,
) -> Result<Option<Tree<'a>>> {
    let Some(tree) = tree else { return Ok(None) };
    match tree.get_path(path) {
        Ok(entry) if entry.kind() == Some(git2::ObjectType::Tree) => {
            Ok(Some(repo.find_tree(entry.id())?))
        }
        Ok(_) => Ok(None),
        Err(e) if e.code() == ErrorCode::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn is_tool(tree: Option<&Tree>) -> bool {
    tree.is_some_and(|tree| {
        crate::workspace::ENTRIES.iter().any(|name| {
            tree.get_name(name)
                .is_some_and(|e| e.kind() == Some(git2::ObjectType::Blob))
        })
    })
}

/// Called with the workspace locked, after fetching and merging the current remote branch.
pub fn prepare_removals(
    root: &Path,
    branch: &str,
    hidden: &BTreeSet<String>,
    forever: Option<&str>,
) -> Result<()> {
    if hidden.is_empty() && forever.is_none() {
        return Ok(());
    }
    let repo = Repository::open(root)?;
    let reference = format!("refs/heads/{branch}");
    let mut transaction = repo.transaction()?;
    transaction.lock_ref(&reference)?;
    ensure!(
        repo.find_reference("HEAD")?.symbolic_target() == Some(reference.as_str()),
        "workspace branch changed"
    );
    let parent = repo.head()?.peel_to_commit()?;
    let tree = parent.tree()?;
    let remote = match repo.find_reference(&format!("refs/remotes/origin/{branch}")) {
        Ok(reference) => Some(reference.peel_to_tree()?),
        Err(e) if e.code() == ErrorCode::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let mut names = hidden.clone();
    if let Some(name) = forever {
        names.insert(name.to_owned());
    }
    let mut snapshot = git2::Index::new()?;
    snapshot.read_tree(&tree)?;
    let mut removed = Vec::new();
    for name in names {
        let path = Path::new(&name);
        let upstream = directory(&repo, remote.as_ref(), path)?;
        let local = directory(&repo, Some(&tree), path)?;
        if Some(name.as_str()) == forever {
            ensure!(
                is_tool(local.as_ref()) || is_tool(upstream.as_ref()),
                "unknown tracked tool: {name}"
            );
        } else if upstream.is_some() {
            // A local hide must never delete a published command.
            continue;
        }
        if is_tool(local.as_ref()) {
            snapshot.remove_dir(path, 0)?;
            removed.push(name);
        }
    }
    if removed.is_empty() {
        return Ok(());
    }
    let signature = repo.signature()?;
    let next_tree = repo.find_tree(snapshot.write_tree_to(&repo)?)?;
    let message = format!("Remove workspace tools: {}", removed.join(", "));
    let id = repo.commit(
        None,
        &signature,
        &signature,
        &message,
        &next_tree,
        &[&parent],
    )?;
    transaction.set_target(&reference, id, Some(&signature), &message)?;
    repo.checkout_tree(
        next_tree.as_object(),
        Some(CheckoutBuilder::new().safe().overwrite_ignored(false)),
    )
    .context("cannot remove tool over local working changes")?;
    transaction.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, vcs::gitw::commit_tool, workspace};
    use std::fs;

    #[test]
    fn publish_preserves_remote_tools_hidden_on_this_machine() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let config = Config {
            root: tmp.path().to_owned(),
        };
        let root = config.workspace();
        let repo = Repository::init(&root)?;
        repo.config()?.set_str("user.name", "tester")?;
        repo.config()?.set_str("user.email", "tester@local")?;
        let published = "test/published";
        let draft = "test/draft";
        for name in [published, draft] {
            let path = root.join(name);
            fs::create_dir_all(&path)?;
            fs::write(path.join("run.sh"), name)?;
            commit_tool(&root, &path, name)?;
            if name == published {
                let head = repo.head()?;
                repo.reference(
                    &format!("refs/remotes/origin/{}", head.shorthand().unwrap()),
                    head.target().unwrap(),
                    true,
                    "test",
                )?;
            }
            workspace::remove_local(&config, name).map_err(anyhow::Error::msg)?;
        }
        assert!(
            workspace::scan(&config)
                .map_err(anyhow::Error::msg)?
                .is_empty()
        );
        let head = repo.head()?;
        let branch = head.shorthand().unwrap();
        let hidden = workspace::hidden_tools(&config).map_err(anyhow::Error::msg)?;
        prepare_removals(&root, branch, &hidden, None)?;
        let tree = repo.head()?.peel_to_tree()?;
        assert!(tree.get_path(Path::new(published)).is_ok());
        assert!(tree.get_path(Path::new(draft)).is_err());
        prepare_removals(&root, branch, &hidden, Some(published))?;
        assert!(
            repo.head()?
                .peel_to_tree()?
                .get_path(Path::new(published))
                .is_err()
        );
        Ok(())
    }
}
