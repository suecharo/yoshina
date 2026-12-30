//! GGUF の file を読む。
//!
//! GGUF は、model の設定（key と値の組）と、名前の付いた tensor を 1 つの file に入れる形式である。
//! file の中身は信用しない。壊れた file を読んでも、panic せずに error を返す。

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub use crate::linalg::f16_to_f32;
use crate::linalg::{Matrix, Table};

const MAGIC: &[u8; 4] = b"GGUF";
/// file の先頭から最初に読む byte の数。設定と tensor の一覧が入る大きさにしてある。
const FIRST_READ: usize = 1 << 20;
const DEFAULT_ALIGNMENT: usize = 32;
/// Q8_0 は、32 個の値を 1 つの block にまとめる。block は、f16 の倍率と 32 個の i8 である。
const Q8_0_BLOCK_VALUES: usize = 32;
const Q8_0_BLOCK_BYTES: usize = 2 + Q8_0_BLOCK_VALUES;
/// file に書かれた数を信用して、先に確保する要素の数の上限。
const MAX_RESERVE: usize = 1 << 16;

/// GGUF の file を読むときの error。
#[derive(Debug)]
pub enum GgufError {
    Io(std::io::Error),
    /// file の中身が GGUF の形式に合わない。
    Format(String),
}

impl fmt::Display for GgufError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GgufError::Io(error) => write!(f, "GGUF の file を読めない: {error}"),
            GgufError::Format(message) => write!(f, "GGUF の形式に合わない: {message}"),
        }
    }
}

impl std::error::Error for GgufError {}

impl From<std::io::Error> for GgufError {
    fn from(error: std::io::Error) -> Self {
        GgufError::Io(error)
    }
}

fn format_error<T>(message: impl Into<String>) -> Result<T, GgufError> {
    Err(GgufError::Format(message.into()))
}

/// 設定の値。
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Unsigned(u64),
    Signed(i64),
    Float(f64),
    Bool(bool),
    String(String),
    Array(Vec<Value>),
}

/// tensor の値の形式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TensorType {
    F32,
    F16,
    Q8_0,
}

/// tensor の形と、file の中の場所。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TensorInfo {
    /// 次元ごとの大きさ。先頭の次元が、data の中で一番細かく並ぶ。
    pub dims: Vec<usize>,
    pub tensor_type: TensorType,
    /// 値の数。
    pub len: usize,
    /// file の先頭からの位置。
    start: usize,
    /// byte の数。
    bytes: usize,
}

/// tensor の値を読む元。
enum Source {
    /// file の全体。
    Memory(Vec<u8>),
    /// 開いた file。tensor の値は、取り出すときに読む。
    File(File),
}

/// 設定と tensor の一覧を読んだ GGUF の file。
///
/// file から開いたときは、tensor の値を memory に持たない。tensor を取り出すときに、その tensor の値だけを読む。
/// file の全体を memory に持つと、読み込みの間の memory の使用量が、file の大きさだけ増える。
pub struct Gguf {
    source: Source,
    metadata: HashMap<String, Value>,
    tensors: HashMap<String, TensorInfo>,
}

