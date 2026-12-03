use std::fs;
use std::io::{self, IsTerminal, Write};

use url::Url;

use crate::config::Config;
use crate::download;
use crate::vcs::gitw::{AuthConfig, create_git_wrap};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Authentication {
    Ssh,
    Https,
}

pub fn ensure_workspace(config: &Config, reconfigure: bool, prepare: bool) -> Result<(), String> {
    let _lock = config.lock()?;
    let (repo, auth) = config.workspace_settings()?;
    match repo {
        Some(repo) if !reconfigure => {
            if prepare && !config.workspace().join(".git").exists() {
                let git = create_git_wrap(config.force_embedded_git()?, auth);
                download::prepare_workspace(config, &repo, git.as_ref())?;
            }
            Ok(())
        }
        repo => configure(config, repo.as_deref(), &auth),
    }
}

fn configure(
    config: &Config,
    current_repo: Option<&str>,
    current_auth: &AuthConfig,
) -> Result<(), String> {
    println!("Set up your workspace.");
    println!(
        "We recommend using a new, empty Git repository to manage and sync your scripts and tools."
    );
    let (mut repo, address_type) = prompt_repository(current_repo, None)?;
    println!("{}", highlight("1. SSH key (recommended, default)"));
    println!("2. HTTPS username and password or personal access token");
    let authentication = loop {
        match prompt("Authentication method [1]: ")?.as_str() {
            "" | "1" => break Authentication::Ssh,
            "2" => break Authentication::Https,
            _ => eprintln!("Choose 1 for SSH or 2 for HTTPS."),
        }
    };
    if address_type != authentication {
        (repo, _) = prompt_repository(None, Some(authentication))?;
    }
    let auth = match authentication {
        Authentication::Ssh => configure_ssh()?,
        Authentication::Https => configure_https(
            current_repo
                .filter(|current| *current == repo.as_str())
                .map(|_| current_auth),
        )?,
    };

    println!("Checking repository access...");
    let git = create_git_wrap(config.force_embedded_git()?, auth.clone());
    git.check_remote(&config.root, &repo).map_err(|error| {
        format!(
            "cannot access the repository using {}: {error:#}",
            git.name()
        )
    })?;
    download::prepare_workspace(config, &repo, git.as_ref())?;
    config.save_workspace(&repo, &auth)?;
    println!("Workspace ready at {}", config.workspace().display());
    Ok(())
}

fn prompt_repository(
    current: Option<&str>,
    required: Option<Authentication>,
) -> Result<(String, Authentication), String> {
    let label = match (current, required) {
        (_, Some(Authentication::Ssh)) => "SSH repository URL: ".to_owned(),
        (_, Some(Authentication::Https)) => "HTTPS repository URL: ".to_owned(),
        (Some(repo), None) => format!("Workspace Git repository URL [{repo}]: "),
        (None, None) => "Workspace Git repository URL: ".to_owned(),
    };
    loop {
        let entered = prompt(&label)?;
        let repo = if entered.is_empty() {
            current.unwrap_or_default().to_owned()
        } else {
            entered
        };
        if let Some(kind) = repository_type(&repo) {
            if required.is_none_or(|required| kind == required) {
                return Ok((repo, kind));
            }
        }
        eprintln!(
            "Enter a repository URL matching the selected method (git@host:owner/repo.git, ssh://git@host/owner/repo.git, or https://host/owner/repo.git)."
        );
    }
}

fn repository_type(repo: &str) -> Option<Authentication> {
    if repo
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '\\')
    {
        return None;
    }
    if repo.starts_with("git@") {
        let (host, path) = repo.split_once(':')?;
        if path.trim_matches('/').is_empty() {
            return None;
        }
        let url = Url::parse(&format!("ssh://{host}/")).ok()?;
        return (url.username() == "git"
            && url.host_str().is_some()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none())
        .then_some(Authentication::Ssh);
    }
    let url = Url::parse(repo).ok()?;
    if url.host_str().is_none()
        || url.path().trim_matches('/').is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    match url.scheme() {
        "https" if repo.starts_with("https://") && url.username().is_empty() => {
            Some(Authentication::Https)
        }
        "ssh" if repo.starts_with("ssh://") => Some(Authentication::Ssh),
        _ => None,
    }
}

fn configure_ssh() -> Result<AuthConfig, String> {
    let ssh = dirs::home_dir()
        .ok_or("cannot find the home directory")?
        .join(".ssh");
    loop {
        for name in ["id_ed25519", "id_rsa", "id_ecdsa"] {
            let public_key = ssh.join(format!("{name}.pub"));
            let contents = match fs::read_to_string(&public_key) {
                Ok(contents) if !contents.trim().is_empty() => contents,
                Ok(_) => continue,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(format!("cannot read {}: {error}", public_key.display())),
            };
            println!("Copy this public key to your Git host's SSH Keys settings:");
            println!("{}", highlight(contents.trim_end()));
            let confirmation = prompt("Press Enter after adding the key, or type 'cancel': ")?;
            if !confirmation.is_empty() {
                return Err("workspace setup cancelled".into());
            }
            let private_key = ssh.join(name);
            return Ok(AuthConfig {
                ssh_key_path: private_key.is_file().then_some(private_key),
                ..Default::default()
            });
        }
        println!("No default SSH public key found in {}.", ssh.display());
        println!(
            "In another terminal, run ssh-keygen -t ed25519 and accept the default file location."
        );
        if !prompt("Press Enter after generating the key, or type 'cancel': ")?.is_empty() {
            return Err("workspace setup cancelled".into());
        }
    }
}

fn configure_https(current: Option<&AuthConfig>) -> Result<AuthConfig, String> {
    let current_username = current.and_then(|auth| auth.username.as_deref());
    let username = loop {
        let label = match current_username {
            Some(username) => format!("Git username [{username}]: "),
            None => "Git username: ".to_owned(),
        };
        let username = prompt(&label)?;
        if !username.is_empty() {
            break username;
        }
        if let Some(username) = current_username {
            break username.to_owned();
        }
        eprintln!("A Git username is required.");
    };
    let previous_token = current
        .filter(|_| current_username == Some(username.as_str()))
        .and_then(|auth| auth.token.as_deref());
    let token = loop {
        let label = if previous_token.is_some() {
            "Git password or personal access token (blank to keep): "
        } else {
            "Git password or personal access token: "
        };
        let token = rpassword::prompt_password(label)
            .map_err(|error| format!("cannot read Git password or token: {error}"))?;
        if !token.is_empty() {
            break token;
        }
        if let Some(token) = previous_token {
            break token.to_owned();
        }
        eprintln!("A Git password or personal access token is required.");
    };
    Ok(AuthConfig {
        username: Some(username),
        token: Some(token),
        ..Default::default()
    })
}

pub fn prompt(label: &str) -> Result<String, String> {
    print!("{label}");
    io::stdout().flush().map_err(|error| error.to_string())?;
    let mut input = String::new();
    let count = io::stdin()
        .read_line(&mut input)
        .map_err(|error| error.to_string())?;
    if count == 0 {
        return Err("input ended before the prompt was answered".into());
    }
    Ok(input.trim().to_owned())
}

fn highlight(text: &str) -> String {
    if io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none() {
        format!("\x1b[1;96m{text}\x1b[0m")
    } else {
        text.to_owned()
    }
}
