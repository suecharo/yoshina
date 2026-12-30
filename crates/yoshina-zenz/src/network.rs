//! zenz-v3.5-xsmall の計算。
//!
//! 構造の名前は zenz-hc4 である。token を 1 つずつ受け取り、次の token の logits を返す。
//!
//! - residual を 4 本持つ。層の中の計算（attention と FFN）の前に、4 本を重み付きで 1 本にまとめる。
//!   計算の結果は、4 本のそれぞれに、重みを掛けて足す
//! - Engram を持つ層は、直前の数個の token の hash で表を引き、引いた値を attention の入力に足す
//! - expert を持つ層は、FFN の重みを、複数の expert から 1 つ選ぶ

use crate::gguf::{Gguf, GgufError, TensorInfo};
use crate::linalg::{Matrix, Table, argmax, dot, matvec, rms_scale, sigmoid, silu, softmax};

const ARCHITECTURE: &str = "zenz-hc4";
/// residual の本数。
const STREAMS: usize = 4;
/// Engram が、3 つの表から引く値の幅。
const ENGRAM_WIDTHS: [usize; 3] = [32, 16, 16];
/// Engram の、表から引いた値を足すかを決める計算の幅。
const ENGRAM_GATE_WIDTH: usize = 32;
/// Engram の計算で使う、正規化の eps。
const ENGRAM_EPS: f32 = 1e-6;
/// Engram の hash が特別に扱う、U+EE01（表記の開始を表す文字）の 3 つの token。UTF-8 の byte 列の、後ろからの順である。
pub(crate) const ENGRAM_MARKER: [u32; 3] = [203, 120, 172];
const ENGRAM_SALTS: [u32; 3] = [0x85eb_ca77, 0xc2b2_ae3d, 0x27d4_eb2f];
const ROPE_BASE: f32 = 10000.0;

fn format_error<T>(message: impl Into<String>) -> Result<T, GgufError> {
    Err(GgufError::Format(message.into()))
}

/// 4 本の residual の、読むときの重みと、書くときの重みを作る層。
struct Router {
    /// 8 行、`STREAMS × n_embd` 列。
    weight: Vec<f32>,
    bias: Vec<f32>,
}

struct Expert {
    gate: Matrix,
    up: Matrix,
    down: Matrix,
}

enum Ffn {
    Dense(Expert),
    /// `chooser` は、expert の数の行を持つ。値が一番大きい行の expert を使う。
    Experts {
        chooser: Vec<f32>,
        experts: Vec<Expert>,
    },
}

struct Engram {
    /// 3 つの表。表ごとに、行の数は 2 の累乗である。token ごとに、表ごとの 1 行だけを引く。
    tables: [Table; 3],
    value: Vec<f32>,
    query: Vec<f32>,
    key: Vec<f32>,
}

struct Layer {
    attn_router: Router,
    ffn_router: Router,
    attn_norm: Vec<f32>,
    ffn_norm: Vec<f32>,
    query: Matrix,
    key: Matrix,
    value: Matrix,
    output: Matrix,
    ffn: Ffn,
    engram: Option<Engram>,
}

/// zenz-v3.5-xsmall の重み。
pub struct Network {
    n_vocab: usize,
    n_embd: usize,
    n_ctx: usize,
    n_head: usize,
    n_head_kv: usize,
    head_dim: usize,
    n_ff: usize,
    eps: f32,
    token_embd: Matrix,
    output_norm: Vec<f32>,
    layers: Vec<Layer>,
}

/// 計算の途中の状態。ここまでに渡した token と、token ごとの attention の key と value を持つ。
#[derive(Clone, Default)]
pub struct State {
    tokens: Vec<u32>,
    /// 層ごとの key。token ごとに `n_head_kv × head_dim` 個の値が並ぶ。
    keys: Vec<Vec<f32>>,
    values: Vec<Vec<f32>>,
}

impl State {
    /// ここまでに渡した token の数を返す。
    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    /// 先頭の `len` 個の token までを渡した状態を返す。`len` が token の数より大きいときは、全体を返す。
    ///
    /// token ごとの key と value は、その token より前の token だけで決まる。
    /// 先頭の部分を取り出した状態は、そこで止めた状態と同じである。
    pub fn prefix(&self, len: usize) -> State {
        let len = len.min(self.tokens.len());
        let cut = |layer: &Vec<f32>| {
            // token ごとの値の数。
            let width = layer.len().checked_div(self.tokens.len()).unwrap_or(0);
            layer[..len * width].to_vec()
        };
        State {
            tokens: self.tokens[..len].to_vec(),
            keys: self.keys.iter().map(cut).collect(),
            values: self.values.iter().map(cut).collect(),
        }
    }
}