struct Reader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], GgufError> {
        let end = self
            .position
            .checked_add(len)
            .filter(|&end| end <= self.data.len());
        match end {
            Some(end) => {
                let bytes = &self.data[self.position..end];
                self.position = end;
                Ok(bytes)
            }
            None => format_error("file が途中で終わっている"),
        }
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.position
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], GgufError> {
        let mut bytes = [0u8; N];
        bytes.copy_from_slice(self.take(N)?);
        Ok(bytes)
    }

    fn u32(&mut self) -> Result<u32, GgufError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, GgufError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// 数や長さとして使う u64 を読む。残りの byte の数より大きい値は、壊れた file として扱う。
    fn count(&mut self) -> Result<usize, GgufError> {
        let value = self.u64()?;
        match usize::try_from(value) {
            Ok(value) if value <= self.remaining() => Ok(value),
            _ => format_error("数か長さが、file の残りより大きい"),
        }
    }

    fn string(&mut self) -> Result<String, GgufError> {
        let len = self.count()?;
        match std::str::from_utf8(self.take(len)?) {
            Ok(text) => Ok(text.to_owned()),
            Err(_) => format_error("文字列が UTF-8 でない"),
        }
    }

    fn value(&mut self, value_type: u32, depth: usize) -> Result<Value, GgufError> {
        Ok(match value_type {
            0 => Value::Unsigned(u64::from(u8::from_le_bytes(self.array()?))),
            1 => Value::Signed(i64::from(i8::from_le_bytes(self.array()?))),
            2 => Value::Unsigned(u64::from(u16::from_le_bytes(self.array()?))),
            3 => Value::Signed(i64::from(i16::from_le_bytes(self.array()?))),
            4 => Value::Unsigned(u64::from(u32::from_le_bytes(self.array()?))),
            5 => Value::Signed(i64::from(i32::from_le_bytes(self.array()?))),
            6 => Value::Float(f64::from(f32::from_le_bytes(self.array()?))),
            7 => Value::Bool(self.take(1)?[0] != 0),
            8 => Value::String(self.string()?),
            9 => {
                if depth > 0 {
                    return format_error("配列の中に配列がある");
                }
                let element_type = self.u32()?;
                let len = self.count()?;
                let mut values = Vec::with_capacity(len.min(MAX_RESERVE));
                for _ in 0..len {
                    values.push(self.value(element_type, depth + 1)?);
                }
                Value::Array(values)
            }
            10 => Value::Unsigned(self.u64()?),
            11 => Value::Signed(i64::from_le_bytes(self.array()?)),
            12 => Value::Float(f64::from_le_bytes(self.array()?)),
            other => return format_error(format!("知らない値の種類 {other}")),
        })
    }
}

/// file の先頭にある、設定と tensor の一覧。
type Header = (HashMap<String, Value>, HashMap<String, TensorInfo>);

impl Gguf {
    /// file を開いて、設定と tensor の一覧を読む。
    pub fn open(path: &Path) -> Result<Self, GgufError> {
        Self::open_reading_first(path, FIRST_READ)
    }

    /// file を開いて、設定と tensor の一覧を読む。最初に、先頭の `first` byte を読む。
    ///
    /// 設定と tensor の一覧が、読んだ範囲に入りきらないときは、範囲を広げて読み直す。
    fn open_reading_first(path: &Path, first: usize) -> Result<Self, GgufError> {
        let mut file = File::open(path)?;
        let Ok(len) = usize::try_from(file.metadata()?.len()) else {
            return format_error("file が大きすぎる");
        };
        let mut size = first.max(1);
        loop {
            let mut head = vec![0u8; size.min(len)];
            file.seek(SeekFrom::Start(0))?;
            file.read_exact(&mut head)?;
            match Self::parse_header(&head, len) {
                Ok((metadata, tensors)) => {
                    return Ok(Gguf {
                        source: Source::File(file),
                        metadata,
                        tensors,
                    });
                }
                Err(GgufError::Format(_)) if head.len() < len => size = size.saturating_mul(4),
                Err(error) => return Err(error),
            }
        }
    }

    /// file の中身を解釈する。
    pub fn parse(data: Vec<u8>) -> Result<Self, GgufError> {
        let (metadata, tensors) = Self::parse_header(&data, data.len())?;
        Ok(Gguf {
            source: Source::Memory(data),
            metadata,
            tensors,
        })
    }

