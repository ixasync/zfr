use std::borrow::Cow;
use std::marker::PhantomData;
use std::mem::{align_of, size_of};
use std::sync::Arc;

use candle_core::quantized::k_quants::{
    self, BlockQ2K, BlockQ3K, BlockQ4_0, BlockQ4_1, BlockQ4K, BlockQ5_0, BlockQ5_1, BlockQ5K,
    BlockQ6K, BlockQ8_0, BlockQ8_1, BlockQ8K,
};
use candle_core::quantized::{GgmlDType, GgmlType, QStorage, QTensor, QuantizedType, gguf_file};
use candle_core::{CpuStorage, Device, Result};
use half::{bf16, f16};

use super::assets::WeightData;

struct MappedBlocks<T> {
    bytes: Arc<WeightData>,
    start: usize,
    count: usize,
    owned: Option<Vec<T>>,
    marker: PhantomData<T>,
}

impl<T: GgmlType + Send + Sync> MappedBlocks<T> {
    fn blocks(&self) -> &[T] {
        if let Some(owned) = &self.owned {
            return owned;
        }
        let bytes = self.bytes.as_ref().as_ref();
        // SAFETY: mapped_tensor checks the byte range, element size, and alignment.
        unsafe {
            std::slice::from_raw_parts(bytes.as_ptr().add(self.start).cast::<T>(), self.count)
        }
    }

    fn mutable_blocks(&mut self) -> &mut Vec<T> {
        if self.owned.is_none() {
            self.owned = Some(self.blocks().to_vec());
        }
        self.owned.get_or_insert_with(Vec::new)
    }
}

impl<T: GgmlType + Send + Sync> QuantizedType for MappedBlocks<T> {
    fn dtype(&self) -> GgmlDType {
        T::DTYPE
    }

    fn matmul_t(&self, mkn: (usize, usize, usize), lhs: &[f32], dst: &mut [f32]) -> Result<()> {
        k_quants::matmul(mkn, lhs, self.blocks(), dst)
    }

    fn matmul_t_f16(&self, mkn: (usize, usize, usize), lhs: &[f16], dst: &mut [f16]) -> Result<()> {
        k_quants::matmul_f16(mkn, lhs, self.blocks(), dst)
    }

    fn embedding(&self, ids: &[u32], rows: usize, hidden: usize) -> Result<CpuStorage> {
        if !hidden.is_multiple_of(T::BLCK_SIZE) {
            candle_core::bail!("quantized embedding width is not block aligned")
        }
        let blocks = self.blocks();
        let row_blocks = hidden / T::BLCK_SIZE;
        if blocks.len() != rows * row_blocks {
            candle_core::bail!("quantized embedding shape does not match its storage")
        }
        let mut output = vec![0f32; ids.len() * hidden];
        for (destination, &id) in output.chunks_exact_mut(hidden).zip(ids) {
            let row = id as usize;
            if row >= rows {
                candle_core::bail!("embedding id {row} is out of range")
            }
            T::to_float(
                &blocks[row * row_blocks..(row + 1) * row_blocks],
                destination,
            );
        }
        Ok(CpuStorage::F32(output))
    }

    fn dequantize(&self, elem_count: usize) -> Result<CpuStorage> {
        let mut output = vec![0f32; elem_count];
        T::to_float(self.blocks(), &mut output);
        Ok(CpuStorage::F32(output))
    }

    fn storage_size_in_bytes(&self) -> usize {
        self.blocks().len() * size_of::<T>()
    }

    fn as_ptr(&self) -> *const u8 {
        self.blocks().as_ptr().cast::<u8>()
    }

    fn block_size(&self) -> usize {
        T::BLCK_SIZE
    }

    fn from_float(&mut self, values: &[f32]) {
        T::from_float(values, self.mutable_blocks());
    }

    fn from_float_imatrix(&mut self, values: &[f32], weights: &[f32], n_per_row: usize) {
        T::from_float_imatrix(values, self.mutable_blocks(), weights, n_per_row);
    }

