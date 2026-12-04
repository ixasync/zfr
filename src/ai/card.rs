use std::collections::HashSet;

use pinyin::ToPinyin;

use super::store::{BilingualAssets, Pinyin, Record};
use crate::types::Tool;

// Analyze a bounded prefix (see builder) without executing or importing the script.
pub fn extract(tool: &Tool, entrypoint: String, hash: String, prefix: &[u8]) -> Record {
    let text = source_text(prefix);
    let mut description = String::new();
    let mut comments = Vec::new();
    let mut body_comments = Vec::new();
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
                comment = line_comment(line);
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
        if body_comments.len() < 4
            && let Some(comment) = line_comment(line)
                .map(str::trim)
                .filter(|line| !line.is_empty())
        {
            body_comments.push(clean(comment, 160));
        }
        if commands.len() < 24 {
            extract_commands(line, &mut commands);
        }
    }
    let has_explicit_description = !description.is_empty();
    if !has_explicit_description {
        description = clean(&comments.join(" "), 320);
    }
    let body_excerpt = if description.chars().any(is_han) {
        String::new()
    } else {
        body_excerpt(&text)
    };
    comments.extend(body_comments);
    if has_explicit_description {
        comments.insert(0, description.clone());
    }
    let comments = clean(&comments.join(" "), 320);
    if description.is_empty() {
        description = if commands.is_empty() {
            tool.command()
        } else {
            format!("{} ({})", tool.action, commands.join(", "))
        };
    }
    if tags.is_empty() {
        push_term(&mut tags, &tool.action, 24);
        push_term(&mut tags, &tool.category, 24);
    }
    let canonical = format!("zfr {}", tool.command());
    let args = usage.split_whitespace().collect::<Vec<_>>();
    let tail = match args.as_slice() {
        ["zfr", category, action, rest @ ..]
            if *category == tool.category && *action == tool.action =>
        {
            rest
        }
        ["zfr", command, rest @ ..] if *command == tool.command() => rest,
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
    let mut record = Record {
        id: tool.id(),
        name: tool.action.clone(),
        category: tool.category.clone(),
        description,
        body_excerpt,
        tags,
        usage,
        entrypoint,
        file_hash: hash,
        extracted_commands: commands,
        comments,
        keywords: Vec::new(),
        pinyin: Pinyin::default(),
        assets: None,
    };
    let text = search_text(&record);
    let mut seen = HashSet::new();
    record.keywords = terms(&text)
        .into_iter()
        .filter(|term| seen.insert(term.clone()))
        .take(128)
        .collect();
    record.pinyin = pinyin(&text);
    record
}

pub(super) fn source_text(bytes: &[u8]) -> std::borrow::Cow<'_, str> {
    if let Some((bom, body)) = bytes.split_at_checked(2)
        && (bom == [0xff, 0xfe] || bom == [0xfe, 0xff])
    {
        let units: Vec<_> = body
            .chunks_exact(2)
            .map(|pair| {
                let word = [pair[0], pair[1]];
                if bom[0] == 0xff {
                    u16::from_le_bytes(word)
                } else {
                    u16::from_be_bytes(word)
                }
            })
            .collect();
        return String::from_utf16_lossy(&units).into();
    }
    if bytes.contains(&0) {
        return "".into();
    }
    String::from_utf8_lossy(bytes)
}

pub(super) fn set_assets(record: &mut Record, assets: BilingualAssets) {
    let generated = pinyin(&format!(
        "{} {}",
        assets.zh.summary,
        assets.zh.keywords.join(" ")
    ));
    record.pinyin.full.push(' ');
    record.pinyin.full.push_str(&generated.full);
    record.pinyin.initials.push(' ');
    record.pinyin.initials.push_str(&generated.initials);
    // Keep the original spellings as well as the generated bilingual search terms.
    record.assets = Some(assets);
}

fn line_comment(line: &str) -> Option<&str> {
    line.strip_prefix('#')
        .or_else(|| line.strip_prefix("::"))
        .or_else(|| {
            let (head, body) = line.split_once(char::is_whitespace)?;
            head.trim_start_matches('@')
                .eq_ignore_ascii_case("rem")
                .then_some(body)
        })
}

pub fn search_text(tool: &Record) -> String {
    format!(
        "{} {} {} {} {} {}",
        tool.id,
        tool.description,
        tool.tags.join(" "),
        tool.extracted_commands.join(" "),
        tool.body_excerpt,
        tool.comments,
    )
    .to_lowercase()
}