    /// file の先頭の `data` から、設定と tensor の一覧を読む。`file_len` は、file の全体の byte の数である。
    fn parse_header(data: &[u8], file_len: usize) -> Result<Header, GgufError> {
        let mut reader = Reader { data, position: 0 };
        if reader.take(4)? != MAGIC {
            return format_error("先頭が GGUF でない");
        }
        let version = reader.u32()?;
        if !(2..=3).contains(&version) {
            return format_error(format!("対応していない版 {version}"));
        }
        let tensor_count = reader.count()?;
        let metadata_count = reader.count()?;

        let mut metadata = HashMap::new();
        for _ in 0..metadata_count {
            let key = reader.string()?;
            let value_type = reader.u32()?;
            let value = reader.value(value_type, 0)?;
            metadata.insert(key, value);
        }

        struct RawTensor {
            name: String,
            dims: Vec<usize>,
            tensor_type: TensorType,
            len: usize,
            bytes: usize,
            offset: usize,
        }
        let mut raw_tensors = Vec::with_capacity(tensor_count.min(MAX_RESERVE));
        for _ in 0..tensor_count {
            let name = reader.string()?;
            let dim_count = reader.u32()?;
            if !(1..=4).contains(&dim_count) {
                return format_error(format!("tensor {name} の次元の数が 1 から 4 でない"));
            }
            let mut dims = Vec::with_capacity(dim_count as usize);
            let mut len = 1usize;
            for _ in 0..dim_count {
                let dim = usize::try_from(reader.u64()?).ok();
                let product = dim.and_then(|dim| len.checked_mul(dim));
                match (dim, product) {
                    (Some(dim), Some(product)) => {
                        dims.push(dim);
                        len = product;
                    }
                    _ => return format_error(format!("tensor {name} が大きすぎる")),
                }
            }
            let tensor_type = match reader.u32()? {
                0 => TensorType::F32,
                1 => TensorType::F16,
                8 => TensorType::Q8_0,
                other => {
                    return format_error(format!(
                        "tensor {name} の形式 {other} には対応していない"
                    ));
                }
            };
            let bytes = match tensor_type {
                TensorType::F32 => len.checked_mul(4),
                TensorType::F16 => len.checked_mul(2),
                TensorType::Q8_0 => {
                    if dims[0] % Q8_0_BLOCK_VALUES != 0 {
                        return format_error(format!("tensor {name} の行の長さが 32 の倍数でない"));
                    }
                    (len / Q8_0_BLOCK_VALUES).checked_mul(Q8_0_BLOCK_BYTES)
                }
            };
            let Some(bytes) = bytes else {
                return format_error(format!("tensor {name} が大きすぎる"));
            };
            let Ok(offset) = usize::try_from(reader.u64()?) else {
                return format_error(format!("tensor {name} の位置が大きすぎる"));
            };
            raw_tensors.push(RawTensor {
                name,
                dims,
                tensor_type,
                len,
                bytes,
                offset,
            });
        }

        let alignment = match metadata.get("general.alignment") {
            Some(Value::Unsigned(alignment)) if *alignment > 0 => match usize::try_from(*alignment)
            {
                Ok(alignment) => alignment,
                Err(_) => return format_error("general.alignment が大きすぎる"),
            },
            Some(_) => return format_error("general.alignment が正の整数でない"),
            None => DEFAULT_ALIGNMENT,
        };
        let Some(data_start) = reader.position.checked_next_multiple_of(alignment) else {
            return format_error("general.alignment が大きすぎる");
        };

        let mut tensors = HashMap::new();
        for raw in raw_tensors {
            let start = data_start.checked_add(raw.offset);
            let end = start.and_then(|start| start.checked_add(raw.bytes));
            match (start, end) {
                (Some(start), Some(end)) if end <= file_len => {
                    let info = TensorInfo {
                        dims: raw.dims,
                        tensor_type: raw.tensor_type,
                        len: raw.len,
                        start,
                        bytes: raw.bytes,
                    };
                    tensors.insert(raw.name, info);
                }
                _ => return format_error(format!("tensor {} が file の外にある", raw.name)),
            }
        }

        Ok((metadata, tensors))
    }

