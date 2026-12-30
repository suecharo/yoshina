//! model の計算で使う、数の計算。

/// 2 つの列の内積を返す。
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    const LANES: usize = 16;
    debug_assert_eq!(a.len(), b.len());
    let (a_chunks, a_rest) = a.as_chunks::<LANES>();
    let (b_chunks, b_rest) = b.as_chunks::<LANES>();
    // 16 個の和を並べて持つと、compiler が SIMD の命令にできる。
    let mut sums = [0.0f32; LANES];
    for (x, y) in a_chunks.iter().zip(b_chunks) {
        for i in 0..LANES {
            sums[i] = x[i].mul_add(y[i], sums[i]);
        }
    }
    let mut total: f32 = sums.iter().sum();
    for (x, y) in a_rest.iter().zip(b_rest) {
        total += x * y;
    }
    total
}

/// Q8_0 の 1 つの block に入る値の数。
pub const Q8_BLOCK: usize = 32;

/// 行列の重み。
///
/// Q8_0 の重みは、8 bit の整数のまま持つ。積を計算するときは、掛ける列も 32 個ごとに 8 bit の整数にして、
/// 整数どうしで掛ける。小数で掛けるより速い。列を整数にするときの丸めの分だけ、結果は小数で掛けた値からずれる。
pub struct Matrix {
    cols: usize,
    data: MatrixData,
}

enum MatrixData {
    F32(Vec<f32>),
    /// `values` は 8 bit の値で、行ごとに並ぶ。`scales` は、32 個の値ごとの倍率である。
    Q8 {
        values: Vec<i8>,
        scales: Vec<f32>,
    },
}

impl Matrix {
    /// f32 の値から行列を作る。値は行ごとに並ぶ。
    pub fn from_f32(cols: usize, data: Vec<f32>) -> Self {
        assert!(cols > 0 && data.len().is_multiple_of(cols));
        Matrix {
            cols,
            data: MatrixData::F32(data),
        }
    }

    /// Q8_0 の値から行列を作る。列の数は 32 の倍数である。
    pub fn from_q8(cols: usize, values: Vec<i8>, scales: Vec<f32>) -> Self {
        assert!(cols > 0 && cols.is_multiple_of(Q8_BLOCK) && values.len().is_multiple_of(cols));
        assert_eq!(values.len(), scales.len() * Q8_BLOCK);
        Matrix {
            cols,
            data: MatrixData::Q8 { values, scales },
        }
    }

    pub fn rows(&self) -> usize {
        match &self.data {
            MatrixData::F32(data) => data.len() / self.cols,
            MatrixData::Q8 { values, .. } => values.len() / self.cols,
        }
    }

    /// 行列と列の積を `out` に書く。
    pub fn apply(&self, x: &[f32], out: &mut [f32]) {
        assert_eq!(x.len(), self.cols);
        assert_eq!(out.len(), self.rows());
        match &self.data {
            MatrixData::F32(data) => matvec(data, x, out),
            MatrixData::Q8 { values, scales } => {
                let (x_values, x_scales) = quantize(x);
                let rows = values
                    .chunks_exact(self.cols)
                    .zip(scales.chunks_exact(self.cols / Q8_BLOCK));
                for ((values, scales), out) in rows.zip(out.iter_mut()) {
                    *out = dot_q8(values, scales, &x_values, &x_scales);
                }
            }
        }
    }

    /// 1 つの行を f32 にして返す。
    pub fn row(&self, index: usize) -> Vec<f32> {
        let range = index * self.cols..(index + 1) * self.cols;
        match &self.data {
            MatrixData::F32(data) => data[range].to_vec(),
            MatrixData::Q8 { values, scales } => {
                let scales = &scales[range.start / Q8_BLOCK..range.end / Q8_BLOCK];
                let blocks = values[range].as_chunks::<Q8_BLOCK>().0.iter().zip(scales);
                blocks
                    .flat_map(|(block, scale)| block.iter().map(move |&q| scale * f32::from(q)))
                    .collect()
            }
        }
    }

    /// 続きの行を取り出して、新しい行列を作る。
    pub fn rows_range(&self, start: usize, count: usize) -> Matrix {
        let range = start * self.cols..(start + count) * self.cols;
        let data = match &self.data {
            MatrixData::F32(data) => MatrixData::F32(data[range].to_vec()),
            MatrixData::Q8 { values, scales } => MatrixData::Q8 {
                scales: scales[range.start / Q8_BLOCK..range.end / Q8_BLOCK].to_vec(),
                values: values[range].to_vec(),
            },
        };
        Matrix {
            cols: self.cols,
            data,
        }
    }
}

