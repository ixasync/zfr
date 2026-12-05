use crate::{ai, config::Config, download, runner, setup, types::Tool, workspace};
use clap::{Parser, Subcommand, error::ErrorKind};
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    about = "ZFR — Zero Friction & Recall",
    after_help = "Run a tool with zfr <category>-<action> (zfr <category> <action> also works).\nFind a tool with zfr \"<search query>\".",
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
    /// Set or change the personal Git repository and authentication
    Config,
    /// Import a script or tool directory and commit it locally
    Add {
        local_path: PathBuf,
        /// Category, or category/action to choose a custom command name
        alias: Option<String>,
    },
    /// List workspace commands and their supported platforms
    List,
    /// Remove a command locally, or publish its deletion
    Remove {
        /// Category or category/action
        category: String,
        action: Option<String>,
        /// Update the workspace and publish the permanent deletion
        #[arg(long)]
        forever: bool,
    },
    /// Update the workspace and push its local commits
    Publish,
    /// Sync repositories and rebuild the local search index
    Update {
        #[command(subcommand)]
        target: Option<UpdateTarget>,
    },
    /// Search or run a tool by category and action
    #[command(external_subcommand)]
    Tool(Vec<String>),
}

#[derive(Subcommand)]
enum UpdateTarget {
    /// Update the installed zfr executable
    #[command(name = "self")]
    Client,
}

pub fn run() -> Result<(), String> {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            error.print().map_err(|error| error.to_string())?;
            return initialize_after_display();
        }
        Err(error) => error.exit(),
    };
    if cli.version {
        println!("zfr {}", env!("CARGO_PKG_VERSION"));
        return initialize_after_display();
    }

    let config = prepare_config()?;
    if matches!(
        &cli.command,
        Some(Commands::Update {
            target: Some(UpdateTarget::Client),
            ..
        })
    ) {
        return download::client::update(&config);
    }
    let reconfigure = matches!(&cli.command, Some(Commands::Config));
    setup::ensure_workspace(&config, reconfigure, true)?;
    if reconfigure {
        return Ok(());
    }
    match &cli.command {
        Some(Commands::Add { local_path, alias }) => {
            let alias = match alias {
                Some(alias) => alias.clone(),
                None => prompt_alias()?,
            };
            let import = workspace::prepare_import(local_path, &alias)?;
            println!("Run command: zfr {}-{}", import.category, import.action);
            loop {
                match setup::prompt("Add this tool? [y/N] ")?
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "y" | "yes" => break,
                    "" | "n" | "no" | "cancel" => {
                        println!("Add cancelled.");
                        return Ok(());
                    }
                    _ => println!("Enter y to add the tool or n to cancel."),
                }
            }
            let tool_name = format!("{}/{}", import.category, import.action);
            let lock = config.lock()?;
            let (committer, email) = setup::ensure_commit_identity(&config)?;
            let outcome = workspace::add(&config, import)?;
            let path = match &outcome {
                workspace::AddOutcome::Added(path) | workspace::AddOutcome::Overwritten(path) => {
                    path
                }
            };
            crate::vcs::gitw::commit_tool(&config.workspace(), path, &tool_name)
                .map_err(|error| format!("script imported but local commit failed: {error:#}"))?;
            workspace::unhide(&config, &tool_name)?;
            drop(lock);
            match outcome {
                workspace::AddOutcome::Added(path) => println!("Added {}", path.display()),
                workspace::AddOutcome::Overwritten(path) => {
                    println!(
                        "Script already existed and was overwritten: {}",
                        path.display()
                    );
                }
            }
            println!("Committer: {committer} <{email}>");
            crate::progress::report(
                "Updating search index",
                crate::progress::Activity::Thinking,
                || ai::builder::rebuild(&config),
            )
            .map_err(|error| format!("tool imported; search index update failed: {error:#}"))?;
            return Ok(());
        }
        Some(Commands::Remove {
            category,
            action,
            forever,
        }) => {
            let (category, action) = match action {
                Some(action) => (category.as_str(), action.as_str()),
                None => category
                    .split_once('/')
                    .ok_or("specify category/action or category action")?,
            };
            let name = workspace::command_name(category, action)?;
            if *forever {
                download::publish(&config, Some(&name))?;
                println!("Permanently removed {}.", name.replace('/', "-"));
                return Ok(());
            }
            return workspace::remove_local(&config, &name);
        }
        Some(Commands::List) => return show_platforms(&config),
        Some(Commands::Publish) => return download::publish(&config, None),
        Some(Commands::Update { target: None }) => return download::update(&config),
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
            show(&config, &tools.iter().collect::<Vec<_>>());
        }
        return Ok(());
    }
    if let Some(tool) = args.get(1).and_then(|action| {
        tools
            .iter()
            .find(|tool| tool.category == args[0] && tool.action == *action)
    }) {
        return runner::run(&config, tool, &args[2..]);
    }
    let name = &args[0];
    if args.len() == 1
        && std::path::Path::new(name)
            .file_name()
            .is_some_and(|part| part == name.as_str())
        && !name.starts_with('.')
        && config.workspace().join(name).is_dir()
    {
        let category: Vec<_> = tools.iter().filter(|tool| tool.category == *name).collect();
        if category.is_empty() {
            println!("No tools in {name}");
        } else {
            show(&config, &category);
        }
        return Ok(());
    }
    if let Some(tool) = hyphenated_tool(&tools, name)? {
        return runner::run(&config, tool, &args[1..]);
    }
    ai::recommend(&config, &tools, &args.join(" ")).map_err(|e| format!("{e:#}"))
}

