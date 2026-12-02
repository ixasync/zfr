mod store;

use crate::{config::Config, types::Tool};

pub fn scan(config: &Config) -> Result<Vec<Tool>, String> {
    store::scan(config)
}

pub fn search<'a>(tools: &'a [Tool], query: &str) -> Vec<&'a Tool> {
    let query = query.to_lowercase();
    tools
        .iter()
        .filter(|tool| {
            format!("{} {} {}", tool.category, tool.action, tool.description)
                .to_lowercase()
                .contains(&query)
        })
        .collect()
}