/// IEEE 754 の半精度の値を f32 にする。
pub fn f16_to_f32(bits: u16) -> f32 {
    let negative = bits & 0x8000 != 0;
    let exponent = u32::from((bits >> 10) & 0x1f);
    let fraction = u32::from(bits & 0x3ff);
    let magnitude = match exponent {
        // 0 と非正規化数。値は fraction × 2^-24 である。
        0 => fraction as f32 * (1.0 / 16_777_216.0),
        0x1f if fraction == 0 => f32::INFINITY,
        0x1f => f32::NAN,
        _ => f32::from_bits(((exponent + 112) << 23) | (fraction << 13)),
    };
    if negative { -magnitude } else { magnitude }
}

/// 一部の値だけを引いて使う表。
///
/// 半精度の値は、16 bit のまま持ち、引いた値だけを f32 にする。すべての値を f32 にして持つと、memory の使用量が 2 倍になる。
pub enum Table {
    F32(Vec<f32>),
    /// IEEE 754 の半精度の値。
    F16(Vec<u16>),
}

impl Table {
    /// 値の数を返す。
    pub fn len(&self) -> usize {
        match self {
            Table::F32(values) => values.len(),
            Table::F16(values) => values.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `range` の値を f32 にして、`out` の末尾に足す。
    ///
    /// # Panics
    ///
    /// `range` が表の外にあるときに panic する。
    pub fn extend_f32(&self, range: std::ops::Range<usize>, out: &mut Vec<f32>) {
        match self {
            Table::F32(values) => out.extend_from_slice(&values[range]),
            Table::F16(values) => out.extend(values[range].iter().map(|&bits| f16_to_f32(bits))),
        }
    }
}

/// 列を、32 個ごとの倍率と、8 bit の整数にする。倍率は、32 個の中の絶対値の最大を 127 にする値である。
fn quantize(x: &[f32]) -> (Vec<i8>, Vec<f32>) {
    let mut values = Vec::with_capacity(x.len());
    let mut scales = Vec::with_capacity(x.len() / Q8_BLOCK);
    for block in x.as_chunks::<Q8_BLOCK>().0 {
        let max = block.iter().fold(0.0f32, |max, value| max.max(value.abs()));
        let scale = max / 127.0;
        let inverse = if scale > 0.0 { 1.0 / scale } else { 0.0 };
        scales.push(scale);
        values.extend(
            block
                .iter()
                .map(|value| (value * inverse).round_ties_even() as i8),
        );
    }
    (values, scales)
}

/// Q8_0 の 1 行と、8 bit の整数にした列の内積を返す。
fn dot_q8(values: &[i8], scales: &[f32], x_values: &[i8], x_scales: &[f32]) -> f32 {
    #[cfg(all(target_arch = "aarch64", target_feature = "dotprod"))]
    // SAFETY: cfg で、NEON と dotprod の命令を持つ CPU 向けの build であることを確かめてある。
    return unsafe { dot_q8_neon(values, scales, x_values, x_scales) };
    #[cfg(not(all(target_arch = "aarch64", target_feature = "dotprod")))]
    return dot_q8_portable(values, scales, x_values, x_scales);
}

/// `dot_q8` の、どの CPU でも動く実装。
#[cfg_attr(
    all(target_arch = "aarch64", target_feature = "dotprod"),
    allow(dead_code)
)]
fn dot_q8_portable(values: &[i8], scales: &[f32], x_values: &[i8], x_scales: &[f32]) -> f32 {
    let blocks = values
        .as_chunks::<Q8_BLOCK>()
        .0
        .iter()
        .zip(x_values.as_chunks::<Q8_BLOCK>().0);
    let block_scales = scales.iter().zip(x_scales);
    let mut total = 0.0f32;
    for ((q, x), (scale, x_scale)) in blocks.zip(block_scales) {
        let mut sum = 0i32;
        for i in 0..Q8_BLOCK {
            sum += i32::from(q[i]) * i32::from(x[i]);
        }
        total += sum as f32 * (scale * x_scale);
    }
    total
}