    fn size(&self) -> usize {
        self.storage_size_in_bytes()
    }
}

pub(super) fn mapped_tensor(
    content: &gguf_file::Content,
    bytes: &Arc<WeightData>,
    name: &str,
    device: &Device,
) -> Result<QTensor> {
    let Some(info) = content.tensor_infos.get(name) else {
        candle_core::bail!("cannot find tensor info for {name}")
    };
    let dtype = info.ggml_dtype;
    let block_size = dtype.block_size();
    let elements = info.shape.elem_count();
    if !elements.is_multiple_of(block_size) {
        candle_core::bail!("tensor {name} has invalid block alignment")
    }
    let byte_len = (elements / block_size)
        .checked_mul(dtype.type_size())
        .ok_or_else(|| candle_core::Error::Msg(format!("tensor {name} is too large")))?;
    let start = content
        .tensor_data_offset
        .checked_add(info.offset)
        .and_then(|offset| usize::try_from(offset).ok())
        .ok_or_else(|| candle_core::Error::Msg(format!("tensor {name} has invalid offset")))?;
    let end = start
        .checked_add(byte_len)
        .ok_or_else(|| candle_core::Error::Msg(format!("tensor {name} has invalid size")))?;
    let all = bytes.as_ref().as_ref();
    let data = all
        .get(start..end)
        .ok_or_else(|| candle_core::Error::Msg(format!("tensor {name} exceeds the model file")))?;

    if !matches!(device, Device::Cpu) {
        return QTensor::new(
            QStorage::from_data(Cow::Borrowed(data), device, dtype)?,
            info.shape.clone(),
        );
    }

    macro_rules! mapped {
        ($type:ty) => {{
            if size_of::<$type>() != dtype.type_size() {
                candle_core::bail!("tensor {name} has an invalid type size")
            }
            if (data.as_ptr() as usize) % align_of::<$type>() != 0 {
                // Candle's from_data also requires an aligned input pointer. Copy the
                // unaligned bytes into typed storage before passing them to Candle.
                let mut blocks = vec![<$type as GgmlType>::zeros(); byte_len / size_of::<$type>()];
                // SAFETY: these GGML block types contain only numeric fields, so every
                // bit pattern is valid. The destination has exactly byte_len bytes.
                unsafe {
                    std::slice::from_raw_parts_mut(blocks.as_mut_ptr().cast::<u8>(), byte_len)
                }
                .copy_from_slice(data);
                QStorage::Cpu(Box::new(blocks))
            } else {
                QStorage::Cpu(Box::new(MappedBlocks::<$type> {
                    bytes: Arc::clone(bytes),
                    start,
                    count: byte_len / size_of::<$type>(),
                    owned: None,
                    marker: PhantomData,
                }))
            }
        }};
    }
    let storage = match dtype {
        GgmlDType::F32 => mapped!(f32),
        GgmlDType::F16 => mapped!(f16),
        GgmlDType::BF16 => mapped!(bf16),
        GgmlDType::Q4_0 => mapped!(BlockQ4_0),
        GgmlDType::Q4_1 => mapped!(BlockQ4_1),
        GgmlDType::Q5_0 => mapped!(BlockQ5_0),
        GgmlDType::Q5_1 => mapped!(BlockQ5_1),
        GgmlDType::Q8_0 => mapped!(BlockQ8_0),
        GgmlDType::Q8_1 => mapped!(BlockQ8_1),
        GgmlDType::Q2K => mapped!(BlockQ2K),
        GgmlDType::Q3K => mapped!(BlockQ3K),
        GgmlDType::Q4K => mapped!(BlockQ4K),
        GgmlDType::Q5K => mapped!(BlockQ5K),
        GgmlDType::Q6K => mapped!(BlockQ6K),
        GgmlDType::Q8K => mapped!(BlockQ8K),
    };
    QTensor::new(storage, info.shape.clone())
}
