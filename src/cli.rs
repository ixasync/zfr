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
    /// Set or change the personal Git repository and token
    Config,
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
    if matches!(&cli.command, Some(Commands::Config)) {
        let _lock = config.lock()?;
        let (repo, token) = config.workspace_settings()?;
        return configure_workspace(&config, repo, token);
    }
    ensure_workspace_configured(&config)?;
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
        Some(Commands::Pull) => return download::sync_workspace(&config, "pull"),
        Some(Commands::Push) => return download::sync_workspace(&config, "push"),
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

fn ensure_workspace_configured(config: &Config) -> Result<(), String> {
    let _lock = config.lock()?;
    let (repo, token) = config.workspace_settings()?;
    match repo {
        Some(repo) => {
            if !config.workspace().join(".git").exists() {
                download::prepare_workspace(config, &repo, token.as_deref())?;
            }
            Ok(())
        }
        None => {
            println!("Set up your personal Git repository.");
            configure_workspace(config, None, token)
        }
    }
}

fn configure_workspace(
    config: &Config,
    current_repo: Option<String>,
    current_token: Option<String>,
) -> Result<(), String> {
    let label = match &current_repo {
        Some(repo) => format!("Git repository URL [{repo}]: "),
        None => "Git repository URL: ".to_owned(),
    };
    let entered_repo = prompt(&label)?;
    let repo = if entered_repo.is_empty() {
        current_repo.ok_or("a Git repository URL is required")?
    } else {
        entered_repo
    };
    if repo.contains('\n') || repo.contains('\r') {
        return Err("invalid Git repository URL".into());
    }
    let token = rpassword::prompt_password(if current_token.is_some() {
        "Git token (blank to keep, '-' to clear): "
    } else {
        "Git token (optional; blank to use existing Git authentication): "
    })
    .map_err(|e| format!("cannot read Git token: {e}"))?;
    let token = match token.as_str() {
        "" => current_token,
        "-" => None,
        _ => Some(token),
    };
    download::prepare_workspace(config, &repo, token.as_deref())?;
    config.save_workspace(&repo, token.as_deref())?;
    println!("Workspace ready at {}", config.workspace().display());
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
    prompt("Tool name (category/action): ")
}

fn prompt(label: &str) -> Result<String, String> {
    print!("{label}");
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut input = String::new();
    io::stdin()
        .read_line(&mut input)
        .map_err(|e| e.to_string())?;
    Ok(input.trim().to_owned())
}
