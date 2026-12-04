use super::assets::ModelSource;
use anyhow::{Result, anyhow, ensure};
use tokenizers::{Encoding, Tokenizer, TruncationParams};

const MAX_TOKENS: usize = 512;
const BOS: u32 = 0;
const EOS: u32 = 2;

pub(super) struct XlmRoberta(Tokenizer);

impl XlmRoberta {
    pub fn load(source: ModelSource) -> Result<Self> {
        let mut tokenizer = match source {
            ModelSource::Memory(bytes) => Tokenizer::from_bytes(bytes),
            ModelSource::File(path) => Tokenizer::from_file(path),
        }
        .map_err(|e| anyhow!("{e}"))?;
        ensure!(
            tokenizer.token_to_id("<s>") == Some(BOS) && tokenizer.token_to_id("</s>") == Some(EOS),
            "unexpected XLM-RoBERTa special tokens"
        );
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: MAX_TOKENS,
                ..Default::default()
            }))
            .map_err(|e| anyhow!("{e}"))?;
        Ok(Self(tokenizer))
    }

    pub fn encode(&self, text: &str) -> Result<Encoding> {
        let encoded = self.0.encode(text, true).map_err(|e| anyhow!("{e}"))?;
        let ids = encoded.get_ids();
        ensure!(
            ids.first() == Some(&BOS) && ids.last() == Some(&EOS),
            "XLM-RoBERTa encoding is missing sentence boundary tokens"
        );
        Ok(encoded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "downloads the pinned BGE tokenizer on first use"]
    fn m3_encodes_chinese_and_english_with_sentence_boundaries() -> Result<()> {
        let ai = tempfile::tempdir()?;
        let tokenizer = XlmRoberta::load(super::super::assets::tokenizer(ai.path())?)?;
        for text in ["作者", "author"] {
            let encoded = tokenizer.encode(text)?;
            assert!(encoded.len() > 2);
            assert_eq!(encoded.get_attention_mask(), vec![1; encoded.len()]);
        }
        let long = tokenizer.encode(&"内存 ".repeat(MAX_TOKENS))?;
        assert_eq!(long.len(), MAX_TOKENS);
        assert_eq!(long.get_ids()[0], BOS);
        assert_eq!(long.get_ids()[MAX_TOKENS - 1], EOS);
        Ok(())
    }
}
