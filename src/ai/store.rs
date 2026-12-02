use std::fs;
use std::path::Path;

use crate::{config::Config, types::Tool};

pub fn scan(config: &Config) -> Result<Vec<Tool>, String> {
    let workspace = config.workspace();
    let mut tools = Vec::new();
    for category in
        fs::read_dir(&workspace).map_err(|e| format!("cannot scan {}: {e}", workspace.display()))?
    {
        let category = category.map_err(|e| e.to_string())?;
        if !category.file_type().map_err(|e| e.to_string())?.is_dir() {
            continue;
        }
        let category_name = category.file_name().to_string_lossy().into_owned();
        for action in fs::read_dir(category.path()).map_err(|e| e.to_string())? {
            let action = action.map_err(|e| e.to_string())?;
            if !action.file_type().map_err(|e| e.to_string())?.is_dir()
                || !has_entry(&action.path())
            {
                continue;
            }
            tools.push(Tool {
                category: category_name.clone(),
                action: action.file_name().to_string_lossy().into_owned(),
                description: description(&action.path()),
            });
        }
    }
    tools.sort_by(|a, b| (&a.category, &a.action).cmp(&(&b.category, &b.action)));
    Ok(tools)
}

fn has_entry(path: &Path) -> bool {
    ["run", "run.sh", "run.py", "run.exe", "run.ps1", "run.bat"]
        .iter()
        .any(|name| path.join(name).is_file())
}

fn description(path: &Path) -> String {
    if let Ok(text) = fs::read_to_string(path.join("README.md")) {
        if let Some(line) = text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with('#'))
        {
            return line.to_owned();
        }
    }
    for name in ["run.sh", "run.ps1", "run.bat", "run.py"] {
        if let Ok(text) = fs::read_to_string(path.join(name)) {
            if let Some(line) = text.lines().take(10).map(str::trim).find_map(|line| {
                line.strip_prefix('#')
                    .or_else(|| line.strip_prefix("::"))
                    .map(str::trim)
                    .filter(|line| !line.is_empty() && !line.starts_with('!'))
            }) {
                return line.to_owned();
            }
        }
    }
    String::new()
}
