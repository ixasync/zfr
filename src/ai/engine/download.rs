use std::{
    env, fmt, fs,
    io::{self, IsTerminal, Write},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};

#[derive(Debug)]
pub(crate) struct Offline;

impl fmt::Display for Offline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Could not reach the Hugging Face model source. Check HTTPS_PROXY, HTTP_PROXY, ALL_PROXY, or HF_ENDPOINT.")
    }
}
impl std::error::Error for Offline {}

pub(super) fn sources(source: &str) -> Result<Vec<String>> {
    let endpoint = env::var_os("HF_ENDPOINT")
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .into_string()
                .map_err(|_| anyhow::anyhow!("HF_ENDPOINT must be valid UTF-8"))
        })
        .transpose()?;
    let mut urls = Vec::new();
    if let Some(endpoint) = endpoint {
        urls.push(hub_url(&endpoint, source)?);
    }
    urls.push(hub_url("https://huggingface.co", source)?);
    urls.dedup();
    Ok(urls)
}

fn hub_url(endpoint: &str, source: &str) -> Result<String> {
    let mut url = url::Url::parse(endpoint).context("invalid URL in HF_ENDPOINT")?;
    ensure!(
        matches!(url.scheme(), "https" | "http")
            && url.host().is_some()
            && url.query().is_none()
            && url.fragment().is_none(),
        "HF_ENDPOINT must be an HTTP or HTTPS Hub base URL"
    );
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("HF_ENDPOINT must have a hierarchical path"))?
        .pop_if_empty()
        .extend(source.split('/'));
    Ok(url.into())
}

#[derive(Default)]
pub(super) struct Progress {
    started: bool,
    tty: bool,
    last_label: String,
    last_bucket: Option<u64>,
    last_report: Option<Instant>,
}

impl Progress {
    fn show(&mut self, name: &str, bytes: u64, size: u64) {
        if !self.started {
            self.started = true;
            self.tty = io::stderr().is_terminal();
            if !self.tty {
                eprintln!("Downloading resources for offline search...");
            }
        }
        let pct = (bytes.min(size) * 100 / size) as usize;
        if self.tty {
            let bars = pct / 5;
            let mut out = io::stderr().lock();
            let _ = write!(
                out,
                "\rSetting up offline search  [{}{}] {:3}%  {} ({:.1} MB)\x1b[K",
                "=".repeat(bars),
                " ".repeat(20 - bars),
                pct,
                name,
                size as f64 / 1e6
            );
            let _ = out.flush();
        } else if self.last_label != name
            || self.last_bucket != Some((pct / 5) as u64)
            || self
                .last_report
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(30))
        {
            eprintln!(
                "Downloading {name}: {:.1}/{:.1} MB ({pct}%)",
                bytes as f64 / 1e6,
                size as f64 / 1e6
            );
            self.last_label = name.to_owned();
            self.last_bucket = Some((pct / 5) as u64);
            self.last_report = Some(Instant::now());
        }
    }
}
impl Drop for Progress {
    fn drop(&mut self) {
        if self.started && self.tty {
            eprintln!();
        }
    }
}

pub(super) fn verified(path: &Path, digest: &str) -> Result<bool> {
    Ok(path.try_exists()? && sha256(fs::File::open(path)?)? == digest)
}

pub(super) fn sha256(mut input: impl io::Read) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut input, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn length(path: &Path) -> io::Result<u64> {
    match path.metadata() {
        Ok(m) => Ok(m.len()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e),
    }
}

fn discard(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Serialize callers with assets.lock. Keep a partial across sources and process restarts.
pub(super) fn fetch(
    dest: &Path,
    urls: &[String],
    digest: &str,
    size: u64,
    label: &str,
    progress: &mut Progress,
) -> Result<()> {
    let dir = dest.parent().context("invalid asset destination")?;
    fs::create_dir_all(dir)?;
    let part = dir.join(format!("{digest}.part"));
    if length(&part)? == size && verified(&part, digest)? {
        return publish(&part, dest);
    }
    if length(&part)? >= size {
        discard(&part)?;
    }
    let mut bad_checksum = false;
    for url in urls {
        loop {
            let offset = length(&part)?;
            let (code, http) = transfer(url, &part, size, label, progress)?;
            match code {
                Some(0) => {
                    if length(&part)? == size && verified(&part, digest)? {
                        return publish(&part, dest);
                    }
                    bad_checksum = true;
                    discard(&part)?;
                    if offset > 0 {
                        continue;
                    }
                }
                // A server may ignore Range or reject a now-stale offset.
                Some(33 | 36) if offset > 0 => {
                    discard(&part)?;
                    continue;
                }
                _ if http == "416" && offset > 0 => {
                    discard(&part)?;
                    continue;
                }
                Some(23) => bail!("cannot write to the download cache at {}", dir.display()),
                Some(63) => {
                    bad_checksum = true;
                    discard(&part)?;
                }
                _ => {}
            }
            break;
        }
    }
    if bad_checksum {
        bail!("could not install {label} because it failed the integrity check");
    }
    Err(Offline.into())
}

fn publish(part: &Path, dest: &Path) -> Result<()> {
    fs::OpenOptions::new().write(true).open(part)?.sync_all()?;
    fs::rename(part, dest).with_context(|| format!("cannot install {}", dest.display()))
}

fn transfer(
    url: &str,
    part: &Path,
    size: u64,
    label: &str,
    progress: &mut Progress,
) -> Result<(Option<i32>, String)> {
    let mut cmd = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    // curl handles HTTPS_PROXY/https_proxy, ALL_PROXY and NO_PROXY itself. Also support
    // environments which set just HTTP_PROXY for all their outbound connections.
    let http_proxy = env::var_os("http_proxy")
        .or_else(|| env::var_os("HTTP_PROXY").filter(|_| env::var_os("REQUEST_METHOD").is_none()));
    if let Some(proxy) = http_proxy {
        cmd.env("http_proxy", &proxy);
        if env::var_os("https_proxy")
            .or_else(|| env::var_os("HTTPS_PROXY"))
            .is_none()
        {
            cmd.env("https_proxy", proxy);
        }
    }
    let protocols = if url.starts_with("http://") {
        "=http,https"
    } else {
        "=https"
    };
    let mut child = cmd
        .args([
            "--disable",
            "--silent",
            "--fail",
            "--location",
            "--globoff",
            "--proto",
            protocols,
            "--proto-redir",
            protocols,
            "--connect-timeout",
            "4",
            "--speed-limit",
            "256",
            "--speed-time",
            "12",
            "--max-time",
            "240",
            "--max-filesize",
            &size.to_string(),
            "--continue-at",
            "-",
            "--output",
        ])
        .arg(part)
        .args(["--write-out", "%{http_code}", "--url", url])
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .context("could not start curl to download search resources")?;
    progress.show(label, length(part)?, size);
    while child.try_wait()?.is_none() {
        thread::sleep(Duration::from_millis(150));
        progress.show(label, length(part)?, size);
    }
    let output = child.wait_with_output()?;
    progress.show(label, length(part)?, size);
    Ok((
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).trim().to_owned(),
    ))
}

#[cfg(test)]
#[path = "download/tests.rs"]
mod tests;
