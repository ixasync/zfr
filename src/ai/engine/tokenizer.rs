use super::assets::ModelSource;
use anyhow::{Result, anyhow, ensure};
use tokenizers::{Encoding, Tokenizer, TruncationParams};

pub(super) struct WordPiece(Tokenizer);

impl WordPiece {
    pub fn load(source: ModelSource) -> Result<Self> {
        let mut tokenizer = match source {
            ModelSource::Memory(bytes) => Tokenizer::from_bytes(bytes),
            ModelSource::File(path) => Tokenizer::from_file(path),
        }
        .map_err(|e| anyhow!("{e}"))?;
        ensure!(
            tokenizer.token_to_id("[CLS]") == Some(101)
                && tokenizer.token_to_id("[SEP]") == Some(102),
            "unexpected BERT special tokens"
        );
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: 512,
                ..Default::default()
            }))
            .map_err(|e| anyhow!("{e}"))?;
        Ok(Self(tokenizer))
    }

    pub fn encode(&self, text: &str) -> Result<Encoding> {
        self.0.encode(text, true).map_err(|e| anyhow!("{e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "downloads the pinned BGE tokenizer on first use"]
    fn official_wordpiece_ids() -> Result<()> {
        let ai = dirs::home_dir().unwrap().join(".zfr/ai");
        let tokenizer = WordPiece::load(super::super::assets::tokenizer(&ai)?)?;
        for (text, ids) in [
            (
                "配置 Swap 虚拟内存",
                vec![101, 6981, 5390, 100, 5994, 2877, 1079, 2100, 102],
            ),
            (
                "配置 swap 虚拟内存",
                vec![
                    101, 6981, 5390, 161, 9161, 8187, 5994, 2877, 1079, 2100, 102,
                ],
            ),
        ] {
            let encoded = tokenizer.encode(text)?;
            assert_eq!(encoded.get_ids(), ids);
            assert_eq!(encoded.get_attention_mask(), vec![1; ids.len()]);
            assert_eq!(encoded.get_type_ids(), vec![0; ids.len()]);
            println!("{text}: {:?} {:?}", encoded.get_tokens(), encoded.get_ids());
        }
        let long = tokenizer.encode(&"内存".repeat(400))?;
        assert_eq!(long.len(), 512);
        assert_eq!(long.get_ids()[0], 101);
        assert_eq!(long.get_ids()[511], 102);
        Ok(())
    }
}