    /// tensor の値の byte 列を返す。file から開いたときは、file から読む。
    fn bytes(&self, info: &TensorInfo) -> Result<Cow<'_, [u8]>, GgufError> {
        match &self.source {
            Source::Memory(data) => Ok(Cow::Borrowed(&data[info.start..info.start + info.bytes])),
            Source::File(file) => {
                // `&File` は、`File` を借りたまま、読む位置を動かして読める。
                let mut file = file;
                let mut bytes = vec![0u8; info.bytes];
                file.seek(SeekFrom::Start(info.start as u64))?;
                file.read_exact(&mut bytes)?;
                Ok(Cow::Owned(bytes))
            }
        }
    }

    /// 設定の値を返す。
    pub fn value(&self, key: &str) -> Option<&Value> {
        self.metadata.get(key)
    }

    /// 0 以上の整数の設定を返す。
    pub fn unsigned(&self, key: &str) -> Result<usize, GgufError> {
        match self.metadata.get(key) {
            Some(Value::Unsigned(value)) => match usize::try_from(*value) {
                Ok(value) => Ok(value),
                Err(_) => format_error(format!("設定 {key} が大きすぎる")),
            },
            Some(_) => format_error(format!("設定 {key} が 0 以上の整数でない")),
            None => format_error(format!("設定 {key} が無い")),
        }
    }

    /// 小数の設定を返す。
    pub fn float(&self, key: &str) -> Result<f64, GgufError> {
        match self.metadata.get(key) {
            Some(Value::Float(value)) => Ok(*value),
            Some(_) => format_error(format!("設定 {key} が小数でない")),
            None => format_error(format!("設定 {key} が無い")),
        }
    }

    /// 文字列の設定を返す。
    pub fn string(&self, key: &str) -> Result<&str, GgufError> {
        match self.metadata.get(key) {
            Some(Value::String(value)) => Ok(value),
            Some(_) => format_error(format!("設定 {key} が文字列でない")),
            None => format_error(format!("設定 {key} が無い")),
        }
    }

    /// 配列の設定を返す。
    pub fn array(&self, key: &str) -> Result<&[Value], GgufError> {
        match self.metadata.get(key) {
            Some(Value::Array(values)) => Ok(values),
            Some(_) => format_error(format!("設定 {key} が配列でない")),
            None => format_error(format!("設定 {key} が無い")),
        }
    }

    /// tensor の形を返す。
    pub fn tensor_info(&self, name: &str) -> Option<&TensorInfo> {
        self.tensors.get(name)
    }

    /// tensor の値を f32 にして返す。`dims` が file の中の形と違うときは error を返す。
    pub fn tensor(&self, name: &str, dims: &[usize]) -> Result<Vec<f32>, GgufError> {
        let Some(info) = self.tensors.get(name) else {
            return format_error(format!("tensor {name} が無い"));
        };
        if info.dims != dims {
            return format_error(format!(
                "tensor {name} の形が {:?} で、{dims:?} でない",
                info.dims
            ));
        }
        let bytes = self.bytes(info)?;
        let mut values = Vec::with_capacity(info.len);
        match info.tensor_type {
            TensorType::F32 => {
                let (chunks, _) = bytes.as_chunks::<4>();
                values.extend(chunks.iter().map(|chunk| f32::from_le_bytes(*chunk)));
            }
            TensorType::F16 => {
                let (chunks, _) = bytes.as_chunks::<2>();
                values.extend(
                    chunks
                        .iter()
                        .map(|chunk| f16_to_f32(u16::from_le_bytes(*chunk))),
                );
            }
            TensorType::Q8_0 => {
                let (blocks, _) = bytes.as_chunks::<Q8_0_BLOCK_BYTES>();
                for block in blocks {
                    let scale = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
                    values.extend(block[2..].iter().map(|&q| scale * f32::from(q as i8)));
                }
            }
        }
        Ok(values)
    }

    /// tensor を、一部の値だけを引いて使う表として返す。半精度の tensor は、16 bit のまま返す。
    pub fn table(&self, name: &str, dims: &[usize]) -> Result<Table, GgufError> {
        match self.tensors.get(name) {
            Some(info) if info.dims == dims && info.tensor_type == TensorType::F16 => {
                let bytes = self.bytes(info)?;
                let (chunks, _) = bytes.as_chunks::<2>();
                Ok(Table::F16(
                    chunks
                        .iter()
                        .map(|chunk| u16::from_le_bytes(*chunk))
                        .collect(),
                ))
            }
            _ => Ok(Table::F32(self.tensor(name, dims)?)),
        }
    }
}