/// Engram の 3 つの表の、引く行を返す。
///
/// `tokens` は、今の token までの列である。`pad` は、列の先頭より前の位置に置く値である。
/// `masks` は、表ごとの、行の数から 1 を引いた値である。
///
/// U+EE01 は 3 つの token になる。hash は、U+EE01 の 3 つの token を飛ばして、その前の token を使う。
pub fn engram_slots(tokens: &[u32], pad: u32, masks: [u32; 3]) -> [u32; 3] {
    let at = |lag: usize| match tokens.len().checked_sub(lag + 1) {
        Some(index) => tokens[index],
        None => pad,
    };
    let marker = |lag: usize| (0..3).all(|i| at(lag + i) == ENGRAM_MARKER[i]);
    let mut recent = marker(0);
    let mut hash = (at(if recent { 3 } else { 0 }).wrapping_add(1)).wrapping_mul(0x9e37_79b1);
    let mut slots = [0u32; 3];
    for lag in 1..=3 {
        recent = recent || marker(lag);
        let token = at(lag + if recent { 3 } else { 0 });
        hash ^= token.wrapping_add(1).wrapping_mul(ENGRAM_SALTS[lag - 1]);
        let mixed = (hash ^ (hash >> 16)).wrapping_mul(0x7feb_352d);
        slots[lag - 1] = (mixed ^ (mixed >> 15)) & masks[lag - 1];
    }
    slots
}

/// 位置を表す回転を、head ごとに掛ける。隣り合う 2 つの値を 1 組として回す。
fn rotate(x: &mut [f32], head_dim: usize, cos: &[f32], sin: &[f32]) {
    for head in x.chunks_exact_mut(head_dim) {
        for (pair, (cos, sin)) in head
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(cos.iter().zip(sin))
        {
            let (a, b) = (pair[0], pair[1]);
            pair[0] = a * cos - b * sin;
            pair[1] = a * sin + b * cos;
        }
    }
}

impl Router {
    /// 4 本の residual を 1 本にまとめる。まとめた値と、書くときの重みを返す。
    fn read(&self, streams: &[f32], n_embd: usize, eps: f32) -> (Vec<f32>, [f32; STREAMS]) {
        let scale = rms_scale(streams, eps);
        let mut gates = [0.0f32; 2 * STREAMS];
        matvec(&self.weight, streams, &mut gates);
        for (gate, bias) in gates.iter_mut().zip(&self.bias) {
            *gate = *gate * scale + bias;
        }
        let (read, write) = gates.split_at_mut(STREAMS);
        softmax(read);
        let mut mixed = vec![0.0f32; n_embd];
        for (stream, weight) in streams.chunks_exact(n_embd).zip(read.iter()) {
            for (out, value) in mixed.iter_mut().zip(stream) {
                *out += weight * value;
            }
        }
        let mut write_gates = [0.0f32; STREAMS];
        for (out, gate) in write_gates.iter_mut().zip(write.iter()) {
            *out = 2.0 * sigmoid(*gate);
        }
        (mixed, write_gates)
    }
}

/// 計算の結果を、4 本の residual に、重みを掛けて足す。
fn write_streams(streams: &mut [f32], gates: &[f32; STREAMS], delta: &[f32]) {
    for (stream, gate) in streams.chunks_exact_mut(delta.len()).zip(gates) {
        for (out, value) in stream.iter_mut().zip(delta) {
            *out += gate * value;
        }
    }
}

fn normalize(x: &[f32], weight: &[f32], eps: f32) -> Vec<f32> {
    let scale = rms_scale(x, eps);
    x.iter()
        .zip(weight)
        .map(|(value, weight)| value * scale * weight)
        .collect()
}

impl Expert {
    fn apply(&self, x: &[f32], n_ff: usize) -> Vec<f32> {
        let mut gate = vec![0.0f32; n_ff];
        let mut up = vec![0.0f32; n_ff];
        self.gate.apply(x, &mut gate);
        self.up.apply(x, &mut up);
        for (gate, up) in gate.iter_mut().zip(&up) {
            *gate = silu(*gate) * up;
        }
        let mut out = vec![0.0f32; x.len()];
        self.down.apply(&gate, &mut out);
        out
    }
}

