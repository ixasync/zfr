mod assets;
mod download;
mod platform;
mod tokenizer;

use super::store::DIM;
use anyhow::{Context, Result, ensure};
pub(crate) use download::Offline;
use ort::{session::Session, value::Tensor};
use std::path::Path;
use tokenizer::WordPiece;

pub struct Engine {
    tokenizer: WordPiece,
    session: Session,
}

impl Engine {
    pub fn load(ai: &Path) -> Result<Self> {
        let assets = assets::acquire(ai)?;
        let library = assets.library;
        ort::init_from(&library)
            .with_context(|| format!("cannot load {}", library.display()))?
            .commit();
        let builder = Session::builder()?.with_intra_threads(
            std::thread::available_parallelism().map_or(1, |n| n.get().min(4)),
        )?;
        let session = match assets.weights {
            assets::ModelSource::Memory(bytes) => builder.commit_from_memory(bytes)?,
            assets::ModelSource::File(path) => builder.commit_from_file(path)?,
        };
        Ok(Self {
            tokenizer: WordPiece::load(assets.tokenizer)?,
            session,
        })
    }

    pub fn embed(&mut self, text: &str) -> Result<Vec<f32>> {
        let encoded = self.tokenizer.encode(text)?;
        let seq = encoded.len();
        let tensor = |values: &[u32]| {
            Tensor::from_array((
                [1, seq],
                values.iter().copied().map(i64::from).collect::<Vec<_>>(),
            ))
        };
        let outputs = self.session.run(ort::inputs![
            "input_ids" => tensor(encoded.get_ids())?,
            "attention_mask" => tensor(encoded.get_attention_mask())?,
            "token_type_ids" => tensor(encoded.get_type_ids())?,
        ])?;
        let hidden = outputs
            .get("last_hidden_state")
            .context("BGE output last_hidden_state missing")?;
        let (shape, values) = hidden.try_extract_tensor::<f32>()?;
        ensure!(
            shape[..] == [1, seq as i64, DIM as i64],
            "unexpected BGE output shape {shape:?}"
        );
        let mut cls = values[..DIM].to_vec();
        normalize(&mut cls)?;
        Ok(cls)
    }

    pub fn query(&mut self, text: &str) -> Result<Vec<f32>> {
        self.embed(&format!("为这个句子生成表示以用于检索相关文章：{text}"))
    }
}

fn normalize(v: &mut [f32]) -> Result<()> {
    let norm = v.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>().sqrt();
    ensure!(norm.is_finite() && norm > 0., "invalid CLS vector norm");
    for x in v {
        *x = (f64::from(*x) / norm) as f32;
    }
    Ok(())
}

// Both operands are checked unit vectors from this model.
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    debug_assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(&x, &y)| f64::from(x) * f64::from(y))
        .sum::<f64>()
        .clamp(-1., 1.) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_vectors_and_cosine() -> Result<()> {
        let mut v = [3., 4.];
        normalize(&mut v)?;
        let self_sim = cosine(&v, &v);
        let orthogonal = cosine(&v, &[-0.8, 0.6]);
        let opposite = cosine(&v, &[-0.6, -0.8]);
        println!("normalized={v:?}, self={self_sim}, orthogonal={orthogonal}, opposite={opposite}");
        assert!((v[0] - 0.6).abs() < 1e-7 && (v[1] - 0.8).abs() < 1e-7);
        assert!(
            (self_sim - 1.).abs() < 1e-7 && orthogonal.abs() < 1e-7 && (opposite + 1.).abs() < 1e-7
        );
        assert!(normalize(&mut [0., 0.]).is_err());
        assert!(normalize(&mut [f32::NAN]).is_err());
        Ok(())
    }
}
