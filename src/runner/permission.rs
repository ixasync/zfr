use std::path::Path;

#[cfg(unix)]
pub fn ensure_executable(path: &Path) -> Result<(), String> {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let metadata =
        fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut permissions = metadata.permissions();
    if permissions.mode() & 0o777 == 0o755 {
        return Ok(());
    }
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions).map_err(|e| {
        format!(
            "cannot set executable permission on {}: {e}",
            path.display()
        )
    })
}

#[cfg(not(unix))]
pub fn ensure_executable(_path: &Path) -> Result<(), String> {
    Ok(())
}
