use std::process::Command;

use crate::config::Config;

mod permission;
mod python_uv;

pub fn run(config: &Config, category: &str, action: &str, args: &[String]) -> Result<(), String> {
    let directory = config.workspace().join(category).join(action);
    let candidates: &[(&str, &str)] = if cfg!(windows) {
        &[
            ("run.exe", "direct"),
            ("run.ps1", "powershell"),
            ("run.bat", "cmd"),
            ("run.py", "uv"),
        ]
    } else {
        &[("run", "direct"), ("run.sh", "sh"), ("run.py", "uv")]
    };
    let (entry, kind) = candidates
        .iter()
        .find(|(entry, _)| directory.join(entry).is_file())
        .ok_or_else(|| format!("no compatible entry point for {category} {action}"))?;
    let path = directory.join(entry);
    permission::ensure_executable(&path)?;
    let mut command = match *kind {
        "powershell" => {
            let mut command = Command::new("powershell.exe");
            command.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
            command.arg(&path);
            command
        }
        "cmd" => {
            let mut command = Command::new("cmd.exe");
            command.arg("/C").arg(&path);
            command
        }
        "uv" => python_uv::command(&path),
        "sh" => {
            let mut command = Command::new("sh");
            command.arg(&path);
            command
        }
        _ => Command::new(&path),
    };
    let status = command
        .args(args)
        .env("ZFR_TOOL_DIR", &directory)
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