pub fn terms(text: &str) -> Vec<String> {
    let mut terms = Vec::new();
    for word in text.split(|ch: char| !ch.is_alphanumeric()) {
        let chars: Vec<_> = word.chars().collect();
        for run in chars.chunk_by(|a, b| a.is_ascii() == b.is_ascii()) {
            if run[0].is_ascii() || run.len() == 1 {
                terms.push(run.iter().collect());
            } else {
                terms.extend(run.windows(2).map(|pair| pair.iter().collect::<String>()));
            }
        }
    }
    terms
}

fn pinyin(text: &str) -> Pinyin {
    let mut result = Pinyin::default();
    for ch in text.chars() {
        if let Some(syllable) = ch.to_pinyin() {
            let syllable = syllable.plain();
            result.full.push_str(syllable);
            result.initials.extend(syllable.chars().take(1));
        } else if !result.full.is_empty() && !result.full.ends_with(' ') {
            result.full.push(' ');
            result.initials.push(' ');
        }
    }
    if result.full.ends_with(' ') {
        result.full.pop();
        result.initials.pop();
    }
    result
}

pub(super) fn is_han(ch: char) -> bool {
    matches!(ch, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{20000}'..='\u{2fa1f}' | '\u{30000}'..='\u{323af}')
}

fn body_excerpt(text: &str) -> String {
    let phrases: Vec<_> = text
        .split(['\n', '"', '\'', '`', '#'])
        .map(str::trim)
        .filter(|phrase| phrase.chars().any(is_han))
        .take(4)
        .collect();
    clean(&phrases.join(" "), 320)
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

fn is_code_stop_word(word: &str) -> bool {
    const CODE_STOP_WORDS: &[&str] = &[
        "param",
        "write-output",
        "write-host",
        "echo",
        "printf",
        "export",
        "local",
        "set",
        "return",
        "exit",
        "if",
        "then",
        "else",
        "elif",
        "fi",
        "for",
        "foreach",
        "while",
        "do",
        "done",
        "case",
        "esac",
        "function",
        "def",
    ];
    CODE_STOP_WORDS
        .iter()
        .any(|stop| stop.eq_ignore_ascii_case(word))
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
            if let Some(name) = name
                .split_whitespace()
                .next()
                .filter(|name| !is_code_stop_word(name))
            {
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
            !["if", "then", "do", "sudo", "exec", "command", "env"]
                .iter()
                .any(|prefix| prefix.eq_ignore_ascii_case(w))
                && !w.contains('=')
        }) else {
            continue;
        };
        let word = word.rsplit('/').next().unwrap_or(word);
        if is_code_stop_word(word)
            || !word.starts_with(|c: char| c.is_ascii_alphabetic())
            || !word
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        {
            continue;
        }
        push_term(commands, word, 24);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_metadata_keeps_arguments_with_either_command_spelling() {
        let tool = Tool {
            category: "git".into(),
            action: "author".into(),
            entrypoint: None,
        };
        for usage in ["zfr git author --name NAME", "zfr git-author --name NAME"] {
            let script = format!("# @usage: {usage}\nexit 0\n");
            let record = extract(
                &tool,
                "git/author/run.sh".into(),
                String::new(),
                script.as_bytes(),
            );
            assert_eq!(record.usage, "zfr git-author --name NAME");
        }
    }

    #[test]
    fn extracts_chinese_body_text_with_embedded_command_names() {
        let script = "task_name = \"设置 Git 作者\"\n";
        assert_eq!(body_excerpt(script), "设置 Git 作者");
        assert!(body_excerpt("#!/bin/sh\nexit 0").is_empty());
    }

    #[test]
    fn indexes_header_and_body_comments_with_terms_and_pinyin() {
        let tool = Tool {
            category: "git".into(),
            action: "author".into(),
            entrypoint: None,
        };
        let script = "# @desc 设置作者\nimport subprocess\n# 修改邮箱\n";
        let record = extract(
            &tool,
            "git/author/run.py".into(),
            String::new(),
            script.as_bytes(),
        );
        assert_eq!(record.comments, "设置作者 修改邮箱");
        assert!(record.keywords.iter().any(|term| term == "邮箱"));
        assert_eq!(
            record
                .keywords
                .iter()
                .filter(|term| *term == "设置")
                .count(),
            1
        );
        assert!(record.pinyin.full.contains("shezhi"));
        assert!(record.pinyin.initials.contains("xgyx"));
    }
}
