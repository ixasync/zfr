use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use anyhow::{Context, Result, ensure};

use super::{
    builder, card,
    engine::Engine,
    rules,
    store::{Index, Record},
};
use crate::{config::Config, types::Tool};

pub fn recommend(config: &Config, tools: &[Tool], query: &str) -> Result<()> {
    let query = query.trim();
    let normalized = query.to_lowercase();
    ensure!(
        normalized.chars().any(char::is_alphanumeric),
        "enter a search query"
    );
    if let Some(tool) = rules::named(tools, &normalized) {
        let entry = tool
            .entrypoint
            .as_deref()
            .with_context(|| format!("{} has no entry point for this platform", tool.command()))?;
        rules::show(&builder::read_card(config, tool, entry)?);
        return Ok(());
    }
    if is_non_action_query(&normalized) {
        show(std::iter::empty(), query, false);
        return Ok(());
    }

    let records = load_records(config, tools)?;
    if records.is_empty() {
        show(std::iter::empty(), query, false);
        return Ok(());
    }
    let selected = crate::progress::report(
        "Searching tools",
        crate::progress::Activity::Thinking,
        || {
            select_with_route(&normalized, &records, |candidates| {
                let ai = config.root.join("ai");
                let mut engine =
                    Engine::load(&ai).context("cannot initialize Qwen for semantic search")?;
                semantic_route(&mut engine, query, candidates)
            })
        },
    )?;
    show(selected.into_iter(), query, true);
    Ok(())
}

fn is_non_action_query(query: &str) -> bool {
    let query = query.trim_matches(|ch: char| !ch.is_alphanumeric()).trim();
    matches!(
        query,
        "你好" | "您好" | "我是谁" | "测试" | "hello" | "hi" | "who am i" | "test"
    )
}

fn select_with_route<'a>(
    query: &str,
    records: &'a [Record],
    route: impl FnOnce(&[&'a Record]) -> Result<Option<&'a Record>>,
) -> Result<Option<&'a Record>> {
    let mut candidates: Vec<&Record> = lexical_matches(query, records)
        .into_iter()
        .map(|(_, record)| record)
        .collect();
    let mut seen: HashSet<&str> = candidates.iter().map(|record| record.id.as_str()).collect();
    candidates.extend(records.iter().filter(|record| seen.insert(&record.id)));
    route(&candidates)
}

fn load_records(config: &Config, tools: &[Tool]) -> Result<Vec<Record>> {
    let workspace = config.workspace();
    let ai = config.root.join("ai");
    let index = Index::read(&ai).unwrap_or_else(|error| {
        eprintln!("Could not read the search index: {error:#}");
        None
    });
    let current = index
        .as_ref()
        .map(|index| {
            builder::workspace_commit(&workspace).map(|commit| index.last_git_commit == commit)
        })
        .transpose()?
        .unwrap_or(false);
    let mut cached: HashMap<_, _> = index
        .into_iter()
        .flat_map(|index| index.tools)
        .map(|record| (record.id.clone(), record))
        .collect();
    tools
        .iter()
        .filter_map(|tool| tool.entrypoint.as_deref().map(|entry| (tool, entry)))
        .map(|(tool, entry)| {
            let Some(record) = cached
                .remove(&tool.id())
                .filter(|record| Path::new(&record.entrypoint) == entry)
            else {
                return builder::read_card(config, tool, entry);
            };
            if current {
                return Ok(record);
            }
            let (hash, prefix) = builder::snapshot(&workspace.join(entry))?;
            if hash == record.file_hash {
                Ok(record)
            } else {
                Ok(card::extract(tool, record.entrypoint, hash, &prefix))
            }
        })
        .collect()
}