impl Gguf {
    /// tensor を行列として返す。先頭の次元が列の数になる。Q8_0 の tensor は、8 bit のまま返す。
    pub fn matrix(&self, name: &str, dims: &[usize]) -> Result<Matrix, GgufError> {
        let Some(info) = self.tensors.get(name) else {
            return format_error(format!("tensor {name} が無い"));
        };
        if info.dims != dims || dims[0] == 0 {
            return format_error(format!(
                "tensor {name} の形が {:?} で、{dims:?} でない",
                info.dims
            ));
        }
        if info.tensor_type != TensorType::Q8_0 {
            return Ok(Matrix::from_f32(dims[0], self.tensor(name, dims)?));
        }
        let bytes = self.bytes(info)?;
        let (blocks, _) = bytes.as_chunks::<Q8_0_BLOCK_BYTES>();
        let mut scales = Vec::with_capacity(blocks.len());
        let mut values = Vec::with_capacity(info.len);
        for block in blocks {
            scales.push(f16_to_f32(u16::from_le_bytes([block[0], block[1]])));
            values.extend(block[2..].iter().map(|&q| q as i8));
        }
        Ok(Matrix::from_q8(dims[0], values, scales))
    }
}

#[cfg(test)]
pub(crate) mod testing {
    //! test で使う、小さい GGUF の file を作る道具。

    pub enum TestValue<'a> {
        U32(u32),
        F32(f32),
        Str(&'a str),
        Strings(&'a [&'a str]),
        I32s(&'a [i32]),
    }

