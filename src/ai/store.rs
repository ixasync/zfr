use std::fs::{self, File};
use std::io::{BufReader, ErrorKind};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

pub const MODEL: &str = "Qwen/Qwen2.5-Coder-1.5B-Instruct";
const INDEX_VERSION: &str = "2.2";

#[derive(Serialize, Deserialize)]
pub struct Index {
    pub version: String,
    pub last_git_commit: String,
    pub model_name: String,
    pub tools: Vec<Record>,
}

#[derive(Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body_excerpt: String,
    pub tags: Vec<String>,
    pub entrypoint: String,
    pub usage: String,
    pub file_hash: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comments: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub pinyin: Pinyin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets: Option<BilingualAssets>,
    #[serde(default)]
    pub extracted_commands: Vec<String>,
}

impl Record {
    pub fn command(&self) -> String {
        format!("{}-{}", self.category, self.name)
    }

    pub fn display_usage(&self) -> String {
        let command = format!("zfr {}", self.command());
        let legacy = format!("zfr {} {}", self.category, self.name);
        if let Some(rest) = self.usage.strip_prefix(&legacy)
            && (rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            return format!("{command}{rest}");
        }
        self.usage.clone()
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct Pinyin {
    pub full: String,
    pub initials: String,
}

#[derive(Serialize, Deserialize)]
pub struct BilingualAssets {
    pub zh: LanguageAsset,
    pub en: LanguageAsset,
}

#[derive(Serialize, Deserialize)]
pub struct LanguageAsset {
    pub summary: String,
    pub purpose: String,
    pub effects: String,
    pub parameters: Vec<ParameterAsset>,
    pub help: String,
    pub keywords: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub struct ParameterAsset {
    pub name: String,
    pub meaning: String,
    pub effect: String,
}

impl BilingualAssets {
    pub fn parse(response: &str) -> Result<Self> {
        let response = response.trim();
        let response = response
            .strip_prefix("```json")
            .or_else(|| response.strip_prefix("```"))
            .and_then(|body| body.trim().strip_suffix("```"))
            .unwrap_or(response);
        let assets: Self = serde_json::from_str(response).context("invalid Qwen tool card JSON")?;
        assets.validate()
    }

    pub fn validate(mut self) -> Result<Self> {
        for asset in [&mut self.zh, &mut self.en] {
            asset.summary = asset
                .summary
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            ensure!(
                !asset.summary.is_empty() && asset.summary.chars().count() <= 400,
                "invalid Qwen tool summary"
            );
            for detail in [&mut asset.purpose, &mut asset.effects, &mut asset.help] {
                *detail = detail.split_whitespace().collect::<Vec<_>>().join(" ");
                ensure!(
                    detail.chars().count() <= 600,
                    "Qwen tool detail is too long"
                );
            }
            if asset.purpose.is_empty() {
                asset.purpose = asset.summary.clone();
            }
            asset.parameters.retain(|parameter| {
                !parameter.name.trim().is_empty()
                    && !parameter.meaning.trim().is_empty()
                    && !parameter.effect.trim().is_empty()
                    && parameter.name.chars().count() <= 80
                    && parameter.meaning.chars().count() <= 240
                    && parameter.effect.chars().count() <= 240
            });
            asset.parameters.truncate(32);
            for keyword in &mut asset.keywords {
                *keyword = keyword
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_lowercase();
            }
            asset
                .keywords
                .retain(|word| !word.is_empty() && word.chars().count() <= 80);
            asset.keywords.sort_unstable();
            asset.keywords.dedup();
            asset.keywords.truncate(16);
            ensure!(!asset.keywords.is_empty(), "missing Qwen tool keywords");
        }
        ensure!(
            self.zh.summary.chars().any(super::card::is_han)
                && self
                    .zh
                    .keywords
                    .iter()
                    .any(|word| word.chars().any(super::card::is_han))
                && !self.en.summary.chars().any(super::card::is_han)
                && self.en.summary.chars().any(|ch| ch.is_ascii_alphabetic()),
            "Qwen must supply both Chinese and English summaries"
        );
        Ok(self)
    }
}

impl Index {
    pub fn new(commit: String, tools: Vec<Record>) -> Self {
        Self {
            version: INDEX_VERSION.into(),
            last_git_commit: commit,
            model_name: MODEL.into(),
            tools,
        }
    }

    pub fn read(ai: &Path) -> Result<Option<Self>> {
        let file = match File::open(ai.join("index.json")) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let index: Self = serde_json::from_reader(BufReader::new(file))
            .context("invalid index.json; run zfr update")?;
        if index.model_name != MODEL || index.version != INDEX_VERSION {
            return Ok(None);
        }
        Ok(Some(index))
    }

    pub fn save(&self, ai: &Path) -> Result<()> {
        let stage = tempfile::NamedTempFile::new_in(ai)?;
        let utf8 = serde_json::to_vec(self)?;
        fs::write(stage.path(), &utf8)?;
        stage.as_file().sync_all()?;
        stage
            .persist(ai.join("index.json"))
            .context("cannot replace index.json")?;
        #[cfg(unix)]
        File::open(ai)?.sync_all()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_space_form_usage_displays_hyphenated_command() {
        let tool = crate::types::Tool {
            category: "git".into(),
            action: "author".into(),
            entrypoint: None,
        };
        let mut record =
            crate::ai::card::extract(&tool, "git/author/run.py".into(), String::new(), b"");
        record.usage = "zfr git author --name NAME".into();
        assert_eq!(record.command(), "git-author");
        assert_eq!(record.display_usage(), "zfr git-author --name NAME");
    }

    #[test]
    fn index_writes_chinese_as_utf8_bytes() -> Result<()> {
        let ai = tempfile::tempdir()?;
        let tool = crate::types::Tool {
            category: "git".into(),
            action: "author".into(),
            entrypoint: None,
        };
        let mut record =
            crate::ai::card::extract(&tool, "git/author/run.py".into(), String::new(), b"");
        record.assets = Some(BilingualAssets {
            zh: LanguageAsset {
                summary: "设置作者".into(),
                purpose: "修改提交身份".into(),
                effects: "更新提交记录".into(),
                parameters: vec![],
                help: "指定作者名称".into(),
                keywords: vec!["作者".into()],
            },
            en: LanguageAsset {
                summary: "Set the author".into(),
                purpose: "Change commit identity".into(),
                effects: "Updates a commit".into(),
                parameters: vec![],
                help: "Specify an author name".into(),
                keywords: vec!["author".into()],
            },
        });
        Index::new(String::new(), vec![record]).save(ai.path())?;

        let bytes = fs::read(ai.path().join("index.json"))?;
        let text = std::str::from_utf8(&bytes)?;
        assert!(text.contains("设置作者"));
        assert!(
            bytes
                .windows("设置作者".len())
                .any(|part| part == "设置作者".as_bytes())
        );
        assert_eq!(
            Index::read(ai.path())?.unwrap().tools[0]
                .assets
                .as_ref()
                .unwrap()
                .zh
                .summary,
            "设置作者"
        );
        Ok(())
    }

    #[test]
    fn previous_model_index_is_a_cache_miss() -> Result<()> {
        let ai = tempfile::tempdir()?;
        let tool = crate::types::Tool {
            category: "git".into(),
            action: "encoding".into(),
            entrypoint: None,
        };
        let record =
            crate::ai::card::extract(&tool, "git/encoding/run.py".into(), String::new(), b"");
        let mut index = Index::new(String::new(), vec![record]);
        index.model_name = "BAAI/bge-m3".into();
        index.save(ai.path())?;

        assert!(Index::read(ai.path())?.is_none());
        Ok(())
    }

    #[test]
    fn previous_schema_is_a_cache_miss() -> Result<()> {
        let ai = tempfile::tempdir()?;
        std::fs::write(
            ai.path().join("index.json"),
            serde_json::to_vec(&serde_json::json!({
                "version": "1.1", "last_git_commit": "", "model_name": MODEL,
                "tools": [{
                    "id": "git/author", "name": "author", "category": "git", "description": "", "tags": [],
                    "entrypoint": "git/author/run.py", "usage": "zfr git author", "file_hash": "", "embedding": []
                }]
            }))?,
        )?;
        assert!(Index::read(ai.path())?.is_none());
        Ok(())
    }
}