fn lexical_matches<'a>(query: &str, records: &'a [Record]) -> Vec<(u8, &'a Record)> {
    let terms: Vec<_> = query
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .flat_map(|part| {
            let chars: Vec<_> = part.chars().collect();
            chars
                .chunk_by(|a, b| a.is_ascii() == b.is_ascii())
                .map(|run| run.iter().collect::<String>())
                .collect::<Vec<_>>()
        })
        .collect();
    let compact: String = query.chars().filter(|ch| !ch.is_whitespace()).collect();
    let pinyin = (compact.len() >= 2 && compact.bytes().all(|b| b.is_ascii_alphabetic()))
        .then_some(compact.as_str());
    let mut matches: Vec<_> = records
        .iter()
        .filter_map(|record| {
            lexical_score(query, &terms, pinyin, record).map(|score| (score, record))
        })
        .collect();
    if matches.iter().any(|(score, _)| *score == 4) {
        matches.retain(|(score, _)| *score == 4);
    }
    matches.sort_by(|(a, left), (b, right)| b.cmp(a).then_with(|| left.id.cmp(&right.id)));
    matches
}

fn lexical_score(
    query: &str,
    terms: &[String],
    pinyin: Option<&str>,
    record: &Record,
) -> Option<u8> {
    if contains_term(&record.id.to_lowercase(), query)
        || record.assets.as_ref().is_some_and(|assets| {
            [&assets.zh, &assets.en].into_iter().any(|asset| {
                contains_term(&asset.purpose.to_lowercase(), query)
                    || asset.keywords.iter().any(|word| contains_term(word, query))
            })
        })
    {
        return Some(4);
    }
    let fields = match &record.assets {
        Some(assets) => {
            let mut text = record.id.clone();
            for asset in [&assets.zh, &assets.en] {
                for value in [&asset.summary, &asset.purpose, &asset.effects, &asset.help] {
                    text.push(' ');
                    text.push_str(value);
                }
                for keyword in &asset.keywords {
                    text.push(' ');
                    text.push_str(keyword);
                }
                for parameter in &asset.parameters {
                    for value in [&parameter.name, &parameter.meaning, &parameter.effect] {
                        text.push(' ');
                        text.push_str(value);
                    }
                }
            }
            text.to_lowercase()
        }
        None => card::search_text(record),
    };
    if contains_term(&fields, query) {
        return Some(3);
    }
    let category = record.category.to_lowercase();
    let specific: Vec<_> = terms
        .iter()
        .filter(|part| {
            part.as_str() != category
                && (terms.len() == 1
                    || !matches!(
                        part.as_str(),
                        "参数" | "參數" | "选项" | "選項" | "flag" | "parameter" | "option"
                    ))
        })
        .collect();
    if !specific.is_empty() && specific.iter().all(|term| contains_term(&fields, term)) {
        return Some(2);
    }
    if pinyin.is_some_and(|query| {
        record.pinyin.full.contains(query) || record.pinyin.initials.contains(query)
    }) {
        return Some(1);
    }
    None
}

fn contains_term(text: &str, term: &str) -> bool {
    if !term.is_ascii() {
        return text.contains(term);
    }
    text.match_indices(term).any(|(start, _)| {
        let before = text.as_bytes()[..start].last();
        let after = text.as_bytes().get(start + term.len());
        !before.is_some_and(u8::is_ascii_alphanumeric)
            && !after.is_some_and(u8::is_ascii_alphanumeric)
    })
}

fn semantic_route<'a>(
    engine: &mut Engine,
    query: &str,
    records: &[&'a Record],
) -> Result<Option<&'a Record>> {
    use std::fmt::Write;

    let chinese = query.chars().any(card::is_han);
    let query: String = query.chars().take(256).collect();
    let mut candidates = records.to_vec();
    loop {
        let mut winners = Vec::new();
        for batch in candidates.chunks(Engine::ROUTE_BATCH) {
            let mut choices = String::new();
            for (label, record) in ('A'..).zip(batch) {
                writeln!(
                    choices,
                    "{label}. {}",
                    serde_json::to_string(&(&record.id, route_detail(record, chinese)))?
                )?;
            }
            if let Some(index) = engine.route(&query, &choices, batch.len())? {
                winners.push(batch[index]);
            }
        }
        if winners.len() <= 1 || candidates.len() <= Engine::ROUTE_BATCH {
            let Some(selected) = winners.first().copied() else {
                return Ok(None);
            };
            return Ok(engine
                .supports(&query, &route_detail(selected, chinese))?
                .then_some(selected));
        }
        candidates = winners;
    }
}