    pub enum TestData<'a> {
        F32(&'a [f32]),
        F16(&'a [u16]),
        /// block ごとの、f16 の倍率と 32 個の i8。
        Q8(&'a [(u16, [i8; 32])]),
    }

    fn put_string(out: &mut Vec<u8>, text: &str) {
        out.extend((text.len() as u64).to_le_bytes());
        out.extend(text.as_bytes());
    }

    /// 設定と tensor から、GGUF の file の中身を作る。
    pub fn build(
        metadata: &[(&str, TestValue)],
        tensors: &[(&str, &[usize], TestData)],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(b"GGUF");
        out.extend(3u32.to_le_bytes());
        out.extend((tensors.len() as u64).to_le_bytes());
        out.extend((metadata.len() as u64).to_le_bytes());
        for (key, value) in metadata {
            put_string(&mut out, key);
            match value {
                TestValue::U32(value) => {
                    out.extend(4u32.to_le_bytes());
                    out.extend(value.to_le_bytes());
                }
                TestValue::F32(value) => {
                    out.extend(6u32.to_le_bytes());
                    out.extend(value.to_le_bytes());
                }
                TestValue::Str(value) => {
                    out.extend(8u32.to_le_bytes());
                    put_string(&mut out, value);
                }
                TestValue::Strings(values) => {
                    out.extend(9u32.to_le_bytes());
                    out.extend(8u32.to_le_bytes());
                    out.extend((values.len() as u64).to_le_bytes());
                    for value in *values {
                        put_string(&mut out, value);
                    }
                }
                TestValue::I32s(values) => {
                    out.extend(9u32.to_le_bytes());
                    out.extend(5u32.to_le_bytes());
                    out.extend((values.len() as u64).to_le_bytes());
                    for value in *values {
                        out.extend(value.to_le_bytes());
                    }
                }
            }
        }
        let mut data = Vec::new();
        for (name, dims, tensor) in tensors {
            put_string(&mut out, name);
            out.extend((dims.len() as u32).to_le_bytes());
            for dim in *dims {
                out.extend((*dim as u64).to_le_bytes());
            }
            while data.len() % 32 != 0 {
                data.push(0);
            }
            let offset = data.len() as u64;
            match tensor {
                TestData::F32(values) => {
                    out.extend(0u32.to_le_bytes());
                    data.extend(values.iter().flat_map(|value| value.to_le_bytes()));
                }
                TestData::F16(values) => {
                    out.extend(1u32.to_le_bytes());
                    data.extend(values.iter().flat_map(|value| value.to_le_bytes()));
                }
                TestData::Q8(blocks) => {
                    out.extend(8u32.to_le_bytes());
                    for (scale, values) in *blocks {
                        data.extend(scale.to_le_bytes());
                        data.extend(values.iter().map(|&value| value as u8));
                    }
                }
            }
            out.extend(offset.to_le_bytes());
        }
        while out.len() % 32 != 0 {
            out.push(0);
        }
        out.extend(data);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{TestData, TestValue, build};
    use super::*;
    use proptest::prelude::*;

    fn sample() -> Vec<u8> {
        let mut block = [0i8; 32];
        for (i, value) in block.iter_mut().enumerate() {
            *value = i as i8 - 16;
        }
        build(
            &[
                ("general.architecture", TestValue::Str("zenz-hc4")),
                ("zenz-hc4.block_count", TestValue::U32(8)),
                (
                    "zenz-hc4.attention.layer_norm_rms_epsilon",
                    TestValue::F32(1e-6),
                ),
                (
                    "tokenizer.ggml.tokens",
                    TestValue::Strings(&["[UNK]", "a", "あ"]),
                ),
                ("tokenizer.ggml.token_type", TestValue::I32s(&[3, 1, 1])),
            ],
            &[
                (
                    "plain",
                    &[2, 3],
                    TestData::F32(&[1.0, -2.0, 3.5, 0.0, 1e-3, -7.25]),
                ),
                (
                    "half",
                    &[4],
                    TestData::F16(&[0x3c00, 0xc000, 0x3800, 0x0000]),
                ),
                // 0x3800 は 0.5 である。
                (
                    "quantized",
                    &[32, 2],
                    TestData::Q8(&[(0x3800, block), (0x4000, [1; 32])]),
                ),
            ],
        )
    }

    #[test]
    fn f16_to_f32_known_values_are_converted() {
        assert_eq!(f16_to_f32(0x0000), 0.0);
        assert!(f16_to_f32(0x8000).is_sign_negative());
        assert_eq!(f16_to_f32(0x8000), 0.0);
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        assert_eq!(f16_to_f32(0x3555), 0.333_251_95);
        assert_eq!(f16_to_f32(0x7bff), 65504.0);
        // 一番小さい正規化数と、一番小さい非正規化数。
        assert_eq!(f16_to_f32(0x0400), 2.0f32.powi(-14));
        assert_eq!(f16_to_f32(0x0001), 2.0f32.powi(-24));
        assert_eq!(f16_to_f32(0x03ff), 1023.0 * 2.0f32.powi(-24));
        assert_eq!(f16_to_f32(0x7c00), f32::INFINITY);
        assert_eq!(f16_to_f32(0xfc00), f32::NEG_INFINITY);
        assert!(f16_to_f32(0x7e00).is_nan());
    }

    proptest! {
        #[test]
        fn f16_to_f32_is_monotonic_for_positive_finite_values(bits in 0u16..0x7bff) {
            prop_assert!(f16_to_f32(bits) < f16_to_f32(bits + 1));
        }

        #[test]
        fn f16_to_f32_sign_bit_only_negates(bits in 0u16..0x7c01) {
            prop_assert_eq!(f16_to_f32(bits | 0x8000), -f16_to_f32(bits));
        }
    }

    #[test]
    fn parse_valid_file_returns_metadata() {
        let gguf = Gguf::parse(sample()).unwrap();
        assert_eq!(gguf.string("general.architecture").unwrap(), "zenz-hc4");
        assert_eq!(gguf.unsigned("zenz-hc4.block_count").unwrap(), 8);
        let eps = gguf
            .float("zenz-hc4.attention.layer_norm_rms_epsilon")
            .unwrap();
        assert!((eps - 1e-6).abs() < 1e-12);
        let tokens = gguf.array("tokenizer.ggml.tokens").unwrap();
        assert_eq!(tokens[2], Value::String("あ".to_owned()));
        let types = gguf.array("tokenizer.ggml.token_type").unwrap();
        assert_eq!(
            types,
            [Value::Signed(3), Value::Signed(1), Value::Signed(1)]
        );
    }

    #[test]
    fn parse_valid_file_returns_tensors_as_f32() {
        let gguf = Gguf::parse(sample()).unwrap();
        assert_eq!(
            gguf.tensor("plain", &[2, 3]).unwrap(),
            [1.0, -2.0, 3.5, 0.0, 1e-3, -7.25]
        );
        assert_eq!(gguf.tensor("half", &[4]).unwrap(), [1.0, -2.0, 0.5, 0.0]);
        let quantized = gguf.tensor("quantized", &[32, 2]).unwrap();
        assert_eq!(quantized.len(), 64);
        assert_eq!(quantized[0], -8.0);
        assert_eq!(quantized[16], 0.0);
        assert_eq!(quantized[31], 7.5);
        assert!(quantized[32..].iter().all(|&value| value == 2.0));
        assert_eq!(
            gguf.tensor_info("quantized").unwrap().tensor_type,
            TensorType::Q8_0
        );
    }

    #[test]
    fn matrix_q8_tensor_keeps_the_same_values_as_f32() {
        let gguf = Gguf::parse(sample()).unwrap();
        let matrix = gguf.matrix("quantized", &[32, 2]).unwrap();
        assert_eq!(matrix.rows(), 2);
        let expected = gguf.tensor("quantized", &[32, 2]).unwrap();
        assert_eq!([matrix.row(0), matrix.row(1)].concat(), expected);
        let plain = gguf.matrix("plain", &[2, 3]).unwrap();
        assert_eq!(plain.rows(), 3);
        assert_eq!(plain.row(2), [1e-3, -7.25]);
        assert!(gguf.matrix("plain", &[3, 2]).is_err());
        assert!(gguf.matrix("missing", &[2, 3]).is_err());
    }

    /// test の間だけ置く file。
    struct TempFile(std::path::PathBuf);

    impl TempFile {
        fn new(data: &[u8]) -> Self {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static COUNT: AtomicUsize = AtomicUsize::new(0);
            let name = format!(
                "yoshina-gguf-test-{}-{}",
                std::process::id(),
                COUNT.fetch_add(1, Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, data).unwrap();
            TempFile(path)
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// 設定と tensor を、比べられる形で取り出す。
    fn contents(gguf: &Gguf) -> (String, Vec<Value>, Vec<f32>, Vec<f32>, Vec<f32>) {
        (
            gguf.string("general.architecture").unwrap().to_owned(),
            gguf.array("tokenizer.ggml.tokens").unwrap().to_vec(),
            gguf.tensor("plain", &[2, 3]).unwrap(),
            gguf.tensor("half", &[4]).unwrap(),
            gguf.tensor("quantized", &[32, 2]).unwrap(),
        )
    }

    #[test]
    fn open_reads_the_same_metadata_and_tensors_as_parse() {
        let file = TempFile::new(&sample());
        let opened = Gguf::open(&file.0).unwrap();
        let parsed = Gguf::parse(sample()).unwrap();
        assert_eq!(contents(&opened), contents(&parsed));
        let matrix = opened.matrix("quantized", &[32, 2]).unwrap();
        assert_eq!(matrix.row(1), [2.0; 32]);
    }

    #[test]
    fn open_reads_more_when_the_first_read_does_not_hold_the_header() {
        let file = TempFile::new(&sample());
        let parsed = Gguf::parse(sample()).unwrap();
        for first in [0, 1, 4, 24, 100, 1 << 20] {
            let opened = Gguf::open_reading_first(&file.0, first).unwrap();
            assert_eq!(contents(&opened), contents(&parsed), "{first}");
        }
    }

    #[test]
    fn open_truncated_file_returns_error_at_every_length() {
        let data = sample();
        for len in 0..data.len() {
            let file = TempFile::new(&data[..len]);
            assert!(
                Gguf::open_reading_first(&file.0, 16).is_err(),
                "長さ {len} で error にならない"
            );
        }
    }

    #[test]
    fn open_missing_file_returns_an_io_error() {
        let file = TempFile::new(&sample());
        let path = file.0.clone();
        drop(file);
        assert!(matches!(Gguf::open(&path), Err(GgufError::Io(_))));
    }

    #[test]
    fn open_file_shortened_after_opening_returns_an_io_error_for_its_tensors() {
        let data = sample();
        let file = TempFile::new(&data);
        let opened = Gguf::open(&file.0).unwrap();
        // 読み込んだ後に、file が短くなった。
        std::fs::write(&file.0, &data[..data.len() - 40]).unwrap();
        assert!(matches!(
            opened.tensor("quantized", &[32, 2]),
            Err(GgufError::Io(_))
        ));
    }

    #[test]
    fn table_keeps_the_values_in_the_format_of_the_file() {
        let gguf = Gguf::parse(sample()).unwrap();
        // 16 bit の小数は、16 bit のまま持つ。
        let half = gguf.table("half", &[4]).unwrap();
        assert!(matches!(half, Table::F16(_)));
        assert_eq!(half.len(), 4);
        let mut values = Vec::new();
        half.extend_f32(0..4, &mut values);
        assert_eq!(values, gguf.tensor("half", &[4]).unwrap());
        // ほかの形式は、f32 にして持つ。
        for (name, dims) in [("plain", [2, 3].as_slice()), ("quantized", &[32, 2])] {
            let table = gguf.table(name, dims).unwrap();
            assert!(matches!(table, Table::F32(_)), "{name}");
            let expected = gguf.tensor(name, dims).unwrap();
            let mut values = Vec::new();
            table.extend_f32(0..expected.len(), &mut values);
            assert_eq!(values, expected, "{name}");
        }
        assert!(gguf.table("half", &[2, 2]).is_err());
        assert!(gguf.table("missing", &[4]).is_err());
    }

    #[test]
    fn accessors_wrong_key_type_or_shape_return_errors() {
        let gguf = Gguf::parse(sample()).unwrap();
        assert!(gguf.unsigned("general.architecture").is_err());
        assert!(gguf.string("zenz-hc4.block_count").is_err());
        assert!(gguf.float("missing").is_err());
        assert!(gguf.array("general.architecture").is_err());
        assert!(gguf.tensor("missing", &[1]).is_err());
        assert!(gguf.tensor("plain", &[3, 2]).is_err());
        assert!(gguf.tensor_info("missing").is_none());
    }

    #[test]
    fn parse_truncated_file_returns_error_at_every_length() {
        let data = sample();
        for len in 0..data.len() {
            assert!(
                Gguf::parse(data[..len].to_vec()).is_err(),
                "長さ {len} で error にならない"
            );
        }
    }

    #[test]
    fn parse_wrong_magic_or_version_returns_error() {
        let mut data = sample();
        data[0] = b'X';
        assert!(Gguf::parse(data).is_err());
        let mut data = sample();
        data[4] = 99;
        assert!(Gguf::parse(data).is_err());
    }

    #[test]
    fn parse_huge_counts_return_error_without_allocating() {
        let mut data = Vec::new();
        data.extend(b"GGUF");
        data.extend(3u32.to_le_bytes());
        data.extend(u64::MAX.to_le_bytes());
        data.extend(u64::MAX.to_le_bytes());
        assert!(Gguf::parse(data).is_err());
    }

    #[test]
    fn parse_q8_tensor_with_row_length_not_multiple_of_32_returns_error() {
        let data = build(&[], &[("bad", &[31], TestData::Q8(&[(0x3c00, [0; 32])]))]);
        assert!(Gguf::parse(data).is_err());
    }

    proptest! {
        #[test]
        fn parse_arbitrary_bytes_never_panics(data in proptest::collection::vec(any::<u8>(), 0..512)) {
            let _ = Gguf::parse(data);
        }

        #[test]
        fn parse_corrupted_file_never_panics(index in 0usize..4096, byte in any::<u8>()) {
            let mut data = sample();
            let index = index % data.len();
            data[index] = byte;
            if let Ok(gguf) = Gguf::parse(data) {
                // 読めた file は、どの tensor を取り出しても panic しない。
                for name in ["plain", "half", "quantized"] {
                    if let Some(info) = gguf.tensor_info(name) {
                        let dims = info.dims.clone();
                        let _ = gguf.tensor(name, &dims);
                    }
                }
            }
        }
    }
}
