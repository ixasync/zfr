pub(crate) mod builder;
mod card;
mod engine;
mod rules;
mod search;
mod store;

pub use search::recommend;

pub fn configure_threads_early() -> anyhow::Result<()> {
    let root = crate::config::Config::root_path().map_err(anyhow::Error::msg)?;
    engine::configure_threads(&root.join("ai")).map(|_| ())
}