/// `dot_q8` の、ARM の NEON の命令を使う実装。8 bit の整数を 16 個まとめて掛けて足す命令を使う。
#[cfg(all(target_arch = "aarch64", target_feature = "dotprod"))]
#[target_feature(enable = "neon,dotprod")]
fn dot_q8_neon(values: &[i8], scales: &[f32], x_values: &[i8], x_scales: &[f32]) -> f32 {
    use std::arch::aarch64::{
        float32x4_t, vaddq_f32, vaddvq_f32, vcvtq_f32_s32, vdotq_s32, vdupq_n_f32, vdupq_n_s32,
        vfmaq_n_f32, vld1q_s8,
    };

    // 1 つの block の積の和を、倍率を掛けて `sum` に足す。
    let add_block =
        |sum: float32x4_t, q: &[i8; Q8_BLOCK], x: &[i8; Q8_BLOCK], factor: f32| -> float32x4_t {
            // SAFETY: q と x は 32 個の i8 への参照である。先頭の 16 個と、次の 16 個を読む。
            let (q_low, q_high, x_low, x_high) = unsafe {
                (
                    vld1q_s8(q.as_ptr()),
                    vld1q_s8(q.as_ptr().add(16)),
                    vld1q_s8(x.as_ptr()),
                    vld1q_s8(x.as_ptr().add(16)),
                )
            };
            let products = vdotq_s32(vdotq_s32(vdupq_n_s32(0), q_low, x_low), q_high, x_high);
            vfmaq_n_f32(sum, vcvtq_f32_s32(products), factor)
        };

    // 和を 4 つに分けて持つと、前の足し算の終わりを待たずに、次の足し算を始められる。
    const GROUP: usize = 4;
    let (q_groups, q_rest) = values.as_chunks::<Q8_BLOCK>().0.as_chunks::<GROUP>();
    let (x_groups, x_rest) = x_values.as_chunks::<Q8_BLOCK>().0.as_chunks::<GROUP>();
    let (scale_groups, scale_rest) = scales.as_chunks::<GROUP>();
    let (x_scale_groups, x_scale_rest) = x_scales.as_chunks::<GROUP>();
    let mut sums = [vdupq_n_f32(0.0); GROUP];
    for ((q, x), (scale, x_scale)) in q_groups
        .iter()
        .zip(x_groups)
        .zip(scale_groups.iter().zip(x_scale_groups))
    {
        for i in 0..GROUP {
            sums[i] = add_block(sums[i], &q[i], &x[i], scale[i] * x_scale[i]);
        }
    }
    for ((q, x), (scale, x_scale)) in q_rest
        .iter()
        .zip(x_rest)
        .zip(scale_rest.iter().zip(x_scale_rest))
    {
        sums[0] = add_block(sums[0], q, x, scale * x_scale);
    }
    vaddvq_f32(vaddq_f32(
        vaddq_f32(sums[0], sums[1]),
        vaddq_f32(sums[2], sums[3]),
    ))
}

/// 行列と列の積を `out` に書く。`weight` は、`out.len()` 行、`x.len()` 列で、行ごとに並ぶ。
pub fn matvec(weight: &[f32], x: &[f32], out: &mut [f32]) {
    assert_eq!(weight.len(), out.len() * x.len());
    for (row, value) in weight.chunks_exact(x.len()).zip(out.iter_mut()) {
        *value = dot(row, x);
    }
}

/// RMS で正規化するときに掛ける値を返す。
pub fn rms_scale(x: &[f32], eps: f32) -> f32 {
    1.0 / (dot(x, x) / x.len() as f32 + eps).sqrt()
}

pub fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

pub fn silu(x: f32) -> f32 {
    x * sigmoid(x)
}

/// 一番大きい値の位置を返す。同じ値が並ぶときは、先頭の位置を返す。
pub fn argmax(x: &[f32]) -> usize {
    let mut best = 0;
    for (i, &value) in x.iter().enumerate() {
        if value > x[best] {
            best = i;
        }
    }
    best
}

/// 値を、合計が 1 の確率に変える。
pub fn softmax(x: &mut [f32]) {
    let max = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.0;
    for value in x.iter_mut() {
        *value = (*value - max).exp();
        sum += *value;
    }
    for value in x.iter_mut() {
        *value /= sum;
    }
}

/// `logits` から、`index` の位置の対数確率を返す。
pub fn log_prob(logits: &[f32], index: usize) -> f64 {
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum: f64 = logits
        .iter()
        .map(|&value| f64::from(value - max).exp())
        .sum();
    f64::from(logits[index] - max) - sum.ln()
}