fn hyphenated_tool<'a>(tools: &'a [Tool], name: &str) -> Result<Option<&'a Tool>, String> {
    let mut matches = tools.iter().filter(|tool| {
        name.strip_prefix(tool.category.as_str())
            .and_then(|suffix| suffix.strip_prefix('-'))
            == Some(tool.action.as_str())
    });
    let first = matches.next();
    if let (Some(first), Some(second)) = (first, matches.next()) {
        let choices = [first, second]
            .into_iter()
            .chain(matches)
            .map(|tool| format!("zfr {} {}", tool.category, tool.action))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "ambiguous tool name '{name}'; use one of: {choices}"
        ));
    }
    Ok(first)
}

fn initialize_after_display() -> Result<(), String> {
    io::stdout().flush().map_err(|error| error.to_string())?;
    setup::ensure_workspace(&prepare_config()?, false, false)
}

fn prepare_config() -> Result<Config, String> {
    let root = Config::root_path()?;
    if root.join("config.toml").exists() {
        Config::ensure()
    } else {
        crate::progress::report(
            "Preparing zfr workspace",
            crate::progress::Activity::Running,
            Config::ensure,
        )
    }
}

fn show(config: &Config, tools: &[&Tool]) {
    for tool in tools {
        let description = workspace::description(config, tool);
        if description.is_empty() {
            println!("{}", tool.command());
        } else {
            println!("{}  {}", tool.command(), description);
        }
    }
}

fn show_platforms(config: &Config) -> Result<(), String> {
    let tools = workspace::list(config)?;
    if tools.is_empty() {
        println!("No tools found in {}", config.workspace().display());
        return Ok(());
    }
    let color = io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    let rows: Vec<_> = tools
        .into_iter()
        .map(|row| {
            let platforms = match (row.windows, row.unix) {
                (true, true) => "Windows, macOS, Linux",
                (true, false) => "Windows",
                (false, true) => "macOS, Linux",
                (false, false) => "None",
            };
            let (status, ansi) = if row.tool.entrypoint.is_some() {
                ("Available", "\x1b[32m")
            } else {
                ("Unavailable", "\x1b[33m")
            };
            let description = workspace::description(config, &row.tool);
            (row.tool.command(), status, ansi, platforms, description)
        })
        .collect();
    let command_width = rows
        .iter()
        .map(|row| row.0.len())
        .max()
        .unwrap_or(0)
        .max("COMMAND".len());
    let status_width = "Unavailable".len();
    let platform_width = rows
        .iter()
        .map(|row| row.3.len())
        .max()
        .unwrap_or(0)
        .max("PLATFORMS".len());
    println!(
        "{:<command_width$}  {:<status_width$}  {:<platform_width$}  DESCRIPTION",
        "COMMAND", "STATUS", "PLATFORMS"
    );
    for (command, status, ansi, platforms, description) in rows {
        let status = format!("{status:<status_width$}");
        let status = if color {
            format!("{ansi}{status}\x1b[0m")
        } else {
            status
        };
        print!("{command:<command_width$}  {status}  {platforms:<platform_width$}");
        if !description.is_empty() {
            print!("  {description}");
        }
        println!();
    }
    Ok(())
}

fn prompt_alias() -> Result<String, String> {
    setup::prompt("Category or category/action: ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyphenated_names_match_whole_commands_and_detect_collisions() {
        let tools = [("dev", "show-me"), ("dev-show", "me")].map(|(category, action)| Tool {
            category: category.into(),
            action: action.into(),
            entrypoint: None,
        });
        assert!(hyphenated_tool(&tools, "dev-show").unwrap().is_none());
        let found = hyphenated_tool(&tools[..1], "dev-show-me")
            .unwrap()
            .unwrap();
        assert_eq!(found.action, "show-me");
        let error = hyphenated_tool(&tools, "dev-show-me").err().unwrap();
        assert!(error.contains("zfr dev show-me"));
        assert!(error.contains("zfr dev-show me"));
    }
}