impl Ffn {
    fn apply(&self, x: &[f32], n_ff: usize) -> Vec<f32> {
        match self {
            Ffn::Dense(expert) => expert.apply(x, n_ff),
            Ffn::Experts { chooser, experts } => {
                let mut scores = vec![0.0f32; experts.len()];
                matvec(chooser, x, &mut scores);
                experts[argmax(&scores)].apply(x, n_ff)
            }
        }
    }
}

impl Engram {
    /// 表から引いた値を、`hidden` に足す。
    fn apply(&self, hidden: &mut [f32], tokens: &[u32], pad: u32) {
        let masks = [0, 1, 2].map(|i| (self.tables[i].len() / ENGRAM_WIDTHS[i] - 1) as u32);
        let slots = engram_slots(tokens, pad, masks);
        let mut memory = Vec::with_capacity(ENGRAM_WIDTHS.iter().sum());
        for ((table, width), slot) in self.tables.iter().zip(ENGRAM_WIDTHS).zip(slots) {
            let start = slot as usize * width;
            table.extend_f32(start..start + width, &mut memory);
        }
        let mut value = vec![0.0f32; hidden.len()];
        matvec(&self.value, &memory, &mut value);
        let mut query = [0.0f32; ENGRAM_GATE_WIDTH];
        let mut key = [0.0f32; ENGRAM_GATE_WIDTH];
        matvec(&self.query, hidden, &mut query);
        matvec(&self.key, &memory, &mut key);
        let score = dot(&query, &key) * rms_scale(&query, ENGRAM_EPS) * rms_scale(&key, ENGRAM_EPS)
            / (ENGRAM_GATE_WIDTH as f32).sqrt();
        let gain = 2.0 * sigmoid(score);
        for (out, value) in hidden.iter_mut().zip(&value) {
            *out += value * gain;
        }
    }
}