/// `logits` の値が大きい順に、`count` 個までの位置と、その位置の対数確率を返す。
///
/// 同じ値が並ぶときは、先頭に近い位置を先に返す。
pub fn top_log_probs(logits: &[f32], count: usize) -> Vec<(usize, f64)> {
    let count = count.min(logits.len());
    if count == 0 {
        return Vec::new();
    }
    // 値が大きい順に並べた、位置の list。長さは `count` までである。
    let mut top: Vec<usize> = Vec::with_capacity(count + 1);
    for (index, &value) in logits.iter().enumerate() {
        if top.len() == count && value <= logits[top[count - 1]] {
            continue;
        }
        let at = top.partition_point(|&kept| logits[kept] >= value);
        top.insert(at, index);
        top.truncate(count);
    }
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum: f64 = logits
        .iter()
        .map(|&value| f64::from(value - max).exp())
        .sum();
    let log_sum = sum.ln();
    top.into_iter()
        .map(|index| (index, f64::from(logits[index] - max) - log_sum))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn table_reads_a_range_of_values_as_f32() {
        // 0x3c00 は 1.0、0xc000 は -2.0、0x3800 は 0.5 である。
        let half = Table::F16(vec![0x3c00, 0xc000, 0x3800, 0x0000]);
        assert_eq!(half.len(), 4);
        assert!(!half.is_empty());
        let mut out = vec![9.0];
        half.extend_f32(1..3, &mut out);
        assert_eq!(out, [9.0, -2.0, 0.5]);
        half.extend_f32(0..0, &mut out);
        assert_eq!(out.len(), 3);

        let plain = Table::F32(vec![1.5, -2.5, 3.5]);
        assert_eq!(plain.len(), 3);
        let mut out = Vec::new();
        plain.extend_f32(0..3, &mut out);
        assert_eq!(out, [1.5, -2.5, 3.5]);
        assert!(Table::F16(Vec::new()).is_empty());
    }

    #[test]
    fn top_log_probs_known_values() {
        let logits = [1.0, 3.0, 2.0, -1.0];
        let top = top_log_probs(&logits, 2);
        assert_eq!(top.len(), 2);
        assert_eq!((top[0].0, top[1].0), (1, 2));
        assert!((top[0].1 - log_prob(&logits, 1)).abs() < 1e-12);
        assert!((top[1].1 - log_prob(&logits, 2)).abs() < 1e-12);
        assert_eq!(top_log_probs(&logits, 0), []);
        assert_eq!(top_log_probs(&[], 3), []);
        // `count` が長さより大きいときは、すべての位置を返す。
        let all: Vec<usize> = top_log_probs(&logits, 9).iter().map(|&(i, _)| i).collect();
        assert_eq!(all, [1, 2, 0, 3]);
    }

    #[test]
    fn top_log_probs_equal_values_keep_the_first_position_first() {
        let top: Vec<usize> = top_log_probs(&[2.0, 5.0, 5.0, 2.0, 5.0], 4)
            .iter()
            .map(|&(i, _)| i)
            .collect();
        assert_eq!(top, [1, 2, 4, 0]);
    }

    proptest! {
        #[test]
        fn top_log_probs_are_sorted_and_match_log_prob(logits in values(1..40), count in 0usize..45) {
            let top = top_log_probs(&logits, count);
            prop_assert_eq!(top.len(), count.min(logits.len()));
            for pair in top.windows(2) {
                prop_assert!(logits[pair[0].0] >= logits[pair[1].0]);
                prop_assert!(pair[0].0 != pair[1].0);
            }
            for &(index, value) in &top {
                prop_assert!((value - log_prob(&logits, index)).abs() < 1e-12);
                prop_assert!(value <= 0.0);
            }
            if let Some(&(first, _)) = top.first() {
                prop_assert_eq!(first, argmax(&logits));
            }
            let mut positions: Vec<usize> = top.iter().map(|&(i, _)| i).collect();
            positions.sort_unstable();
            positions.dedup();
            prop_assert_eq!(positions.len(), top.len());
        }

        #[test]
        fn top_log_probs_of_every_position_sum_to_one(logits in values(1..40)) {
            let total: f64 = top_log_probs(&logits, logits.len()).iter().map(|&(_, v)| v.exp()).sum();
            prop_assert!((total - 1.0).abs() < 1e-9);
        }
    }

    fn values(len: impl Into<proptest::collection::SizeRange>) -> impl Strategy<Value = Vec<f32>> {
        proptest::collection::vec(-8.0f32..8.0, len)
    }

    #[test]
    fn dot_known_values() {
        assert_eq!(dot(&[], &[]), 0.0);
        assert_eq!(dot(&[1.0, 2.0, 3.0], &[4.0, -5.0, 6.0]), 12.0);
        let ones = vec![1.0f32; 100];
        assert_eq!(dot(&ones, &ones), 100.0);
    }

    proptest! {
        #[test]
        fn dot_matches_the_sum_in_f64(pair in (0usize..100).prop_flat_map(|len| (values(len), values(len)))) {
            let (a, b) = pair;
            let expected: f64 = a.iter().zip(&b).map(|(x, y)| f64::from(*x) * f64::from(*y)).sum();
            prop_assert!((f64::from(dot(&a, &b)) - expected).abs() < 1e-3);
        }

        #[test]
        fn matvec_with_one_hot_rows_selects_elements(x in values(1..40), seed in any::<u64>()) {
            let cols = x.len();
            let picks: Vec<usize> = (0..7).map(|row| (seed as usize).wrapping_mul(row + 3) % cols).collect();
            let mut weight = vec![0.0f32; picks.len() * cols];
            for (row, &pick) in picks.iter().enumerate() {
                weight[row * cols + pick] = 1.0;
            }
            let mut out = vec![0.0f32; picks.len()];
            matvec(&weight, &x, &mut out);
            for (row, &pick) in picks.iter().enumerate() {
                prop_assert_eq!(out[row], x[pick]);
            }
        }

        #[test]
        fn softmax_sums_to_one_and_keeps_the_order(mut x in values(1..50)) {
            let original = x.clone();
            softmax(&mut x);
            let sum: f32 = x.iter().sum();
            prop_assert!((sum - 1.0).abs() < 1e-4);
            prop_assert!(x.iter().all(|&p| (0.0..=1.0).contains(&p)));
            prop_assert_eq!(argmax(&x), argmax(&original));
        }

        #[test]
        fn log_prob_is_the_log_of_softmax(x in values(1..50), seed in any::<usize>()) {
            let index = seed % x.len();
            let mut probabilities = x.clone();
            softmax(&mut probabilities);
            let expected = f64::from(probabilities[index]).ln();
            prop_assert!((log_prob(&x, index) - expected).abs() < 1e-3);
        }

        #[test]
        fn rms_scale_normalizes_the_mean_square(x in values(1..64)) {
            prop_assume!(x.iter().any(|&value| value.abs() > 0.1));
            let scale = rms_scale(&x, 0.0);
            let mean_square: f32 = x.iter().map(|value| (value * scale).powi(2)).sum::<f32>() / x.len() as f32;
            prop_assert!((mean_square - 1.0).abs() < 1e-3);
        }
    }

    /// 32 個ごとの倍率と 8 bit の値から、Q8_0 の行列と、同じ値を f32 で持つ行列を作る。
    fn q8_and_f32(cols: usize, values: Vec<i8>, scales: Vec<f32>) -> (Matrix, Matrix) {
        let dense: Vec<f32> = values
            .as_chunks::<Q8_BLOCK>()
            .0
            .iter()
            .zip(&scales)
            .flat_map(|(block, scale)| block.iter().map(move |&q| scale * f32::from(q)))
            .collect();
        (
            Matrix::from_q8(cols, values, scales),
            Matrix::from_f32(cols, dense),
        )
    }

    proptest! {
        #[test]
        fn matrix_q8_gives_the_same_product_as_f32(
            blocks_per_row in 1usize..4,
            rows in 1usize..5,
            seed in proptest::collection::vec(any::<i8>(), 32 * 3 * 4),
            scale_seed in proptest::collection::vec(0.001f32..0.1, 3 * 4),
            x_seed in proptest::collection::vec(-4.0f32..4.0, 32 * 3),
        ) {
            let cols = blocks_per_row * Q8_BLOCK;
            let values = seed[..rows * cols].to_vec();
            let scales = scale_seed[..rows * blocks_per_row].to_vec();
            let x = &x_seed[..cols];
            let (q8, dense) = q8_and_f32(cols, values, scales);
            prop_assert_eq!(q8.rows(), rows);
            let mut from_q8 = vec![0.0f32; rows];
            let mut from_dense = vec![0.0f32; rows];
            q8.apply(x, &mut from_q8);
            dense.apply(x, &mut from_dense);
            // 列を 8 bit にするときの丸めは、1 個あたり最大で「32 個の中の絶対値の最大 ÷ 254」である。
            for (row, (a, b)) in from_q8.iter().zip(&from_dense).enumerate() {
                let weights = dense.row(row);
                let bound: f32 = weights
                    .as_chunks::<Q8_BLOCK>().0.iter()
                    .zip(x.as_chunks::<Q8_BLOCK>().0.iter())
                    .map(|(w, x)| {
                        let max = x.iter().fold(0.0f32, |max, value| max.max(value.abs()));
                        w.iter().map(|w| w.abs()).sum::<f32>() * max / 254.0
                    })
                    .sum();
                prop_assert!((a - b).abs() <= bound * 1.01 + 1e-3, "{} と {} の差が {} を超えた", a, b, bound);
            }
            for row in 0..rows {
                prop_assert_eq!(q8.row(row), dense.row(row));
            }
            let tail = q8.rows_range(rows - 1, 1);
            prop_assert_eq!(tail.rows(), 1);
            prop_assert_eq!(tail.row(0), dense.row(rows - 1));
        }
    }

    proptest! {
        #[test]
        fn dot_q8_gives_the_same_value_as_the_portable_implementation(
            blocks in 0usize..12,
            values in proptest::collection::vec(any::<i8>(), 32 * 12),
            x_values in proptest::collection::vec(-127i8..=127, 32 * 12),
            scales in proptest::collection::vec(0.0f32..0.1, 12),
            x_scales in proptest::collection::vec(0.0f32..0.1, 12),
        ) {
            let len = blocks * Q8_BLOCK;
            let fast = dot_q8(&values[..len], &scales[..blocks], &x_values[..len], &x_scales[..blocks]);
            let portable = dot_q8_portable(&values[..len], &scales[..blocks], &x_values[..len], &x_scales[..blocks]);
            prop_assert!((fast - portable).abs() <= portable.abs() * 1e-4 + 1e-3, "{} と {} が違う", fast, portable);
        }
    }

    #[test]
    fn quantize_scales_each_block_by_its_largest_value() {
        let mut x = vec![0.5f32; 64];
        x[3] = -2.0;
        x[40] = 127.0;
        x[41] = -63.5;
        let (values, scales) = quantize(&x);
        assert_eq!(scales, [2.0 / 127.0, 1.0]);
        assert_eq!(values[3], -127);
        assert_eq!(values[0], 32);
        assert_eq!(values[40], 127);
        // 63.5 は、偶数の 64 に丸める。0.5 も、偶数の 0 に丸める。
        assert_eq!(values[41], -64);
        assert_eq!(values[32], 0);
        // 全部が 0 の列は、0 のままにする。
        let (values, scales) = quantize(&[0.0; 32]);
        assert!(values.iter().all(|&value| value == 0) && scales == [0.0]);
    }

    #[test]
    fn matrix_q8_known_values() {
        let mut values = vec![1i8; 64];
        values[0] = -128;
        values[63] = 127;
        let matrix = Matrix::from_q8(32, values, vec![0.5, 2.0]);
        // 絶対値の最大が 127 の列は、8 bit の整数にしても値が変わらない。
        let mut x = vec![1.0f32; 32];
        x[0] = 127.0;
        let mut out = [0.0f32; 2];
        matrix.apply(&x, &mut out);
        // 1 行目は 0.5 × (-128 × 127 + 31)、2 行目は 2 × (127 + 30 + 127)。
        assert_eq!(out, [-8112.5, 568.0]);
        assert_eq!(matrix.row(1)[31], 254.0);
    }

    #[test]
    fn argmax_returns_the_first_of_equal_values() {
        assert_eq!(argmax(&[1.0, 3.0, 3.0, 2.0]), 1);
        assert_eq!(argmax(&[-1.0]), 0);
        assert_eq!(argmax(&[0.0, 0.0]), 0);
    }

    #[test]
    fn sigmoid_and_silu_known_values() {
        assert_eq!(sigmoid(0.0), 0.5);
        assert!((sigmoid(2.0) - 0.880_797).abs() < 1e-6);
        assert!(sigmoid(-100.0) >= 0.0 && sigmoid(-100.0) < 1e-30);
        assert_eq!(sigmoid(100.0), 1.0);
        assert_eq!(silu(0.0), 0.0);
        assert!((silu(1.0) - 0.731_058_6).abs() < 1e-6);
    }
}
