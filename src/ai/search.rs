use std::collections::HashSet;
use std::fs::TryLockError;

use anyhow::{Result, ensure};

use super::{
    builder, card,
    engine::{Engine, Offline, cosine},
    rules,
    store::{Embeddings, Index, Pinyin},
};
use crate::{config::Config, types::Tool};

pub fn recommend(config: &Config, tools: &[Tool], query: &str) -> Result<()> {
    let query = query.trim();
    ensure!(!query.is_empty(), "enter a search query");
    let minimum_similarity = minimum_cosine(query);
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
    let units = card::terms(&normalized);
    ensure!(!units.is_empty(), "enter a search query");
    let visible: HashSet<_> = tools
        .iter()
        .filter_map(|t| t.entrypoint.as_deref())
        .collect();
    ensure!(
        !visible.is_empty(),
        "no tools are available on this platform"
    );
    let commit = builder::workspace_commit(&config.workspace())?;
    let previous = Index::read(&ai);
    let mut engine = None;
    let index = match previous {
        Ok(Some(index)) if covers_workspace(&index, &commit, &visible) => Ok(Some(index)),
        other => {
            let lock = builder::index_lock(config)?;
            match lock.try_lock() {
                Ok(()) => match Index::read(&ai) {
                    Ok(Some(index)) if covers_workspace(&index, &commit, &visible) => {
                        Ok(Some(index))
                    }
                    _ => builder::build(config, &mut engine).map(Some),
                },
                Err(TryLockError::WouldBlock) => {
                    eprintln!("Indexing is in progress.");
                    Ok(other.ok().flatten())
                }
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
        }
    };
    let compact_pinyin: String = normalized
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let pinyin_query = (compact_pinyin.len() >= 2
        && compact_pinyin.bytes().all(|b| b.is_ascii_alphabetic()))
    .then_some(compact_pinyin.as_str());
    let (records, vector, pinyin_vector) = match index {
        Ok(Some(index)) if index.tools.is_empty() => (index.tools, None, None),
        Ok(Some(index)) => {
            let matching_pinyin = pinyin_query.filter(|query| {
                index.tools.iter().any(|tool| {
                    visible.contains(std::path::Path::new(&tool.entrypoint))
                        && match_pinyin(query, &tool.pinyin) > 0.
                })
            });
            let inference = (|| -> Result<_> {
                let mut engine = engine.map_or_else(|| Engine::load(&ai), Ok)?;
                let vector = engine.embed(query)?;
                let pinyin_vector = matching_pinyin
                    .map(|query| engine.embed(query))
                    .transpose()?;
                Ok((Some(vector), pinyin_vector))
            })();
            let (vector, pinyin_vector) = match inference {
                Ok(vectors) => vectors,
                Err(e) if e.is::<Offline>() => {
                    offline_notice();
                    (None, None)
                }
                Err(e) => return Err(e),
            };
            (index.tools, vector, pinyin_vector)
        }
        Ok(None) => (builder::offline_cards(config, tools)?, None, None),
        Err(e) if e.is::<Offline>() => {
            offline_notice();
            (builder::offline_cards(config, tools)?, None, None)
        }
        Err(e) => return Err(e),
    };
    let mut results = Vec::new();
    for record in &records {
        if !visible.contains(std::path::Path::new(&record.entrypoint)) {
            continue;
        }
        let pinyin_score = pinyin_query.map_or(0., |query| match_pinyin(query, &record.pinyin));
        let similarity = vector.as_ref().map(|query| {
            let pinyin = pinyin_vector.as_deref().filter(|_| pinyin_score > 0.);
            best_similarity(query, &record.embeddings, pinyin)
        });
        if let Some(score) = hybrid_score(
            &normalized,
            &units,
            &card::search_text(record),
            &record.category.to_lowercase(),
            pinyin_score,
            similarity,
            minimum_similarity,
        ) {
            results.push((score, record));
        }
    }
    if results.is_empty() {
        eprintln!("no matching tool available on this platform: {query}");
        return Ok(());
    }
    results.sort_by(|(a, x), (b, y)| b.total_cmp(a).then_with(|| x.id.cmp(&y.id)));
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

fn best_similarity(query: &[f32], embeddings: &Embeddings, pinyin_query: Option<&[f32]>) -> f32 {
    let pinyin = pinyin_query.zip(embeddings.pinyin.as_deref());
    embeddings
        .semantic()
        .map(|embedding| cosine(query, embedding))
        .chain(pinyin.map(|(query, embedding)| cosine(query, embedding)))
        .fold(-1., f32::max)
}

fn match_pinyin(query: &str, pinyin: &Pinyin) -> f32 {
    if pinyin.full.contains(query) {
        0.95
    } else if pinyin.initials.contains(query) {
        0.8
    } else {
        0.
    }
}

fn covers_workspace(index: &Index, commit: &str, visible: &HashSet<&std::path::Path>) -> bool {
    if index.last_git_commit != commit {
        return false;
    }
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

fn minimum_cosine(query: &str) -> f32 {
    if query.chars().count() <= 4 {
        0.55
    } else {
        0.68
    }
}

fn hybrid_score(
    query: &str,
    units: &[String],
    text: &str,
    category: &str,
    pinyin_score: f32,
    similarity: Option<f32>,
    minimum_similarity: f32,
) -> Option<f32> {
    if similarity.is_some_and(|cosine| cosine < minimum_similarity) {
        return None;
    }

    // A shared category alone does not describe what the tool should do.
    let specific_terms = units.iter().filter(|unit| unit.as_str() != category);
    let count = specific_terms.clone().count();
    let hits = specific_terms
        .filter(|unit| contains_term(text, unit))
        .count();
    let coverage = hits as f32 / count.max(1) as f32;
    let phrase = phrase_score(query, text).max(pinyin_score);
    let keyword = phrase.max(0.75 * coverage);

    let category_match = if units.iter().any(|unit| unit == category) {
        0.05
    } else {
        0.
    };
    match similarity {
        Some(cosine) => Some(0.7 * cosine + 0.25 * keyword + category_match),
        None if phrase >= 0.8 || coverage >= 0.6 => Some(0.95 * keyword + category_match),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_search_favors_relevant_content_over_a_shared_category() {
        let query = "git设置作者";
        let units = card::terms(query);
        assert_eq!(units, ["git", "设置", "置作", "作者"]);
        let minimum = minimum_cosine(query);
        assert!(
            hybrid_score(
                query,
                &units,
                "git/author 设置作者",
                "git",
                0.,
                None,
                minimum
            )
            .is_some()
        );
        assert_eq!(
            hybrid_score(
                query,
                &units,
                "git/encoding 设置编码",
                "git",
                0.,
                None,
                minimum
            ),
            None
        );
        assert!(!contains_term("digital", "git"));
        assert!(contains_term("git设置作者", "git"));
    }

    #[test]
    fn model_can_match_a_paraphrase_and_reject_unrelated_candidates() {
        let query = "磁盘可用容量还剩多少";
        let units = card::terms(query);
        let minimum = minimum_cosine(query);
        assert!(
            hybrid_score(
                query,
                &units,
                "df 检查存储剩余空间",
                "system",
                0.,
                Some(0.68),
                minimum
            )
            .is_some()
        );
        assert_eq!(
            hybrid_score(
                query,
                &units,
                "test/showme",
                "test",
                0.,
                Some(0.679),
                minimum
            ),
            None
        );
        assert_eq!(
            hybrid_score(query, &units, "test/showme", "test", 0., None, minimum),
            None
        );
    }

    #[test]
    fn models_reject_below_threshold_even_with_an_exact_phrase() {
        let query = "设置作者";
        let units = card::terms(query);
        let text = "git/author 设置作者";
        let minimum = minimum_cosine(query);
        let score = |cosine| hybrid_score(query, &units, text, "git", 0., cosine, minimum);
        assert_eq!(score(Some(0.549)), None);
        assert!(score(None).is_some());
        assert!(matches!((score(Some(0.79)), score(Some(0.55))), (Some(a), Some(b)) if a > b));
    }

    #[test]
    fn uses_best_field_and_limits_pinyin_to_matching_queries() {
        let mut embeddings = Embeddings {
            summary: vec![0., 1.],
            comments: Some(vec![1., 0.]),
            pinyin: Some(vec![1., 0.]),
            ..Embeddings::default()
        };
        let query = [1., 0.];
        assert_eq!(best_similarity(&query, &embeddings, None), 1.);
        embeddings.comments = None;
        assert_eq!(best_similarity(&query, &embeddings, None), 0.);
        assert_eq!(best_similarity(&query, &embeddings, Some(&query)), 1.);
    }
}
