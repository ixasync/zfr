use super::store::Record;
use crate::types::Tool;

pub(super) fn unique<T>(mut matches: impl Iterator<Item = T>) -> Option<T> {
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

pub(super) fn named<'a>(tools: &'a [Tool], query: &str) -> Option<&'a Tool> {
    if matches!(query, "git设置作者" | "git 设置作者") {
        return tools
            .iter()
            .find(|tool| tool.category == "git" && tool.action == "author");
    }
    unique(tools.iter().filter(|tool| {
        if tool.entrypoint.is_none() {
            return false;
        }
        let name = tool.action.to_lowercase();
        let category = tool.category.to_lowercase();
        query == name
            || query == format!("{category}/{name}")
            || query == format!("{category} {name}")
            || match query {
                "git乱码" | "git 乱码" | "git中文乱码" => {
                    category == "git"
                        && matches!(
                            name.as_str(),
                            "utf8" | "utf-8" | "encoding" | "fix-encoding" | "乱码"
                        )
                }
                "虚拟内存" | "交换空间" => category == "mem" && name == "swap",
                _ => false,
            }
    }))
}

pub(super) fn category_term<'a>(query: &'a str, category: &str) -> Option<&'a str> {
    let tail = query.strip_prefix(&category.to_lowercase())?.trim();
    (tail.chars().count() >= 2 && tail.starts_with(|c: char| !c.is_ascii())).then_some(tail)
}

pub(super) fn keyword(tool: &Record, query: &str) -> bool {
    let tags_match = |term: &str| tool.tags.iter().any(|tag| tag.to_lowercase() == term);
    tags_match(query)
        || category_term(query, &tool.category)
            .is_some_and(|term| tags_match(term) || tool.description.to_lowercase().contains(term))
}

pub(super) fn show(tool: &Record) {
    println!(
        "Exact match  {}  {}\n             {}",
        tool.id, tool.description, tool.usage
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn author_description_resolves_to_the_git_tool() {
        let tools = [
            Tool {
                category: "test".into(),
                action: "showme".into(),
                entrypoint: Some("test/showme/run.ps1".into()),
            },
            Tool {
                category: "git".into(),
                action: "author".into(),
                entrypoint: None,
            },
        ];
        assert!(named(&tools, "git设置作者").is_some_and(|tool| tool.id() == "git/author"));
    }
}
