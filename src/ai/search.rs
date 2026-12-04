use std::collections::HashSet;

use anyhow::{Result, ensure};
use pinyin::ToPinyin;

use super::{
    builder,
    engine::{Engine, Offline, cosine},
    rules,
    store::{Index, Record},
};
use crate::{config::Config, types::Tool};

pub fn recommend(config: &Config, tools: &[Tool], query: &str) -> Result<()> {
    let query = query.trim();
    ensure!(!query.is_empty(), "enter a search query");
    let ai = config.root.join("ai");
    let normalized = query.to_lowercase();
    if let Some(tool) = rules::named(tools, &normalized) {
        let entry = tool
            .entrypoint
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("{} has no entry point for this platform", tool.id()))?;
        rules::show(&builder::read_card(config, tool, entry)?);
        return Ok(());
    }
    let scope = tools
        .iter()
        .map(|tool| tool.category.as_str())
        .filter(|category| rules::category_term(&normalized, category).is_some())
        .max_by_key(|category| category.len());
    let eligible = tools
        .iter()
        .filter(|tool| scope.is_none_or(|category| tool.category == category));
    let visible: HashSet<_> = eligible
        .clone()
        .filter_map(|t| t.entrypoint.as_deref())
        .collect();
    if let Some(category) = scope {
        ensure!(
            !visible.is_empty(),
            "no tools in {category} have an entry point for this platform"
        );
    }
    let current_index = || -> Result<Option<Index>> {
        Ok(Index::read(&ai)?.filter(|index| covers_entries(index, &visible)))
    };
    let previous = current_index()?;
    if let Some(index) = &previous {
        if let Some(hit) = rules::unique(index.tools.iter().filter(|r| {
            visible.contains(std::path::Path::new(&r.entrypoint)) && rules::keyword(r, &normalized)
        })) {
            rules::show(hit);
            return Ok(());
        }
    } else {
        // A category-prefixed query only needs headers from that category.
        let mut found = None;
        for tool in eligible.clone().filter(|_| scope.is_some()) {
            let Some(entry) = &tool.entrypoint else {
                continue;
            };
            let card = builder::read_card(config, tool, entry)?;
            if rules::keyword(&card, &normalized) {
                if found.is_some() {
                    found = None;
                    break;
                }
                found = Some(card);
            }
        }
        if let Some(hit) = found {
            rules::show(&hit);
            return Ok(());
        }
    }
    let mut engine = None;
    let index = match previous {
        Some(index) => Ok(index),
        None => {
            let _lock = config.lock().map_err(anyhow::Error::msg)?;
            match current_index()? {
                Some(index) => Ok(index),
                None => builder::build(config, false, &mut engine),
            }
        }
    };
    let (records, vector) = match index {
        Ok(index) if index.tools.is_empty() => (index.tools, None),
        Ok(index) => {
            let inference = match engine {
                Some(mut engine) => engine.query(query),
                None => Engine::load(&ai).and_then(|mut e| e.query(query)),
            };
            let vector = match inference {
                Ok(v) => Some(v),
                Err(e) if e.is::<Offline>() => {
                    offline_notice();
                    None
                }
                Err(e) => return Err(e),
            };
            (index.tools, vector)
        }
        Err(e) if e.is::<Offline>() => {
            offline_notice();
            (builder::offline_cards(config, tools)?, None)
        }
        Err(e) => return Err(e),
    };
    let units = query_units(&normalized);
    let mut results = Vec::new();
    for record in &records {
        if !visible.contains(std::path::Path::new(&record.entrypoint)) {
            continue;
        }
        let similarity = vector.as_ref().map(|v| cosine(v, &record.embedding));
        if let Some(score) = hybrid_score(&normalized, &units, &search_text(record), similarity) {
            results.push((score, record));
        }
    }
    results.sort_by(|(a, x), (b, y)| b.total_cmp(a).then_with(|| x.id.cmp(&y.id)));
    ensure!(!results.is_empty(), "no tool matches: {query}");
    for (i, (score, tool)) in results.iter().take(5).enumerate() {
        println!(
            "{}. {:5.1}%  {}  {}\n            {}",
            i + 1,
            score.clamp(0., 1.) * 100.,
            tool.id,
            tool.description,
            tool.usage
        );
    }
    Ok(())
}

