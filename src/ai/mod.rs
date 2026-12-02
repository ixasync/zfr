use crate::types::Tool;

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
