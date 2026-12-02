use crate::{ai, config::Config, download, runner, types::Tool};
use clap::{Parser, Subcommand};
use std::io::{self, Write};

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
    /// Clone a personal tool repository into ~/.zfr/workspace
    Init { repo: Option<String> },
    /// Fast-forward the personal tool repository
    Pull,
    /// Push committed changes from the personal tool repository
    Push,
    /// Search or run a tool by category and action
    #[command(external_subcommand)]
    Tool(Vec<String>),
}

pub fn run() -> Result<(), String> {
    let cli = Cli::parse();
    if cli.version {
        println!("zfr {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if let Some(Commands::Init { repo }) = &cli.command {
        let repo = match repo {
            Some(repo) => repo.clone(),
            None => prompt_repo()?,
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
    match &cli.command {
        Some(Commands::Pull) => return download::sync_workspace(&config.workspace(), "pull"),
        Some(Commands::Push) => return download::sync_workspace(&config.workspace(), "push"),
        _ => {}
    }
    let args = match cli.command {
        Some(Commands::Tool(args)) => args,
        _ => Vec::new(),
    };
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
