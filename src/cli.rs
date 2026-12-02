use crate::{ai, config::Config, download, runner, types::Tool};
use std::env;
use std::io::{self, Write};

pub fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    if matches!(args.first().map(String::as_str), Some("-h" | "--help")) {
        println!(
            "zfr [category [action [args...]]]\nzfr <keywords>\nzfr init [repository-url]\nzfr pull | push\nzfr -v | --version"
        );
        return Ok(());
    }
    if matches!(args.first().map(String::as_str), Some("-v" | "--version")) {
        println!("zfr {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "init") {
        if args.len() > 2 {
            return Err("usage: zfr init [repository-url]".into());
        }
        let repo = if let Some(repo) = args.get(1) {
            repo.clone()
        } else {
            prompt_repo()?
        };
        let config = Config::init(&repo)?;
        println!("Workspace ready at {}", config.workspace().display());
        return Ok(());
    }
    let config = match Config::load()? {
        Some(config) => config,
        None => {
            println!("Set up your personal tool repository first.");
            let repo = prompt_repo()?;
            Config::init(&repo)?
        }
    };
    if matches!(args.first().map(String::as_str), Some("pull" | "push")) {
        if args.len() != 1 {
            return Err("usage: zfr pull | push".into());
        }
        let operation = if args[0] == "pull" { "pull" } else { "push" };
        return download::sync_workspace(&config.workspace(), operation);
    }
    let tools = ai::scan(&config)?;
    if args.is_empty() {
        if tools.is_empty() {
            println!("No tools found in {}", config.workspace().display());
        } else {
            show(&tools.iter().collect::<Vec<_>>());
        }
        return Ok(());
    }
    if args.len() >= 2
        && tools
            .iter()
            .any(|tool| tool.category == args[0] && tool.action == args[1])
    {
        return runner::run(&config, &args[0], &args[1], &args[2..]);
    }
    let category: Vec<_> = tools
        .iter()
        .filter(|tool| tool.category == args[0])
        .collect();
    if args.len() == 1 && !category.is_empty() {
        show(&category);
        return Ok(());
    }
    let query = args.join(" ").to_lowercase();
    let matches = ai::search(&tools, &query);
    if matches.is_empty() {
        return Err(format!("no tool matches: {query}"));
    }
    show(&matches);
    Ok(())
}

fn show(tools: &[&Tool]) {
    for tool in tools {
        if tool.description.is_empty() {
            println!("{} {}", tool.category, tool.action);
        } else {
            println!("{} {}  {}", tool.category, tool.action, tool.description);
        }
    }
}

fn prompt_repo() -> Result<String, String> {
    print!("Git repository URL: ");
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut repo = String::new();
    io::stdin()
        .read_line(&mut repo)
        .map_err(|e| e.to_string())?;
    Ok(repo.trim().to_owned())
}
