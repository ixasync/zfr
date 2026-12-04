use super::store::Record;
use crate::types::Tool;

// Analyze a bounded prefix (see builder) without executing or importing the script.
pub fn extract(tool: &Tool, entrypoint: String, hash: String, prefix: &[u8]) -> Record {
    let text = if prefix.contains(&0) {
        "".into()
    } else {
        String::from_utf8_lossy(prefix)
    };
    let mut description = String::new();
    let mut comments = Vec::new();
    let mut tags = Vec::new();
    let mut usage = String::new();
    let mut commands = Vec::new();
    let mut header = true;
    let mut block_end = None;
    for line in text.lines().take(2048) {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with("#!") {
            continue;
        }
        if header {
            let comment;
            if let Some(end) = block_end {
                let (body, closed) = line
                    .split_once(end)
                    .map_or((line, false), |(body, _)| (body, true));
                if closed {
                    block_end = None;
                }
                comment = Some(body);
            } else if let Some((start, end)) = [("<#", "#>"), ("\"\"\"", "\"\"\""), ("'''", "'''")]
                .into_iter()
                .find(|(start, _)| line.starts_with(start))
            {
                let rest = &line[start.len()..];
                comment = Some(if let Some((body, _)) = rest.split_once(end) {
                    body
                } else {
                    block_end = Some(end);
                    rest
                });
            } else {
                comment = line
                    .strip_prefix('#')
                    .or_else(|| line.strip_prefix("::"))
                    .or_else(|| {
                        let (head, body) = line.split_once(char::is_whitespace)?;
                        head.trim_start_matches('@')
                            .eq_ignore_ascii_case("rem")
                            .then_some(body)
                    });
            }
            if let Some(comment) = comment {
                let comment = comment.trim();
                let field = comment.trim_start_matches('@');
                let (key, value) = field
                    .split_once([':', '：', ' ', '\t'])
                    .unwrap_or((field, ""));
                let value = value.trim_start_matches([':', '：', ' ', '\t']).trim();
                match key.to_ascii_lowercase().as_str() {
                    "desc" | "description" | "功能" | "描述" if !value.is_empty() => {
                        description = clean(value, 320)
                    }
                    "usage" | "用法" => usage = clean(value, 220),
                    "tags" | "tag" | "标签" => {
                        for tag in
                            value.split(|c: char| c.is_whitespace() || ",，、;；".contains(c))
                        {
                            push_term(&mut tags, tag, 24);
                        }
                    }
                    _ if !comment.is_empty()
                        && comments.len() < 4
                        && !comment.starts_with(['@', '.']) =>
                    {
                        comments.push(clean(comment, 160));
                    }
                    _ => {}
                }
                continue;
            }
            header = false;
        }
        if commands.len() < 24 {
            extract_commands(line, &mut commands);
        }
    }
    if description.is_empty() {
        description = clean(&comments.join(" "), 320);
    }
    if description.is_empty() {
        description = if commands.is_empty() {
            tool.id()
        } else {
            format!("{} ({})", tool.action, commands.join(", "))
        };
    }
    if tags.is_empty() {
        push_term(&mut tags, &tool.action, 24);
        push_term(&mut tags, &tool.category, 24);
    }
    let canonical = format!("zfr {} {}", tool.category, tool.action);
    let args = usage.split_whitespace().collect::<Vec<_>>();
    let tail = match args.as_slice() {
        ["zfr", category, action, rest @ ..]
            if *category == tool.category && *action == tool.action =>
        {
            rest
        }
        [first, rest @ ..]
            if [".sh", ".py", ".ps1", ".bat"]
                .iter()
                .any(|ext| first.ends_with(ext))
                || *first == tool.action =>
        {
            rest
        }
        [first, ..] if first.starts_with(['[', '<', '-']) => args.as_slice(),
        _ => &[],
    };
    let usage = if tail.is_empty() {
        canonical
    } else {
        format!("{canonical} {}", tail.join(" "))
    };
    Record {
        id: tool.id(),
        name: tool.action.clone(),
        category: tool.category.clone(),
        description,
        tags,
        usage,
        entrypoint,
        file_hash: hash,
        extracted_commands: commands,
        embedding: Vec::new(),
    }
}

fn clean(text: &str, limit: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(limit)
        .collect()
}

fn push_term(terms: &mut Vec<String>, term: &str, limit: usize) {
    let term = clean(term.trim(), 64).to_lowercase();
    if !term.is_empty() && terms.len() < limit && !terms.contains(&term) {
        terms.push(term);
    }
}

fn extract_commands(line: &str, commands: &mut Vec<String>) {
    if line.starts_with(['#', ':']) {
        return;
    }
    if let Some(module) = line
        .strip_prefix("import ")
        .or_else(|| line.strip_prefix("from "))
    {
        for name in module.split(" import ").next().unwrap_or("").split(',') {
            if let Some(name) = name.split_whitespace().next() {
                push_term(commands, name, 24);
            }
        }
        return;
    }
    for segment in line.split(['|', ';', '&']) {
        let mut words = segment
            .split_whitespace()
            .map(|w| w.trim_start_matches('@'));
        let Some(word) = words.find(|w| {
            !matches!(
                *w,
                "if" | "then" | "do" | "sudo" | "exec" | "command" | "env"
            ) && !w.contains('=')
        }) else {
            continue;
        };
        let word = word.rsplit('/').next().unwrap_or(word);
        if matches!(
            word,
            "echo"
                | "printf"
                | "set"
                | "fi"
                | "done"
                | "esac"
                | "else"
                | "for"
                | "while"
                | "exit"
                | "return"
        ) || !word.starts_with(|c: char| c.is_ascii_alphabetic())
            || !word
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        {
            continue;
        }
        push_term(commands, word, 24);
    }
}

pub fn summary(tool: &Record) -> String {
    format!(
        "分类: {} | 工具: {} | 功能: {} | 标签: {} | 核心命令特征: {}",
        tool.category,
        tool.name,
        tool.description,
        tool.tags.join(", "),
        tool.extracted_commands.join(", ")
    )
}
