use std::collections::HashSet;
use std::fs::TryLockError;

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
    let units = query_units(&normalized);
    ensure!(!units.is_empty(), "enter a search query");
    let visible: HashSet<_> = tools
        .iter()
        .filter_map(|t| t.entrypoint.as_deref())
        .collect();
    ensure!(
        !visible.is_empty(),
        "no tools are available on this platform"
    );
    let previous = Index::read(&ai);
    let mut engine = None;
    let index = match previous {
        Ok(Some(index)) if covers_entries(&index, &visible) => Ok(Some(index)),
        other => {
            let lock = builder::index_lock(config)?;
            match lock.try_lock() {
                Ok(()) => match Index::read(&ai)? {
                    Some(index) if covers_entries(&index, &visible) => Ok(Some(index)),
                    _ => builder::build(config, false, &mut engine).map(Some),
                },
                Err(TryLockError::WouldBlock) => {
                    eprintln!("Indexing is in progress.");
                    Ok(other.ok().flatten())
                }
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
        }
    };
    let (records, vector) = match index {
        Ok(Some(index)) if index.tools.is_empty() => (index.tools, None),
        Ok(Some(index)) => {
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
        Ok(None) => (builder::offline_cards(config, tools)?, None),
        Err(e) if e.is::<Offline>() => {
            offline_notice();
            (builder::offline_cards(config, tools)?, None)
        }
        Err(e) => return Err(e),
    };
    let mut results = Vec::new();
    for record in &records {
        if !visible.contains(std::path::Path::new(&record.entrypoint)) {
            continue;
        }
        let similarity = vector.as_ref().map(|v| cosine(v, &record.embedding));
        if let Some(score) = hybrid_score(
            &normalized,
            &units,
            &search_text(record),
            &record.category.to_lowercase(),
            similarity,
        ) {
            results.push((score, record));
        }
    }
    results.sort_by(|(a, x), (b, y)| b.total_cmp(a).then_with(|| x.id.cmp(&y.id)));
    ensure!(
        !results.is_empty(),
        "no matching tool available on this platform: {query}"
    );
    for (i, (_, tool)) in results.iter().take(5).enumerate() {
        println!(
            "{}. {}  {}\n   {}",
            i + 1,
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
    if contains_term(text, query) {
        return 1.;
    }
    let mut score = 0.0_f32;
    for group in SYNONYMS {
        if group.iter().any(|term| contains_term(text, term)) {
            if group.contains(&query) {
                return 0.9;
            }
            if group.iter().any(|term| contains_term(query, term)) {
                score = 0.45;
            }
        }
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

fn hybrid_score(
    query: &str,
    units: &[String],
    text: &str,
    category: &str,
    similarity: Option<f32>,
) -> Option<f32> {
    // A shared category alone does not describe what the tool should do.
    let specific_terms = units.iter().filter(|unit| unit.as_str() != category);
    let count = specific_terms.clone().count();
    let hits = specific_terms
        .filter(|unit| contains_term(text, unit))
        .count();
    let coverage = hits as f32 / count.max(1) as f32;
    let phrase = phrase_score(query, text);
    let keyword = phrase.max(0.75 * coverage);

    // BGE cosine values are ranking signals. Apply an absolute floor even for a single candidate.
    const SEMANTIC_FLOOR: f32 = 0.80;
    const SUPPORTED_SEMANTIC_FLOOR: f32 = 0.72;
    let lexical_match = phrase >= 0.8 || coverage >= 0.6;
    let semantic_match = similarity.is_some_and(|cosine| {
        cosine >= SEMANTIC_FLOOR || (cosine >= SUPPORTED_SEMANTIC_FLOOR && coverage >= 0.4)
    });
    if !lexical_match && !semantic_match {
        return None;
    }

    let category_match = if units.iter().any(|unit| unit == category) {
        0.05
    } else {
        0.
    };
    Some(match similarity {
        Some(cosine) => 0.7 * cosine + 0.25 * keyword + category_match,
        None => 0.95 * keyword + category_match,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_query_favors_relevant_content_over_a_shared_category() {
        let query = "git设置作者";
        let units = query_units(query);
        assert_eq!(units, ["git", "设置", "置作", "作者"]);
        for similarity in [Some(0.76), None] {
            assert!(
                hybrid_score(query, &units, "git/author 设置作者", "git", similarity).is_some()
            );
            assert_eq!(
                hybrid_score(query, &units, "git/encoding 设置编码", "git", similarity),
                None
            );
        }
        assert!(!contains_term("digital", "git"));
        assert!(contains_term("git设置作者", "git"));
    }

    #[test]
    fn model_can_match_a_paraphrase_and_reject_unrelated_candidates() {
        let query = "磁盘可用容量还剩多少";
        let units = query_units(query);
        assert!(hybrid_score(query, &units, "df 检查存储剩余空间", "system", Some(0.84)).is_some());
        assert_eq!(
            hybrid_score(query, &units, "test/showme", "test", Some(0.79)),
            None
        );
        assert_eq!(
            hybrid_score(query, &units, "test/showme", "test", None),
            None
        );
    }

    #[test]
    fn partial_keyword_matches_need_semantic_support() {
        let query = "git set my commit author";
        let units = query_units(query);
        let text = "git/author configure the author for each commit";
        let score = |cosine| hybrid_score(query, &units, text, "git", cosine);
        assert_eq!(score(None), None);
        assert_eq!(score(Some(0.71)), None);
        assert!(matches!((score(Some(0.79)), score(Some(0.73))), (Some(a), Some(b)) if a > b));
    }
}