impl Network {
    /// GGUF から重みを読み込む。
    pub fn load(gguf: &Gguf) -> Result<Self, GgufError> {
        let architecture = gguf.string("general.architecture")?;
        if architecture != ARCHITECTURE {
            return format_error(format!("構造 {architecture} には対応していない"));
        }
        let key = |name: &str| format!("{ARCHITECTURE}.{name}");
        let n_layer = gguf.unsigned(&key("block_count"))?;
        let n_ctx = gguf.unsigned(&key("context_length"))?;
        let n_embd = gguf.unsigned(&key("embedding_length"))?;
        let n_ff = gguf.unsigned(&key("feed_forward_length"))?;
        let n_head = gguf.unsigned(&key("attention.head_count"))?;
        let n_head_kv = gguf.unsigned(&key("attention.head_count_kv"))?;
        let head_dim = gguf.unsigned(&key("attention.key_length"))?;
        let n_vocab = gguf.unsigned(&key("vocab_size"))?;
        let eps = gguf.float(&key("attention.layer_norm_rms_epsilon"))? as f32;
        let n_expert = gguf.unsigned(&key("expert_count")).unwrap_or(0);

        let consistent = n_layer > 0
            && n_ctx > 0
            && n_embd > 0
            && n_ff > 0
            && n_vocab > 0
            && n_head_kv > 0
            && n_head >= n_head_kv
            && n_head % n_head_kv == 0
            && head_dim > 0
            && head_dim % 2 == 0
            && u32::try_from(n_vocab).is_ok();
        if !consistent {
            return format_error("model の設定の値が合わない");
        }
        let q_dim = match n_head.checked_mul(head_dim) {
            Some(q_dim) => q_dim,
            None => return format_error("model の設定の値が大きすぎる"),
        };
        let kv_dim = n_head_kv * head_dim;
        let stream_dim = match STREAMS.checked_mul(n_embd) {
            Some(stream_dim) => stream_dim,
            None => return format_error("model の設定の値が大きすぎる"),
        };

        let token_embd = gguf.matrix("token_embd.weight", &[n_embd, n_vocab])?;
        let output_norm = gguf.tensor("output_norm.weight", &[n_embd])?;

        let mut layers = Vec::new();
        for index in 0..n_layer {
            let name = |suffix: &str| format!("blk.{index}.{suffix}");
            let router = |prefix: &str| -> Result<Router, GgufError> {
                Ok(Router {
                    weight: gguf.tensor(
                        &name(&format!("{prefix}.weight")),
                        &[stream_dim, 2 * STREAMS],
                    )?,
                    bias: gguf.tensor(&name(&format!("{prefix}.bias")), &[2 * STREAMS])?,
                })
            };

            let ffn = if gguf.tensor_info(&name("ffn_gate_inp.weight")).is_some() {
                if n_expert == 0 {
                    return format_error("expert の数の設定が無い");
                }
                let chooser = gguf.tensor(&name("ffn_gate_inp.weight"), &[n_embd, n_expert])?;
                let gate = gguf.matrix(&name("ffn_gate_exps.weight"), &[n_embd, n_ff, n_expert])?;
                let up = gguf.matrix(&name("ffn_up_exps.weight"), &[n_embd, n_ff, n_expert])?;
                let down = gguf.matrix(&name("ffn_down_exps.weight"), &[n_ff, n_embd, n_expert])?;
                let experts = (0..n_expert)
                    .map(|i| Expert {
                        gate: gate.rows_range(i * n_ff, n_ff),
                        up: up.rows_range(i * n_ff, n_ff),
                        down: down.rows_range(i * n_embd, n_embd),
                    })
                    .collect();
                Ffn::Experts { chooser, experts }
            } else {
                Ffn::Dense(Expert {
                    gate: gguf.matrix(&name("ffn_gate.weight"), &[n_embd, n_ff])?,
                    up: gguf.matrix(&name("ffn_up.weight"), &[n_embd, n_ff])?,
                    down: gguf.matrix(&name("ffn_down.weight"), &[n_ff, n_embd])?,
                })
            };

            let engram = if gguf.tensor_info(&name("engram_table2.weight")).is_some() {
                let table = |order: usize| -> Result<Table, GgufError> {
                    let tensor = name(&format!("engram_table{}.weight", order + 2));
                    let width = ENGRAM_WIDTHS[order];
                    match gguf.tensor_info(&tensor) {
                        Some(TensorInfo { dims, .. })
                            if dims.len() == 2
                                && dims[0] == width
                                && dims[1].is_power_of_two()
                                && u32::try_from(dims[1]).is_ok() =>
                        {
                            gguf.table(&tensor, dims)
                        }
                        _ => format_error(format!("tensor {tensor} の形が合わない")),
                    }
                };
                let memory: usize = ENGRAM_WIDTHS.iter().sum();
                Some(Engram {
                    tables: [table(0)?, table(1)?, table(2)?],
                    value: gguf.tensor(&name("engram_value.weight"), &[memory, n_embd])?,
                    query: gguf
                        .tensor(&name("engram_query.weight"), &[n_embd, ENGRAM_GATE_WIDTH])?,
                    key: gguf.tensor(&name("engram_key.weight"), &[memory, ENGRAM_GATE_WIDTH])?,
                })
            } else {
                None
            };

            layers.push(Layer {
                attn_router: router("hc_attn_router")?,
                ffn_router: router("hc_ffn_router")?,
                attn_norm: gguf.tensor(&name("attn_norm.weight"), &[n_embd])?,
                ffn_norm: gguf.tensor(&name("ffn_norm.weight"), &[n_embd])?,
                query: gguf.matrix(&name("attn_q.weight"), &[n_embd, q_dim])?,
                key: gguf.matrix(&name("attn_k.weight"), &[n_embd, kv_dim])?,
                value: gguf.matrix(&name("attn_v.weight"), &[n_embd, kv_dim])?,
                output: gguf.matrix(&name("attn_output.weight"), &[q_dim, n_embd])?,
                ffn,
                engram,
            });
        }

        Ok(Network {
            n_vocab,
            n_embd,
            n_ctx,
            n_head,
            n_head_kv,
            head_dim,
            n_ff,
            eps,
            token_embd,
            output_norm,
            layers,
        })
    }

    /// 語彙の token の数を返す。
    pub fn vocab_size(&self) -> usize {
        self.n_vocab
    }

    /// 一度に扱える token の数の上限を返す。
    pub fn context_length(&self) -> usize {
        self.n_ctx
    }

    /// 空の状態を作る。
    pub fn new_state(&self) -> State {
        State {
            tokens: Vec::new(),
            keys: vec![Vec::new(); self.layers.len()],
            values: vec![Vec::new(); self.layers.len()],
        }
    }

