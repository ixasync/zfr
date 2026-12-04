use super::store::Record;
use crate::types::Tool;

pub(super) fn named<'a>(tools: &'a [Tool], query: &str) -> Option<&'a Tool> {
    let mut matches = tools.iter().filter(|tool| {
        let name = tool.action.to_lowercase();
        let category = tool.category.to_lowercase();
        query == name
            || query == format!("{category}/{name}")
            || query == format!("{category} {name}")
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

pub(super) fn show(tool: &Record) {
    println!(
        "Exact match  {}  {}\n             {}",
        tool.command(),
        tool.description,
        tool.display_usage()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_do_not_resolve_as_command_names() {
        let tools = [Tool {
            category: "git".into(),
            action: "author".into(),
            entrypoint: Some("git/author/run.ps1".into()),
        }];
        assert!(named(&tools, "git/author").is_some());
        assert!(named(&tools, "git设置作者").is_none());
    }
}