fn route_detail(record: &Record, chinese: bool) -> String {
    let detail = match &record.assets {
        Some(assets) if chinese => &assets.zh,
        Some(assets) => &assets.en,
        None => return record.description.clone(),
    };
    format!(
        "{}; parameters: {}; effect: {}; purpose: {}",
        detail.summary,
        detail
            .parameters
            .iter()
            .map(|parameter| format!("{}: {}", parameter.name, parameter.effect))
            .collect::<Vec<_>>()
            .join(", "),
        detail.effects,
        detail.purpose,
    )
    .chars()
    .take(if chinese { 220 } else { 260 })
    .collect()
}

fn description(record: &Record, chinese: bool) -> &str {
    match &record.assets {
        Some(assets) if chinese => &assets.zh.summary,
        Some(assets) => &assets.en.summary,
        None => &record.description,
    }
}

fn show<'a>(records: impl Iterator<Item = &'a Record>, query: &str, details: bool) {
    let chinese = query.chars().any(card::is_han);
    let mut records = records.peekable();
    if records.peek().is_none() {
        println!(
            "No matching tool available on this platform for: {query}\nRun `zfr list` to browse available commands."
        );
    }
    for (index, record) in records.enumerate() {
        println!(
            "{}. {}  {}\n   {}",
            index + 1,
            record.command(),
            description(record, chinese),
            record.display_usage()
        );
        if details && let Some(assets) = &record.assets {
            let asset = if chinese { &assets.zh } else { &assets.en };
            if !asset.effects.is_empty() {
                println!("   {}", asset.effects);
            }
            for parameter in &asset.parameters {
                println!("   {}  {}", parameter.name, parameter.meaning);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::store::BilingualAssets;

    #[test]
    fn bilingual_card_matches_literals_and_leaves_paraphrases_to_the_model() -> Result<()> {
        let tool = Tool {
            category: "git".into(),
            action: "identity".into(),
            entrypoint: None,
        };
        let mut record = card::extract(&tool, "git/identity/run.py".into(), String::new(), b"");
        card::set_assets(
            &mut record,
            BilingualAssets::parse(
                r#"{
            "zh":{"summary":"设置 Git 作者和邮箱","purpose":"修改提交身份","effects":"更新最近的提交","parameters":[{"name":"--author","meaning":"作者信息","effect":"改变提交作者"}],"help":"指定作者信息","keywords":["作者","提交身份"]},
            "en":{"summary":"Configure the Git commit author and email","purpose":"Edit commit identity","effects":"Updates the latest commit","parameters":[{"name":"--author","meaning":"Author identity","effect":"Changes the commit author"}],"help":"Specify an author","keywords":["author","git identity"]}
        }"#,
            )?,
        );
        for query in [
            "作者",
            "author 参数",
            "git设置作者",
            "commit author",
            "改变提交作者",
            "Changes the commit author",
            "zuozhe",
        ] {
            assert!(
                !lexical_matches(query, std::slice::from_ref(&record)).is_empty(),
                "{query}"
            );
        }
        for query in ["我想改一下提交记录里的名字", "authoring", "git backup"] {
            assert!(
                lexical_matches(query, std::slice::from_ref(&record)).is_empty(),
                "{query}"
            );
        }
        assert!(lexical_matches("proxy", std::slice::from_ref(&record)).is_empty());
        assert_eq!(
            lexical_matches("提交身份", std::slice::from_ref(&record))[0].0,
            4
        );
        Ok(())
    }

    #[test]
    fn description_hit_requires_route_acceptance() -> Result<()> {
        let tool = Tool {
            category: "git".into(),
            action: "author".into(),
            entrypoint: None,
        };
        let mut record = card::extract(&tool, "git/author/run.py".into(), String::new(), b"");
        record.description = "Change the Git commit author".into();
        assert!(
            !lexical_matches(
                "change the git commit author",
                std::slice::from_ref(&record)
            )
            .is_empty()
        );
        let selected = select_with_route(
            "change the git commit author",
            std::slice::from_ref(&record),
            |candidates| {
                assert_eq!(candidates.len(), 1);
                assert_eq!(candidates[0].id, record.id);
                Ok(None)
            },
        )?;
        assert!(selected.is_none());
        Ok(())
    }
}