fn covers_entries(index: &Index, visible: &HashSet<&std::path::Path>) -> bool {
    let indexed: HashSet<_> = index
        .tools
        .iter()
        .map(|record| std::path::Path::new(&record.entrypoint))
        .collect();
    visible.is_subset(&indexed)
}

fn offline_notice() {
    eprintln!("Semantic search is unavailable. Using local keyword and pinyin search.");
}

const SYNONYMS: &[&[&str]] = &[
    &[
        "swap",
        "交换空间",
        "交换分区",
        "虚拟内存",
        "内存不足",
        "oom",
        "mkswap",
        "swapon",
    ],
    &["disk", "磁盘", "硬盘", "磁盘空间", "disk space"],
    &["network", "网络", "联网"],
    &["backup", "备份", "back up"],
    &["compress", "压缩", "打包", "archive"],
    &["process", "进程", "进程列表"],
];

fn search_text(tool: &Record) -> String {
    format!(
        "{} {} {} {} {}",
        tool.id,
        tool.description,
        tool.tags.join(" "),
        tool.extracted_commands.join(" "),
        tool.body_excerpt
    )
    .to_lowercase()
}

fn phrase_score(query: &str, text: &str) -> f32 {
    if text.contains(query) {
        return 1.;
    }
    let mut score = 0.0_f32;
    if SYNONYMS.iter().any(|group| {
        group.iter().any(|term| query.contains(term))
            && group.iter().any(|term| text.contains(term))
    }) {
        score = 0.9;
    }
    let compact: String = query.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() >= 2 && compact.bytes().all(|b| b.is_ascii_alphabetic()) {
        let mut full = String::new();
        let mut initials = String::new();
        for ch in text.chars() {
            if let Some(syllable) = ch.to_pinyin() {
                full.push_str(syllable.plain());
                initials.push(syllable.plain().as_bytes()[0] as char);
            } else {
                full.push(' ');
                initials.push(' ');
            }
        }
        if full.contains(&compact) {
            return 0.95;
        }
        if initials.contains(&compact) {
            score = score.max(0.8);
        }
    }
    score
}

fn query_units(query: &str) -> Vec<String> {
    let mut units = Vec::new();
    for word in query.split(|ch: char| !ch.is_alphanumeric()) {
        let chars: Vec<_> = word.chars().collect();
        for run in chars.chunk_by(|a, b| a.is_ascii() == b.is_ascii()) {
            if run[0].is_ascii() || run.len() == 1 {
                units.push(run.iter().collect());
            } else {
                units.extend(run.windows(2).map(|pair| pair.iter().collect::<String>()));
            }
        }
    }
    units
}

fn hybrid_score(query: &str, units: &[String], text: &str, similarity: Option<f32>) -> Option<f32> {
    let hits = units
        .iter()
        .filter(|unit| text.contains(unit.as_str()))
        .count();
    let coverage = hits as f32 / units.len().max(1) as f32;
    let keyword = phrase_score(query, text).max(0.75 * coverage);
    let base = match similarity {
        Some(cosine) => 0.65 * cosine + 0.35 * keyword,
        None if keyword > 0. => keyword,
        None => return None,
    };
    let ascii_terms = units.iter().filter(|unit| unit.is_ascii());
    let count = ascii_terms.clone().count();
    if count > 0 && count < units.len() {
        let hits = ascii_terms
            .filter(|term| {
                text.split(|ch: char| !ch.is_ascii_alphanumeric())
                    .any(|word| word == term.as_str())
            })
            .count();
        let literal = hits as f32 / count as f32;
        // With one ASCII query term, even the weakest whole-word hit outranks a miss.
        return Some(0.55 * literal + 0.45 * base.max(0.));
    }
    Some(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_query_prioritizes_a_whole_ascii_term() {
        let query = "git设置作者";
        let units = query_units(query);
        assert_eq!(units, ["git", "设置", "置作", "作者"]);
        for (low, high) in [(Some(-1.), Some(1.)), (None, None)] {
            let matched = hybrid_score(query, &units, "git-author", low);
            let incidental = hybrid_score(query, &units, "test/showme digital 设置作者", high);
            assert!(matches!((matched, incidental), (Some(a), Some(b)) if a > b));
        }
        assert_eq!(hybrid_score(query, &units, "test/showme", None), None);
    }
}