    /// token を 1 つ渡して、状態を進める。
    ///
    /// `logits` を渡すと、次の token の logits を書く。長さは、語彙の token の数である。
    ///
    /// # Panics
    ///
    /// `token` が語彙の外にあるときと、状態がすでに上限の数の token を持つときに panic する。
    pub fn step(&self, state: &mut State, token: u32, logits: Option<&mut [f32]>) {
        assert!((token as usize) < self.n_vocab, "token が語彙の外にある");
        assert!(state.tokens.len() < self.n_ctx, "token の数が上限を超えた");
        let position = state.tokens.len();
        state.tokens.push(token);

        let half = self.head_dim / 2;
        let mut cos = vec![0.0f32; half];
        let mut sin = vec![0.0f32; half];
        let theta_scale = ROPE_BASE.powf(-2.0 / self.head_dim as f32);
        let mut theta = position as f32;
        for (cos, sin) in cos.iter_mut().zip(sin.iter_mut()) {
            *cos = theta.cos();
            *sin = theta.sin();
            theta *= theta_scale;
        }

        let mut streams = self.token_embd.row(token as usize).repeat(STREAMS);
        for (index, layer) in self.layers.iter().enumerate() {
            let (mut hidden, write) = layer.attn_router.read(&streams, self.n_embd, self.eps);
            if let Some(engram) = &layer.engram {
                engram.apply(&mut hidden, &state.tokens, self.n_vocab as u32);
            }
            let normalized = normalize(&hidden, &layer.attn_norm, self.eps);
            let attended = self.attention(
                layer,
                &normalized,
                &mut state.keys[index],
                &mut state.values[index],
                &cos,
                &sin,
            );
            write_streams(&mut streams, &write, &attended);

            let (hidden, write) = layer.ffn_router.read(&streams, self.n_embd, self.eps);
            let normalized = normalize(&hidden, &layer.ffn_norm, self.eps);
            let delta = layer.ffn.apply(&normalized, self.n_ff);
            write_streams(&mut streams, &write, &delta);
        }

        if let Some(logits) = logits {
            let mut mean = vec![0.0f32; self.n_embd];
            for stream in streams.chunks_exact(self.n_embd) {
                for (out, value) in mean.iter_mut().zip(stream) {
                    *out += value / STREAMS as f32;
                }
            }
            let normalized = normalize(&mean, &self.output_norm, self.eps);
            self.token_embd.apply(&normalized, logits);
        }
    }

