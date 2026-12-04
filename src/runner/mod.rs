use std::process::Command;

use crate::config::Config;

mod permission;
mod python_uv;

pub fn run(config: &Config, tool: &crate::types::Tool, args: &[String]) -> Result<(), String> {
    let (category, action) = (&tool.category, &tool.action);
    let entry = tool
        .entrypoint
        .as_ref()
        .ok_or_else(|| format!("no compatible entry point for {category} {action}"))?;
    let path = config.workspace().join(entry);
    let directory = path.parent().ok_or("entry point has no parent")?;
    let kind = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
    permission::ensure_executable(&path)?;
    let mut command = match kind {
        "ps1" => {
            let mut command = Command::new("powershell.exe");
            command.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
            command.arg(&path);
            command
        }
        "bat" => {
            let mut command = Command::new("cmd.exe");
            command.arg("/C").arg(&path);
            command
        }
        "py" => python_uv::command(&path),
        "sh" => {
            let mut command = Command::new("sh");
            command.arg(&path);
            command
        }
        _ => Command::new(&path),
    };
    let status = command
        .args(args)
        .env("ZFR_TOOL_DIR", directory)
        .env("ZFR_CACHE_DIR", config.cache())
        .env(
            "ZFR_OS",
            if cfg!(windows) {
                "windows"
            } else if cfg!(target_os = "macos") {
                "macos"
            } else {
                "linux"
            },
        )
        .status()
        .map_err(|e| format!("cannot run {}: {e}", path.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{category} {action} exited with {status}"))
    }
}
