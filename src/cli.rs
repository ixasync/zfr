use crate::{ai, config::Config, download, runner, types::Tool, workspace};
use clap::{Parser, Subcommand};
use std::io::{self, Write};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    about = "Find and run tools from your personal workspace",
    version,
    disable_version_flag = true
)]
struct Cli {
    /// Print the version
    #[arg(short = 'v', long = "version")]
    version: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Add a local script or tool directory to the workspace
    Add {
        local_path: PathBuf,
        alias: Option<String>,
    },
    /// Fast-forward the personal tool repository
    Pull,
    /// Push committed changes from the personal tool repository
    Push,
    /// Search or run a tool by category and action
    #[command(external_subcommand)]
    Tool(Vec<String>),
}

pub fn run() -> Result<(), String> {
    let config = Config::ensure()?;
    let cli = Cli::parse();
    if cli.version {
        println!("zfr {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    match &cli.command {
        Some(Commands::Add { local_path, alias }) => {
            let alias = match alias {
                Some(alias) => alias.clone(),
                None => prompt_alias()?,
            };
            let destination = workspace::add(&config, local_path, &alias)?;
            println!("Added {}", destination.display());
            return Ok(());
        }
        Some(Commands::Pull) => return download::sync_workspace(&config.workspace(), "pull"),
        Some(Commands::Push) => return download::sync_workspace(&config.workspace(), "push"),
        _ => {}
    }
    let args = match cli.command {
        Some(Commands::Tool(args)) => args,
        _ => Vec::new(),
    };
    if args
        .first()
        .is_some_and(|name| workspace::is_reserved(name))
    {
        return Err(format!(
            "{} is reserved and not available in Phase 1",
            args[0]
        ));
    }
    let tools = workspace::scan(&config)?;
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
    if args.len() == 1 && config.workspace().join(&args[0]).is_dir() {
        if category.is_empty() {
            println!("No tools in {}", args[0]);
        } else {
            show(&category);
        }
        return Ok(());
    }
    if args.len() >= 2 && config.workspace().join(&args[0]).is_dir() {
        return Err(format!("unknown tool: {} {}", args[0], args[1]));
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

fn prompt_alias() -> Result<String, String> {
    print!("Tool name (category/action): ");
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut alias = String::new();
    io::stdin()
        .read_line(&mut alias)
        .map_err(|e| e.to_string())?;
    Ok(alias.trim().to_owned())
}
