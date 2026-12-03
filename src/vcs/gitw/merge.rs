use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use git2::{ErrorCode, Oid, Repository, Tree, build::CheckoutBuilder};

/// Return whether the local branch has a commit after synchronizing.
pub(super) fn update_branch(root: &Path, branch: &str) -> Result<bool> {
    let repo = Repository::open(root)?;
    ensure!(
        repo.state() == git2::RepositoryState::Clean && !repo.index()?.has_conflicts(),
        "finish the pending Git operation before updating"
    );
    let reference = format!("refs/heads/{branch}");
    let mut transaction = repo.transaction()?;
    transaction.lock_ref(&reference)?;
    ensure!(
        repo.find_reference("HEAD")?.symbolic_target() == Some(reference.as_str()),
        "the checked-out branch changed during update"
    );

    let local = match repo.head() {
        Ok(head) => Some(head.peel_to_commit()?),
        Err(e) if e.code() == ErrorCode::UnbornBranch => None,
        Err(e) => return Err(e.into()),
    };
    let remote = match repo.find_reference(&format!("refs/remotes/origin/{branch}")) {
        Ok(reference) => reference.peel_to_commit()?,
        Err(e) if e.code() == ErrorCode::NotFound => return Ok(local.is_some()),
        Err(e) => return Err(e.into()),
    };
    let mut target = remote.id();
    if let Some(local) = local {
        if local.id() == remote.id() || repo.graph_descendant_of(local.id(), remote.id())? {
            return Ok(true);
        }
        if !repo.graph_descendant_of(remote.id(), local.id())? {
            // Two machines can independently add the first script to an empty remote.
            let base = match repo.merge_base(local.id(), remote.id()) {
                Ok(id) => Some(repo.find_commit(id)?.tree()?),
                Err(e) if e.code() == ErrorCode::NotFound => None,
                Err(e) => return Err(e.into()),
            };
            let merged = merge_directory(
                &repo,
                base.as_ref(),
                Some(&local.tree()?),
                Some(&remote.tree()?),
            )?;
            let signature = repo.signature()?;
            target = repo.commit(
                None,
                &signature,
                &signature,
                "Merge workspace updates",
                &repo.find_tree(merged)?,
                &[&local, &remote],
            )?;
        }
    }
    transaction.set_target(&reference, target, None, "update workspace")?;
    let commit = repo.find_commit(target)?;
    repo.checkout_tree(
        commit.as_object(),
        Some(CheckoutBuilder::new().safe().overwrite_ignored(false)),
    )
    .context("cannot apply workspace update over local working files")?;
    transaction.commit()?;
    Ok(true)
}

type Entry = (Oid, i32);
const DIRECTORY: i32 = 0o040000;

fn child_tree<'a>(repo: &'a Repository, entry: Option<Entry>) -> Result<Option<Tree<'a>>> {
    match entry {
        Some((id, DIRECTORY)) => Ok(Some(repo.find_tree(id)?)),
        _ => Ok(None),
    }
}

// Resolve each script as a whole file, including binary entries and deletions.
fn merge_directory(
    repo: &Repository,
    base: Option<&Tree>,
    local: Option<&Tree>,
    remote: Option<&Tree>,
) -> Result<Oid> {
    let names: BTreeSet<Vec<u8>> = [base, local, remote]
        .into_iter()
        .flatten()
        .flat_map(|tree| tree.iter().map(|entry| entry.name_bytes().to_owned()))
        .collect();
    let mut merged = repo.treebuilder(None)?;
    for name in names {
        let entry = |tree: Option<&Tree>| {
            tree.and_then(|t| t.get_name_bytes(&name))
                .map(|e| (e.id(), e.filemode()))
        };
        let (base, local, remote) = (entry(base), entry(local), entry(remote));
        let selected = if local == base {
            remote
        } else if remote == base || remote == local {
            local
        } else if [local, remote]
            .into_iter()
            .flatten()
            .all(|(_, mode)| mode == DIRECTORY)
            && (base.is_none_or(|(_, mode)| mode == DIRECTORY)
                || (local.is_some() && remote.is_some()))
        {
            let subtree = merge_directory(
                repo,
                child_tree(repo, base)?.as_ref(),
                child_tree(repo, local)?.as_ref(),
                child_tree(repo, remote)?.as_ref(),
            )?;
            if repo.find_tree(subtree)?.is_empty() {
                None
            } else {
                Some((subtree, DIRECTORY))
            }
        } else {
            local
        };
        if let Some((id, mode)) = selected {
            merged.insert(name.as_slice(), id, mode)?;
        }
    }
    Ok(merged.write()?)
}