    /// 今の token の key と value を `keys` と `values` に足して、ここまでの token への attention を計算する。
    fn attention(
        &self,
        layer: &Layer,
        x: &[f32],
        keys: &mut Vec<f32>,
        values: &mut Vec<f32>,
        cos: &[f32],
        sin: &[f32],
    ) -> Vec<f32> {
        let head_dim = self.head_dim;
        let kv_dim = self.n_head_kv * head_dim;
        let mut query = vec![0.0f32; self.n_head * head_dim];
        layer.query.apply(x, &mut query);
        rotate(&mut query, head_dim, cos, sin);

        let start = keys.len();
        keys.resize(start + kv_dim, 0.0);
        layer.key.apply(x, &mut keys[start..]);
        rotate(&mut keys[start..], head_dim, cos, sin);
        values.resize(start + kv_dim, 0.0);
        layer.value.apply(x, &mut values[start..]);

        // key と value の head は、query の head より少ない。続きの番号の query の head が、同じ head を使う。
        let group = self.n_head / self.n_head_kv;
        let scale = 1.0 / (head_dim as f32).sqrt();
        let count = keys.len() / kv_dim;
        let mut scores = vec![0.0f32; count];
        let mut mixed = vec![0.0f32; self.n_head * head_dim];
        for (head, (query, out)) in query
            .chunks_exact(head_dim)
            .zip(mixed.chunks_exact_mut(head_dim))
            .enumerate()
        {
            let offset = head / group * head_dim;
            for (score, key) in scores.iter_mut().zip(keys.chunks_exact(kv_dim)) {
                *score = dot(query, &key[offset..offset + head_dim]) * scale;
            }
            softmax(&mut scores);
            for (score, value) in scores.iter().zip(values.chunks_exact(kv_dim)) {
                for (out, value) in out.iter_mut().zip(&value[offset..offset + head_dim]) {
                    *out += score * value;
                }
            }
        }
        let mut result = vec![0.0f32; self.n_embd];
        layer.output.apply(&mixed, &mut result);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const PAD: u32 = 6000;
    const MASKS: [u32; 3] = [131_071, 524_287, 262_143];

    #[test]
    fn engram_slots_known_values() {
        // 期待する値は、model の定義（PyTorch）の slots の計算を、Python の整数で書き直して求めた。
        assert_eq!(engram_slots(&[], PAD, MASKS), [114_855, 228_912, 65_847]);
        assert_eq!(engram_slots(&[300], PAD, MASKS), [7_512, 361_422, 137_186]);
        assert_eq!(
            engram_slots(&[300, 259], PAD, MASKS),
            [10_598, 402_106, 144_674]
        );
        assert_eq!(
            engram_slots(&[300, 259, 260, 1000, 3000, 5999, 4, 5], PAD, MASKS),
            [68_248, 17_105, 189_756]
        );
        assert_eq!(
            engram_slots(&[5999; 9], PAD, MASKS),
            [62_222, 271_023, 80_407]
        );
    }

    #[test]
    fn engram_slots_skip_the_marker_tokens() {
        // U+EE01 の 3 つの token（172、120、203）の直後の位置は、U+EE01 が無い列と同じ行を引く。
        assert_eq!(
            engram_slots(&[300, 259, 172, 120, 203], PAD, MASKS),
            engram_slots(&[300, 259], PAD, MASKS)
        );
        assert_eq!(
            engram_slots(&[172, 120, 203], PAD, MASKS),
            engram_slots(&[], PAD, MASKS)
        );
        // U+EE01 の数個後の位置。
        assert_eq!(
            engram_slots(&[300, 259, 172, 120, 203, 260], PAD, MASKS),
            [16_909, 448_477, 215_564]
        );
        assert_eq!(
            engram_slots(&[300, 259, 172, 120, 203, 260, 1000], PAD, MASKS),
            [10_275, 125_941, 97_250]
        );
    }

    proptest! {
        #[test]
        fn engram_slots_stay_inside_the_tables(tokens in proptest::collection::vec(0u32..6000, 0..20)) {
            let slots = engram_slots(&tokens, PAD, MASKS);
            for (slot, mask) in slots.iter().zip(MASKS) {
                prop_assert!(*slot <= mask);
            }
        }

        #[test]
        fn engram_slots_depend_only_on_the_last_seven_tokens(
            head in proptest::collection::vec(0u32..6000, 0..10),
            tail in proptest::collection::vec(0u32..6000, 7),
        ) {
            let padded: Vec<u32> = std::iter::repeat_n(PAD, 7).chain(tail.iter().copied()).collect();
            let full: Vec<u32> = head.iter().chain(&tail).copied().collect();
            prop_assert_eq!(engram_slots(&full, PAD, MASKS), engram_slots(&padded, PAD, MASKS));
        }
    }

    #[test]
    fn rotate_position_zero_keeps_values_and_quarter_turn_swaps_pairs() {
        let mut x = [1.0, 2.0, 3.0, 4.0];
        rotate(&mut x, 4, &[1.0, 1.0], &[0.0, 0.0]);
        assert_eq!(x, [1.0, 2.0, 3.0, 4.0]);
        rotate(&mut x, 4, &[0.0, 0.0], &[1.0, 1.0]);
        assert_eq!(x, [-2.0, 1.0, -4.0, 3.0]);
    }

    #[test]
    fn write_streams_adds_the_delta_with_each_gate() {
        let mut streams = vec![0.0f32; 8];
        write_streams(&mut streams, &[1.0, 0.0, 2.0, -1.0], &[1.0, 10.0]);
        assert_eq!(streams, [1.0, 10.0, 0.0, 0.0, 2.0, 20.0, -1.0, -10.0]);
    }

    #[test]
    fn router_with_zero_weight_reads_the_mean_and_writes_one() {
        let router = Router {
            weight: vec![0.0; 8 * 8],
            bias: vec![0.0; 8],
        };
        let streams = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
        let (mixed, write) = router.read(&streams, 2, 1e-6);
        assert_eq!(mixed, [4.0, 5.0]);
        assert_eq!(write, [1.0; 4]);
    }

    #[test]
    fn router_bias_selects_one_stream() {
        let mut bias = vec![0.0; 8];
        bias[2] = 100.0;
        let router = Router {
            weight: vec![0.0; 8 * 8],
            bias,
        };
        let streams = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
        let (mixed, _) = router.read(&streams, 2, 1e-6);
        assert_eq!(mixed, [5.0, 6.0]);
    }
}
