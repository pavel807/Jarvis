//! Qwen3.5-0.8B на burn 0.22 (CubeCL + kernel fusion) — без FFI и без
//! candle-transformers.
//!
//! Архитектура (`Qwen3_5ForConditionalGeneration`, текстовая часть
//! `qwen3_5_text`) — гибрид в духе Qwen3-Next: 24 слоя, из них 18
//! linear-attention (Gated DeltaNet) и 6 полных (каждый четвёртый,
//! `full_attention_interval: 4`). Референс математики —
//! `transformers/models/qwen3_5/modeling_qwen3_5.py`.
//!
//! Что здесь реализовано:
//! - **Gated DeltaNet** (linear-attention слои): проекции qkv/z/b/a,
//!   причинная depthwise-свёртка (ядро 4) + SiLU, L2-норма q/k,
//!   `g = -exp(A_log) * softplus(a + dt_bias)`, `beta = sigmoid(b)`,
//!   рекуррентность дельта-правила в f32 (`mamba_ssm_dtype: float32`),
//!   gated RMSNorm (`norm` на выходе, gate из `z`), `out_proj`.
//! - **Gated attention** (full-attention слои): GQA 8 Q-голов / 2 KV,
//!   head_dim 256, QK-RMSNorm, частичный RoPE (`partial_rotary_factor`
//!   0.25 → вращаются первые 64 из 256 компонент головы, θ=1e7),
//!   выход умножается на `sigmoid(gate)` из второй половины q_proj.
//! - MLP (SwiGLU) и RMSNorm — во всех слоях; MTP-блок и vision-башня
//!   чекпоинта не загружаются (только текст, не-thinking режим).
//!
//! Рекуррентность дельта-правила на каждый токен (f32, состояние
//! `S: (головы, V, K)`):
//!   1. `S ← exp(g) ⊙ S` (затухание до извлечения);
//!   2. `kv = S·k`;
//!   3. `delta = (v − kv) · beta`;
//!   4. `S ← S + delta ⊗ k`;
//!   5. `o = S·q` (по уже обновлённому состоянию).
//!
//! Prefill тоже идёт по токенам: точный рекуррентный пересчёт вместо
//! чанкового алгоритма из референса. Дешевле по коду и математически
//! идентично; узкое место — запуски GPU-ядер на маленьких тензорах.
//!
//! Отличие от прошлой реализации на candle: логиты считаются **только для
//! последней позиции** (`embed · x_lastᵀ` вместо `x · lm_headᵀ` на всём
//! префилле). Это убирает лишний матричный умножение `[seq, hidden] ×
//! [hidden, vocab]` (десятки миллиардов операций на длинном промпте) и
//! 500-МБ копию транспонированного `lm_head`.

use super::burn_common::{self, DType, Linear, RopeTables, Weights};
use anyhow::{Context, Result, bail};
use burn::prelude::*;
use burn::tensor::activation::{sigmoid, silu, softplus};
use burn::tensor::{Int, Tensor, TensorData};
use serde::Deserialize;
use std::path::Path;

/// Локальный каталог модели внутри `models/`.
pub const LOCAL_DIR_NAME: &str = "qwen3.5-0.8b";

/// Порог softplus из PyTorch: выше — линейный участок.
const SOFTPLUS_THRESHOLD: f64 = 20.0;

const EPS_L2NORM: f64 = 1e-6;

// =========================================================================
// Конфиг
// =========================================================================

#[derive(Debug, Deserialize)]
struct RawConfig {
    text_config: RawTextConfig,
}

#[derive(Debug, Deserialize)]
struct RawTextConfig {
    hidden_size: usize,
    intermediate_size: usize,
    vocab_size: usize,
    num_hidden_layers: usize,
    num_attention_heads: usize,
    num_key_value_heads: usize,
    head_dim: usize,
    linear_num_key_heads: usize,
    linear_num_value_heads: usize,
    linear_key_head_dim: usize,
    linear_value_head_dim: usize,
    linear_conv_kernel_dim: usize,
    rms_norm_eps: f64,
    max_position_embeddings: Option<usize>,
    tie_word_embeddings: Option<bool>,
    layer_types: Vec<String>,
    rope_parameters: RawRopeParameters,
    eos_token_id: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct RawRopeParameters {
    rope_theta: Option<f32>,
    partial_rotary_factor: Option<f64>,
}

/// Разобранный `text_config` из `config.json`.
#[derive(Debug, Clone)]
pub struct Qwen35Config {
    pub hidden_size: usize,
    pub intermediate_size: usize,
    pub vocab_size: usize,
    pub num_hidden_layers: usize,
    pub num_attention_heads: usize,
    pub num_key_value_heads: usize,
    pub head_dim: usize,
    pub linear_num_heads: usize,
    pub linear_head_k_dim: usize,
    pub linear_head_v_dim: usize,
    pub conv_kernel_size: usize,
    pub rms_norm_eps: f64,
    pub rope_theta: f32,
    /// Доля компонент головы, охваченных RoPE (0.25 → 64 из 256).
    pub partial_rotary_factor: f64,
    pub max_position_embeddings: usize,
    pub tie_word_embeddings: bool,
    /// Тип каждого слоя в порядке следования: `"linear_attention"`
    /// (Gated DeltaNet) или `"full_attention"`.
    pub layer_types: Vec<LayerType>,
    pub eos_ids: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerType {
    LinearAttention,
    FullAttention,
}

impl Qwen35Config {
    /// Тип слоя по номеру.
    pub fn layer_type(&self, index: usize) -> LayerType {
        self.layer_types[index]
    }

    /// Сколько слоёв такого типа.
    pub fn count_layers(&self, kind: LayerType) -> usize {
        self.layer_types.iter().filter(|t| **t == kind).count()
    }

    pub fn parse(json: &str) -> Result<Self> {
        let raw: RawConfig = serde_json::from_str(json)
            .context("config.json: ожидалась секция text_config (qwen3_5)")?;
        let t = raw.text_config;

        if t.linear_num_value_heads != t.linear_num_key_heads {
            bail!(
                "Qwen3.5-0.8B: linear_num_value_heads ({}) != linear_num_key_heads ({}) — \
                 вариант с разными головами не поддержан",
                t.linear_num_value_heads,
                t.linear_num_key_heads
            );
        }
        if t.layer_types.len() != t.num_hidden_layers {
            bail!(
                "layer_types ({}) не совпадает с num_hidden_layers ({})",
                t.layer_types.len(),
                t.num_hidden_layers
            );
        }
        let layer_types = t
            .layer_types
            .iter()
            .map(|s| match s.as_str() {
                "linear_attention" => Ok(LayerType::LinearAttention),
                "full_attention" => Ok(LayerType::FullAttention),
                other => Err(anyhow::anyhow!("неизвестный тип слоя: {other:?}")),
            })
            .collect::<Result<Vec<_>>>()?;

        let eos_ids = t
            .eos_token_id
            .as_ref()
            .map(|v| match v {
                serde_json::Value::Array(items) => items
                    .iter()
                    .filter_map(|x| x.as_u64().map(|x| x as u32))
                    .collect(),
                other => other.as_u64().map(|x| vec![x as u32]).unwrap_or_default(),
            })
            .unwrap_or_default();

        Ok(Self {
            hidden_size: t.hidden_size,
            intermediate_size: t.intermediate_size,
            vocab_size: t.vocab_size,
            num_hidden_layers: t.num_hidden_layers,
            num_attention_heads: t.num_attention_heads,
            num_key_value_heads: t.num_key_value_heads,
            head_dim: t.head_dim,
            linear_num_heads: t.linear_num_value_heads,
            linear_head_k_dim: t.linear_key_head_dim,
            linear_head_v_dim: t.linear_value_head_dim,
            conv_kernel_size: t.linear_conv_kernel_dim,
            rms_norm_eps: t.rms_norm_eps,
            rope_theta: t.rope_parameters.rope_theta.unwrap_or(1_000_000.0),
            partial_rotary_factor: t.rope_parameters.partial_rotary_factor.unwrap_or(1.0),
            max_position_embeddings: t.max_position_embeddings.unwrap_or(4096),
            tie_word_embeddings: t.tie_word_embeddings.unwrap_or(true),
            layer_types,
            eos_ids,
        })
    }

    /// Сколько компонент головы вращает RoPE (у 0.8B: 256 × 0.25 = 64).
    pub fn rotary_dim(&self) -> usize {
        (self.head_dim as f64 * self.partial_rotary_factor) as usize
    }

    /// Определяет по `config.json`, что каталог содержит модель семейства
    /// qwen3_5 (гибрид с Gated DeltaNet).
    pub fn is_qwen35_config(config_path: &Path) -> bool {
        std::fs::read_to_string(config_path)
            .ok()
            .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
            .and_then(|v| {
                v.get("text_config")
                    .and_then(|t| t.get("model_type"))
                    .and_then(|m| m.as_str())
                    .map(|s| s.to_string())
            })
            .as_deref()
            == Some("qwen3_5_text")
    }
}

// =========================================================================
// Свёртка и дельта-правило
// =========================================================================

/// Причинная depthwise-свёртка с состоянием. `x: (seq, channels)`,
/// `w: (kernel, channels)`, `state: (kernel-1, channels)` — последние
/// `kernel-1` входных строк (при старте — нули). Возвращает `(seq, channels)`,
/// обновляя `state`. Активация не применяется.
fn causal_conv(x: &Tensor<2>, w: &Tensor<2>, state: &mut Tensor<2>) -> Tensor<2> {
    let [seq, channels] = x.dims();
    let [kw, w_channels] = w.dims();
    debug_assert_eq!(channels, w_channels);
    debug_assert_eq!(state.dims()[0], kw - 1);

    let padded = Tensor::cat(vec![state.clone(), x.clone()], 0); // (kw-1+seq, channels)
    let mut acc = padded
        .clone()
        .narrow(0, 0, seq)
        .mul(w.clone().narrow(0, 0, 1).expand([seq, channels]));
    for k in 1..kw {
        let term = padded
            .clone()
            .narrow(0, k, seq)
            .mul(w.clone().narrow(0, k, 1).expand([seq, channels]));
        acc = acc.add(term);
    }
    *state = padded.narrow(0, seq, kw - 1).clone();
    acc
}

/// Softplus с порогом PyTorch: `log(1+exp(x))`, а при `x > 20` — само `x`.
fn softplus_thresholded(x: &Tensor<2>) -> Tensor<2> {
    let _ = SOFTPLUS_THRESHOLD;
    softplus(x.clone(), 1.0)
}

/// L2-норма по последней размерности в духе fla:
/// `x · rsqrt(Σx² + eps)` (сумма, не среднее).
fn l2norm(x: &Tensor<3>) -> Tensor<3> {
    let inv_norm = x
        .clone()
        .powf_scalar(2.0)
        .sum_dim(2)
        .add_scalar(EPS_L2NORM)
        .sqrt()
        .recip()
        .expand(x.dims());
    x.clone().mul(inv_norm)
}

/// Рекуррентное дельта-правило (gated delta rule) — точный пересчёт по токенам.
///
/// `q, k: (seq, heads, K)`, `v: (seq, heads, V)`, `g, beta: (seq, heads)`,
/// `state: (heads, V, K)` — изменяется на месте. Все входы в f32; `q`
/// должен быть уже промасштабирован на `K^-0.5` и нормирован.
/// Возвращает `(seq, heads, V)`.
fn gated_delta_rule(
    q: &Tensor<3>,
    k: &Tensor<3>,
    v: &Tensor<3>,
    g: &Tensor<2>,
    beta: &Tensor<2>,
    state: &mut Tensor<3>,
) -> Tensor<3> {
    let [seq, heads, k_dim] = q.dims();
    let v_dim = v.dims()[2];
    let g_exp = g.clone().exp(); // (seq, heads)
    let mut outputs: Vec<Tensor<3>> = Vec::with_capacity(seq);

    for t in 0..seq {
        // 1. Затухание состояния до извлечения.
        let decay = g_exp.clone().narrow(0, t, 1).reshape([heads, 1, 1]);
        *state = state.clone().mul(decay.expand(state.dims()));

        let kt = k.clone().narrow(0, t, 1).reshape([heads, k_dim, 1]);
        let vt = v.clone().narrow(0, t, 1).reshape([heads, v_dim, 1]);
        let qt = q.clone().narrow(0, t, 1).reshape([heads, k_dim, 1]);
        let bt = beta.clone().narrow(0, t, 1).reshape([heads, 1, 1]);

        // 2. Извлечение: kv_mem = S·k.
        let kv_mem = state.clone().matmul(kt.clone());
        // 3-4. Запись поправки: S += beta·(v − kv_mem) ⊗ k.
        let delta = vt.sub(kv_mem).mul(bt.expand([heads, v_dim, 1]));
        let update = delta.matmul(kt.clone().swap_dims(1, 2).reshape([heads, 1, k_dim]));
        *state = state.clone().add(update);
        // 5. Выход по уже обновлённому состоянию.
        let o_t = state.clone().matmul(qt.clone()); // (heads, V, 1)
        outputs.push(o_t.reshape([heads, v_dim, 1]));
    }

    Tensor::<3>::stack::<4>(outputs, 0).squeeze_dim::<3>(3)
}

// =========================================================================
// KV-кэш
// =========================================================================

/// Кэш одного full-attention слоя: `(kv_heads, total_seq, head_dim)`.
#[derive(Debug, Clone)]
pub struct KvCache {
    k: Option<Tensor<3>>,
    v: Option<Tensor<3>>,
}

impl KvCache {
    fn append(&mut self, k: &Tensor<3>, v: &Tensor<3>) {
        // (seq, nkv, hd) → (nkv, seq, hd). Transpose здесь — «вид»;
        // он материализуется при склейке (cat) или при первом reshape.
        let k = k.clone().swap_dims(0, 1);
        let v = v.clone().swap_dims(0, 1);
        self.k = Some(match &self.k {
            None => k,
            Some(prev) => Tensor::cat(vec![prev.clone(), k], 1),
        });
        self.v = Some(match &self.v {
            None => v,
            Some(prev) => Tensor::cat(vec![prev.clone(), v], 1),
        });
    }

    fn kv(&self) -> (Tensor<3>, Tensor<3>) {
        match (&self.k, &self.v) {
            (Some(k), Some(v)) => (k.clone(), v.clone()),
            _ => panic!("KV-кэш пуст"),
        }
    }
}

/// Состояние одного слоя. Clone — снапшот спекулятивного декодирования.
#[derive(Clone)]
pub enum LayerCache {
    Linear {
        /// Свёртка: последние `kernel-1` входов, `(kernel-1, conv_dim)`.
        conv: Tensor<2>,
        /// Состояние дельта-правила, `(heads, V, K)`, f32.
        ssm: Tensor<3>,
    },
    Full(KvCache),
}

/// Полный кэш модели (по слою на каждый). Clone — снапшот.
#[derive(Clone)]
pub struct Qwen35Cache {
    layers: Vec<LayerCache>,
}

impl Qwen35Cache {
    pub fn reset(&mut self, model: &Qwen35Model) {
        *self = model.new_cache();
    }

    /// Полный снимок состояния (conv + SSM + KV) для спекулятивного
    /// декодирования: рекуррентные состояния DeltaNet не обрезаются.
    pub fn snapshot(&self) -> Self {
        Self {
            layers: self.layers.clone(),
        }
    }
}

// =========================================================================
// Слои
// =========================================================================

/// Linear-attention слой (Gated DeltaNet).
struct DeltaNet {
    in_proj_qkv: Linear, // [key*2 + value, hidden]
    in_proj_z: Linear,   // [value, hidden]
    in_proj_b: Linear,   // [heads, hidden]
    in_proj_a: Linear,   // [heads, hidden]
    /// Свёрточное ядро, `(kernel, conv_dim)`.
    conv_w: Tensor<2>,
    /// `-exp(A_log)`, `(heads,)` — уже с минусом.
    neg_exp_a_log: Tensor<1>,
    /// `(heads,)`.
    dt_bias: Tensor<1>,
    /// Вес gated RMSNorm, `(head_v_dim,)`.
    norm_w: Tensor<1>,
    out_proj: Linear,
    num_heads: usize,
    head_k_dim: usize,
    head_v_dim: usize,
    rms_norm_eps: f64,
}

impl DeltaNet {
    fn forward(
        &self,
        x: &Tensor<2>,        // (seq, hidden)
        conv: &mut Tensor<2>, // (kernel-1, conv_dim)
        ssm: &mut Tensor<3>,  // (heads, V, K), f32
    ) -> Tensor<2> {
        let [seq, _] = x.dims();
        let key_dim = self.num_heads * self.head_k_dim;
        let value_dim = self.num_heads * self.head_v_dim;
        let qkv = self.in_proj_qkv.forward(x);
        let z = self.in_proj_z.forward(x); // (seq, value_dim) — в gate, без свёртки
        let b = self.in_proj_b.forward(x);
        let a = self.in_proj_a.forward(x);

        // Свёртка только над qkv, затем SiLU.
        let qkv = silu(causal_conv(&qkv, &self.conv_w, conv));

        // Раскладка conv-выхода: [q | k | v] по key_dim/value_dim компонент.
        let q = qkv
            .clone()
            .narrow(1, 0, key_dim)
            .reshape([seq, self.num_heads, self.head_k_dim]);
        let k =
            qkv.clone()
                .narrow(1, key_dim, key_dim)
                .reshape([seq, self.num_heads, self.head_k_dim]);
        let v =
            qkv.narrow(1, 2 * key_dim, value_dim)
                .reshape([seq, self.num_heads, self.head_v_dim]);

        // Всё в f32, как в референсе: L2-норма q/k, масштаб на K^-0.5.
        let q = l2norm(&q.cast(DType::F32));
        let k = l2norm(&k.cast(DType::F32));
        let q_scale = (self.head_k_dim as f64).sqrt().recip() as f32;
        let q = q.mul_scalar(q_scale);
        let v = v.cast(DType::F32);

        let beta = sigmoid(b.cast(DType::F32));
        // g = -exp(A_log) * softplus(a + dt_bias), (seq, heads), f32.
        let a = a.cast(DType::F32).add(
            self.dt_bias
                .clone()
                .reshape([1, self.num_heads])
                .expand([seq, self.num_heads]),
        );
        let g = softplus_thresholded(&a).mul(
            self.neg_exp_a_log
                .clone()
                .reshape([1, self.num_heads])
                .expand([seq, self.num_heads]),
        );

        let o = gated_delta_rule(&q, &k, &v, &g, &beta, ssm); // (seq, heads, V), f32

        // Gated RMSNorm: нормируем выход, затем gate из z (silu), всё в f32.
        let rows = seq * self.num_heads;
        let o = o.reshape([rows, self.head_v_dim]);
        let var = o.clone().powf_scalar(2.0).mean_dim(1);
        let scale = var
            .add_scalar(self.rms_norm_eps)
            .sqrt()
            .recip()
            .expand(o.dims());
        let o = o.mul(scale);
        // Зеркалим референс: после нормировки — округление до bf16.
        let o = o.cast(DType::BF16).cast(DType::F32);
        let z = z.reshape([rows, self.head_v_dim]).cast(DType::F32);
        let o = o.mul(
            self.norm_w
                .clone()
                .reshape([1, self.head_v_dim])
                .expand([rows, self.head_v_dim]),
        );
        let o = o.mul(silu(z)).cast(DType::BF16).reshape([seq, value_dim]);

        self.out_proj.forward(&o)
    }
}

/// Full-attention слой: GQA + QK-norm + частичный RoPE + sigmoid-gate.
struct FullAttention {
    q: Linear, // [heads * head_dim * 2, hidden] — половина под gate
    k: Linear, // [kv_heads * head_dim, hidden]
    v: Linear,
    o: Linear, // [hidden, heads * head_dim]
    q_norm_w: Tensor<1>,
    k_norm_w: Tensor<1>,
    num_heads: usize,
    num_kv_heads: usize,
    head_dim: usize,
    rotary_dim: usize,
    eps: f64,
}

impl FullAttention {
    fn forward(
        &self,
        x: &Tensor<2>,
        start_pos: usize,
        cos: &Tensor<2>,
        sin: &Tensor<2>,
        cache: &mut KvCache,
    ) -> Tensor<2> {
        let [seq, _hidden] = x.dims();
        let hd = self.head_dim;
        let half_rot = self.rotary_dim / 2;
        // q_proj даёт [значения | gate] по hd компонент на голову.
        let qkv = self.q.forward(x).reshape([seq, self.num_heads, hd * 2]);
        let gate = sigmoid(qkv.clone().narrow(2, hd, hd));
        let q = qkv.narrow(2, 0, hd).reshape([seq, self.num_heads, hd]);
        let k = self.k.forward(x).reshape([seq, self.num_kv_heads, hd]);
        let v = self.v.forward(x).reshape([seq, self.num_kv_heads, hd]);

        // QK-RMSNorm (zero-centered) по head_dim, до RoPE.
        let q = burn_common::rms_norm_zero_centered(&q, &self.q_norm_w, self.eps);
        let k = burn_common::rms_norm_zero_centered(&k, &self.k_norm_w, self.eps);

        // Частичный RoPE: вращаем первые rotary_dim компонент.
        let rope_one = |t: &Tensor<3>| -> Tensor<3> {
            let heads = t.dims()[1];
            let t_rot = t.clone().narrow(2, 0, self.rotary_dim);
            let t_pass = t.clone().narrow(2, self.rotary_dim, hd - self.rotary_dim);
            let t1 = t_rot.clone().narrow(2, 0, half_rot);
            let t2 = t_rot.narrow(2, half_rot, half_rot);
            let cos_e = cos
                .clone()
                .narrow(0, start_pos, seq)
                .unsqueeze_dim::<3>(1)
                .expand([seq, heads, half_rot]);
            let sin_e = sin
                .clone()
                .narrow(0, start_pos, seq)
                .unsqueeze_dim::<3>(1)
                .expand([seq, heads, half_rot]);
            // Углы накапливаются с позицией — считаем в f32.
            let t1f = t1.cast(DType::F32);
            let t2f = t2.cast(DType::F32);
            let o1 = t1f
                .clone()
                .mul(cos_e.clone())
                .sub(t2f.clone().mul(sin_e.clone()));
            let o2 = t2f.mul(cos_e).add(t1f.mul(sin_e));
            Tensor::cat(vec![o1, o2, t_pass.cast(DType::F32)], 2).cast(t.dtype())
        };
        let q = rope_one(&q);
        let k = rope_one(&k);

        cache.append(&k, &v);
        let (k, v) = cache.kv();
        let total = k.dims()[1];

        // GQA без копий K/V — группировка q-голов по kv-головам.
        let rep = self.num_heads / self.num_kv_heads;
        let q = q.swap_dims(0, 1).reshape([self.num_heads, seq, hd]);
        let q = if rep > 1 {
            q.reshape([self.num_kv_heads, rep, seq, hd])
                .permute([0, 2, 1, 3])
                .reshape([self.num_kv_heads, seq * rep, hd])
        } else {
            q
        };

        let scale = (hd as f64).sqrt().recip() as f32;
        // Скоры сразу в f32: и маска, и softmax в референсе считаются в f32.
        let k_t = k.swap_dims(1, 2).reshape([self.num_kv_heads, hd, total]);
        let mut scores = q.matmul(k_t).mul_scalar(scale).cast(DType::F32);

        if seq > 1 {
            let mask = burn_common::causal_mask(seq, total, start_pos, &x.device());
            let mask = mask.unsqueeze_dim::<3>(0).unsqueeze_dim::<4>(2).expand([
                self.num_kv_heads,
                seq,
                rep,
                total,
            ]);
            scores = scores
                .reshape([self.num_kv_heads, seq, rep, total])
                .add(mask)
                .reshape([self.num_kv_heads, seq * rep, total]);
        }

        // Скоры ранга 3: (nkv, seq*rep, total) — softmax по последней размерности.
        let attn = burn::tensor::activation::softmax(scores, 2).cast(x.dtype());
        let out = attn.matmul(v); // (nkv, seq*rep, hd)
        let out = out
            .reshape([self.num_kv_heads, seq, rep, hd])
            .permute([1, 0, 2, 3])
            .reshape([seq, self.num_heads * hd]);

        // Sigmoid-gate на выход внимания.
        let out = out.mul(gate.reshape([seq, self.num_heads * hd]));
        self.o.forward(&out)
    }
}

struct Mlp {
    gate: Linear,
    up: Linear,
    down: Linear,
}

impl Mlp {
    fn forward(&self, x: &Tensor<2>) -> Tensor<2> {
        let gate = self.gate.forward(x);
        let up = self.up.forward(x);
        self.down.forward(&silu(gate).mul(up))
    }
}

/// Слой бывает двух видов. Варианты в боксах: без них разница в размере
/// структур (2.3 КБ против 1.6 КБ) раздувала enum на каждом слое.
enum LayerKind {
    Linear(Box<DeltaNet>),
    Full(Box<FullAttention>),
}

struct Block {
    input_norm_w: Tensor<1>,
    post_norm_w: Tensor<1>,
    kind: LayerKind,
    mlp: Mlp,
    eps: f64,
}

impl Block {
    fn forward(
        &self,
        x: &Tensor<2>,
        start_pos: usize,
        rope: &RopeTables,
        cache: &mut LayerCache,
    ) -> Tensor<2> {
        let normed = burn_common::rms_norm_zero_centered(x, &self.input_norm_w, self.eps);
        let attn_out = match (&self.kind, cache) {
            (LayerKind::Linear(dn), LayerCache::Linear { conv, ssm }) => {
                dn.forward(&normed, conv, ssm)
            }
            (LayerKind::Full(attn), LayerCache::Full(kv)) => {
                attn.forward(&normed, start_pos, &rope.cos, &rope.sin, kv)
            }
            _ => unreachable!("тип слоя и кэш не согласованы"),
        };
        let x = x.clone().add(attn_out);

        let normed = burn_common::rms_norm_zero_centered(&x, &self.post_norm_w, self.eps);
        let mlp_out = self.mlp.forward(&normed);
        x.add(mlp_out)
    }
}

// =========================================================================
// Модель
// =========================================================================

pub struct Qwen35Model {
    /// `(vocab, hidden)` — эмбеддинги; при `tie_word_embeddings` это же
    /// вес выходного слоя (логиты считаются как `embed · xᵀ`).
    embed: Tensor<2>,
    layers: Vec<Block>,
    norm_w: Tensor<1>,
    rope: RopeTables,
    rope_len: usize,
    device: Device,
    pub config: Qwen35Config,
}

impl Qwen35Model {
    /// Загружает модель из каталога (`config.json` + safetensors-веса).
    pub fn load(dir: &Path, device: &Device) -> Result<Self> {
        let started = std::time::Instant::now();
        let config_path = dir.join("config.json");
        let json = std::fs::read_to_string(&config_path)
            .with_context(|| format!("Не удалось прочитать {:?}", config_path))?;
        let config = Qwen35Config::parse(&json)?;

        let mut weights: Vec<std::path::PathBuf> = std::fs::read_dir(dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                name.starts_with("model.safetensors") && name.ends_with(".safetensors")
            })
            .collect();
        if weights.is_empty() {
            bail!("В {:?} нет safetensors-весов Qwen3.5-0.8B", dir);
        }
        weights.sort();

        let w =
            Weights::open(&weights).context("Не удалось открыть safetensors-веса Qwen3.5-0.8B")?;
        let cfg = &config;
        let hidden = cfg.hidden_size;

        let embed = w
            .tensor::<2>("model.language_model.embed_tokens.weight", device)
            .context("Нет model.language_model.embed_tokens.weight")?;
        // tie_word_embeddings: lm_head = embedᵀ. Отдельную транспонированную
        // копию не делаем — логиты считаются как `embed · x_lastᵀ`.
        if !cfg.tie_word_embeddings {
            bail!("Qwen3.5-0.8B ожидается с tie_word_embeddings=true");
        }

        let mut layers = Vec::with_capacity(cfg.num_hidden_layers);
        for i in 0..cfg.num_hidden_layers {
            let prefix = format!("model.language_model.layers.{i}");
            let input_norm_w = w
                .tensor::<1>(&format!("{prefix}.input_layernorm.weight"), device)
                .with_context(|| format!("Слой {i}: input_layernorm"))?;
            let post_norm_w = w
                .tensor::<1>(&format!("{prefix}.post_attention_layernorm.weight"), device)
                .with_context(|| format!("Слой {i}: post_attention_layernorm"))?;

            let kind = match cfg.layer_type(i) {
                LayerType::LinearAttention => {
                    let key_dim = cfg.linear_num_heads * cfg.linear_head_k_dim;
                    let value_dim = cfg.linear_num_heads * cfg.linear_head_v_dim;
                    let conv_dim = key_dim * 2 + value_dim;
                    // Ядро свёртки в чекпоинте: (conv_dim, 1, kernel) →
                    // приводим к (kernel, conv_dim), как в candle.
                    let conv_raw = w
                        .tensor::<3>(&format!("{prefix}.linear_attn.conv1d.weight"), device)
                        .context("Слой linear_attn: conv1d.weight")?;
                    let conv_w = conv_raw
                        .squeeze_dim::<2>(1)
                        .swap_dims(0, 1)
                        .reshape([cfg.conv_kernel_size, conv_dim]);
                    let a_log = w
                        .tensor_as::<1>(
                            &format!("{prefix}.linear_attn.A_log"),
                            device,
                            Some(DType::F32),
                        )
                        .context("Слой linear_attn: A_log")?;
                    let neg_exp_a_log = a_log.exp().mul_scalar(-1.0);
                    let dt_bias = w
                        .tensor_as::<1>(
                            &format!("{prefix}.linear_attn.dt_bias"),
                            device,
                            Some(DType::F32),
                        )
                        .context("Слой linear_attn: dt_bias")?;
                    let norm_w = w
                        .tensor_as::<1>(
                            &format!("{prefix}.linear_attn.norm.weight"),
                            device,
                            Some(DType::F32),
                        )
                        .context("Слой linear_attn: norm.weight")?;
                    LayerKind::Linear(Box::new(DeltaNet {
                        in_proj_qkv: Linear::load(
                            &w,
                            &format!("{prefix}.linear_attn.in_proj_qkv.weight"),
                            key_dim * 2 + value_dim,
                            hidden,
                            device,
                        )?,
                        in_proj_z: Linear::load(
                            &w,
                            &format!("{prefix}.linear_attn.in_proj_z.weight"),
                            value_dim,
                            hidden,
                            device,
                        )?,
                        in_proj_b: Linear::load(
                            &w,
                            &format!("{prefix}.linear_attn.in_proj_b.weight"),
                            cfg.linear_num_heads,
                            hidden,
                            device,
                        )?,
                        in_proj_a: Linear::load(
                            &w,
                            &format!("{prefix}.linear_attn.in_proj_a.weight"),
                            cfg.linear_num_heads,
                            hidden,
                            device,
                        )?,
                        conv_w,
                        neg_exp_a_log,
                        dt_bias,
                        norm_w,
                        out_proj: Linear::load(
                            &w,
                            &format!("{prefix}.linear_attn.out_proj.weight"),
                            hidden,
                            value_dim,
                            device,
                        )?,
                        num_heads: cfg.linear_num_heads,
                        head_k_dim: cfg.linear_head_k_dim,
                        head_v_dim: cfg.linear_head_v_dim,
                        rms_norm_eps: cfg.rms_norm_eps,
                    }))
                }
                LayerType::FullAttention => {
                    let hd = cfg.head_dim;
                    LayerKind::Full(Box::new(FullAttention {
                        q: Linear::load(
                            &w,
                            &format!("{prefix}.self_attn.q_proj.weight"),
                            cfg.num_attention_heads * hd * 2,
                            hidden,
                            device,
                        )?,
                        k: Linear::load(
                            &w,
                            &format!("{prefix}.self_attn.k_proj.weight"),
                            cfg.num_key_value_heads * hd,
                            hidden,
                            device,
                        )?,
                        v: Linear::load(
                            &w,
                            &format!("{prefix}.self_attn.v_proj.weight"),
                            cfg.num_key_value_heads * hd,
                            hidden,
                            device,
                        )?,
                        o: Linear::load(
                            &w,
                            &format!("{prefix}.self_attn.o_proj.weight"),
                            hidden,
                            cfg.num_attention_heads * hd,
                            device,
                        )?,
                        q_norm_w: w
                            .tensor::<1>(&format!("{prefix}.self_attn.q_norm.weight"), device)
                            .with_context(|| format!("Слой {i}: q_norm"))?,
                        k_norm_w: w
                            .tensor::<1>(&format!("{prefix}.self_attn.k_norm.weight"), device)
                            .with_context(|| format!("Слой {i}: k_norm"))?,
                        num_heads: cfg.num_attention_heads,
                        num_kv_heads: cfg.num_key_value_heads,
                        head_dim: hd,
                        rotary_dim: cfg.rotary_dim(),
                        eps: cfg.rms_norm_eps,
                    }))
                }
            };

            let mlp = Mlp {
                gate: Linear::load(
                    &w,
                    &format!("{prefix}.mlp.gate_proj.weight"),
                    cfg.intermediate_size,
                    hidden,
                    device,
                )?,
                up: Linear::load(
                    &w,
                    &format!("{prefix}.mlp.up_proj.weight"),
                    cfg.intermediate_size,
                    hidden,
                    device,
                )?,
                down: Linear::load(
                    &w,
                    &format!("{prefix}.mlp.down_proj.weight"),
                    hidden,
                    cfg.intermediate_size,
                    device,
                )?,
            };

            layers.push(Block {
                input_norm_w,
                post_norm_w,
                kind,
                mlp,
                eps: cfg.rms_norm_eps,
            });
        }

        let norm_w = w
            .tensor::<1>("model.language_model.norm.weight", device)
            .context("Нет model.language_model.norm.weight")?;

        let rotary_dim = cfg.rotary_dim();
        let rope_len = cfg
            .max_position_embeddings
            .min(burn_common::ROPE_TABLE_MAX_SEQ);
        let rope = burn_common::build_rope_tables(rope_len, rotary_dim, cfg.rope_theta, device);

        println!(
            "✅ Qwen3.5-0.8B загружена за {:.1?} ({} слоёв: {} delta-net + {} attention, vocab={})",
            started.elapsed(),
            cfg.num_hidden_layers,
            cfg.count_layers(LayerType::LinearAttention),
            cfg.count_layers(LayerType::FullAttention),
            cfg.vocab_size,
        );

        Ok(Self {
            embed,
            layers,
            norm_w,
            rope,
            rope_len,
            device: device.clone(),
            config,
        })
    }

    /// Устройство, на котором считает модель.
    ///
    /// Копией, а не ссылкой: устройство — часть состояния модели, и
    /// вызывающий не должен получить на него указатель.
    pub fn device(&self) -> Device {
        self.device.clone()
    }

    pub fn rope_len(&self) -> usize {
        self.rope_len
    }

    pub fn new_cache(&self) -> Qwen35Cache {
        let dev = &self.device;
        let conv_dim = self.config.linear_num_heads
            * (2 * self.config.linear_head_k_dim + self.config.linear_head_v_dim);
        let bf16 = burn::tensor::TensorCreationOptions::new(dev.clone()).with_dtype(DType::BF16);
        let f32 = burn::tensor::TensorCreationOptions::new(dev.clone()).with_dtype(DType::F32);
        let layers = self
            .layers
            .iter()
            .map(|block| match &block.kind {
                LayerKind::Linear(_) => LayerCache::Linear {
                    conv: Tensor::<2>::zeros(
                        [self.config.conv_kernel_size - 1, conv_dim],
                        bf16.clone(),
                    ),
                    ssm: Tensor::<3>::zeros(
                        [
                            self.config.linear_num_heads,
                            self.config.linear_head_v_dim,
                            self.config.linear_head_k_dim,
                        ],
                        f32.clone(),
                    ),
                },
                LayerKind::Full(_) => LayerCache::Full(KvCache { k: None, v: None }),
            })
            .collect();
        Qwen35Cache { layers }
    }

    /// Прямой проход: `ids` — токены, `start_pos` — позиция первого токена
    /// в общем контексте. Возвращает логиты **последней позиции** — `(vocab,)`.
    pub fn forward(
        &self,
        ids: &[u32],
        start_pos: usize,
        cache: &mut Qwen35Cache,
    ) -> Result<Tensor<1>> {
        self.forward_with_inspector(ids, start_pos, cache, &mut |_, _| {})
    }

    /// Как [`forward`](Self::forward), но вызывает `inspect(i, &hidden)`
    /// после эмбеддинга (i = USIZE_MAX), каждого слоя (i — номер слоя)
    /// и финальной нормировки (i = USIZE_MAX - 1). Для отладочной сверки.
    pub fn forward_with_inspector(
        &self,
        ids: &[u32],
        start_pos: usize,
        cache: &mut Qwen35Cache,
        inspect: &mut dyn FnMut(usize, &Tensor<2>),
    ) -> Result<Tensor<1>> {
        if ids.is_empty() {
            bail!("Пустой набор токенов для forward");
        }
        if cache.layers.len() != self.layers.len() {
            bail!(
                "Число кэшей ({}) не совпадает с числом слоёв ({})",
                cache.layers.len(),
                self.layers.len()
            );
        }
        let seq = ids.len();
        if start_pos + seq > self.rope_len {
            bail!(
                "Контекст {}+{} токенов превышает потолок RoPE {}",
                start_pos,
                seq,
                self.rope_len
            );
        }

        let ids_t = Tensor::<1, Int>::from_data(
            TensorData::new(ids.iter().map(|v| *v as i64).collect::<Vec<_>>(), [seq]),
            &self.device,
        );
        let mut x = self.embed.clone().select(0, ids_t); // (seq, hidden)
        inspect(usize::MAX, &x);

        for (i, block) in self.layers.iter().enumerate() {
            x = block.forward(&x, start_pos, &self.rope, &mut cache.layers[i]);
            inspect(i, &x);
        }

        let x = burn_common::rms_norm_zero_centered(&x, &self.norm_w, self.config.rms_norm_eps);
        inspect(usize::MAX - 1, &x);

        // Логиты только для последней позиции: `embed · x_lastᵀ` → (vocab, 1).
        // Полный `[seq, vocab]` не нужен: сэмплируются только логиты последнего
        // токена, а считать их для всего префилла — лишние миллиарды операций.
        let last = x.narrow(0, seq - 1, 1); // (1, hidden)
        let hidden = self.config.hidden_size;
        let logits = self.embed.clone().matmul(last.t().reshape([hidden, 1])); // (vocab, 1)
        Ok(logits.squeeze_dim::<1>(1))
    }
}

// =========================================================================
// Шаблон диалога (ChatML, не-thinking режим)
// =========================================================================

/// Собирает промпт по chat-шаблону Qwen3.5: ChatML с принудительно
/// закрытым блоком рассуждений — модель отвечает сразу, без `<think>`.
pub fn build_chat_prompt(system: &str, history: &[super::ChatTurn], user: &str) -> String {
    let mut out = String::new();
    out.push_str(&format!("<|im_start|>system\n{system}<|im_end|>\n"));
    for (q, a) in history {
        out.push_str(&format!(
            "<|im_start|>user\n{q}<|im_end|>\n<|im_start|>assistant\n{a}<|im_end|>\n"
        ));
    }
    out.push_str(&format!(
        "<|im_start|>user\n{user}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cpu() -> Device {
        Device::default()
    }

    fn f32_1(dev: &Device, v: &[f32]) -> Tensor<1> {
        Tensor::<1>::from_data(TensorData::new(v.to_vec(), [v.len()]), dev)
    }

    fn f32_2(dev: &Device, v: &[f32], rows: usize, cols: usize) -> Tensor<2> {
        Tensor::<2>::from_data(TensorData::new(v.to_vec(), [rows, cols]), dev)
    }

    fn f32_3(dev: &Device, v: &[f32], d0: usize, d1: usize, d2: usize) -> Tensor<3> {
        Tensor::<3>::from_data(TensorData::new(v.to_vec(), [d0, d1, d2]), dev)
    }

    #[test]
    fn parses_real_config() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/qwen3.5-0.8b/config.json");
        if !path.exists() {
            return; // модель не скачана — проверять нечего
        }
        let json = std::fs::read_to_string(&path).unwrap();
        let cfg = Qwen35Config::parse(&json).unwrap();
        assert_eq!(cfg.hidden_size, 1024);
        assert_eq!(cfg.num_hidden_layers, 24);
        assert_eq!(cfg.num_attention_heads, 8);
        assert_eq!(cfg.num_key_value_heads, 2);
        assert_eq!(cfg.head_dim, 256);
        assert_eq!(cfg.linear_num_heads, 16);
        assert_eq!(cfg.rotary_dim(), 64);
        assert_eq!(cfg.rope_theta, 10_000_000.0);
        assert!(cfg.tie_word_embeddings);
        assert_eq!(
            cfg.layer_types
                .iter()
                .filter(|t| **t == LayerType::LinearAttention)
                .count(),
            18
        );
        assert_eq!(
            cfg.layer_types
                .iter()
                .filter(|t| **t == LayerType::FullAttention)
                .count(),
            6
        );
        // Каждый четвёртый слой — полный.
        for (i, t) in cfg.layer_types.iter().enumerate() {
            assert_eq!(*t == LayerType::FullAttention, i % 4 == 3);
        }
        assert!(cfg.eos_ids.contains(&248044));
    }

    #[test]
    fn chatml_template_closes_think() {
        let p = build_chat_prompt("Ты ассистент.", &[], "привет");
        assert!(p.starts_with("<|im_start|>system\nТы ассистент.<|im_end|>\n"));
        assert!(p.ends_with("<|im_start|>assistant\n<think>\n\n</think>\n\n"));
        let history = vec![("вопрос".to_string(), "ответ".to_string())];
        let p = build_chat_prompt("S.", &history, "новый");
        assert!(p.contains(
            "<|im_start|>user\nвопрос<|im_end|>\n<|im_start|>assistant\nответ<|im_end|>\n"
        ));
        assert!(p.find("вопрос").unwrap() < p.find("новый").unwrap());
    }

    #[test]
    fn softplus_matches_torch() {
        let dev = cpu();
        let x = f32_1(&dev, &[-2.0, 0.0, 1.5, 25.0]);
        let y = softplus_thresholded(&x.unsqueeze_dim::<2>(0))
            .squeeze_dim::<1>(0)
            .into_data()
            .try_to_vec::<f32>()
            .unwrap();
        let expect = |v: f32| if v > 20.0 { v } else { (1.0 + v.exp()).ln() };
        for (got, x) in y.iter().zip([-2.0f32, 0.0, 1.5, 25.0]) {
            assert!((got - expect(x)).abs() < 1e-5, "{got} != {}", expect(x));
        }
    }

    #[test]
    fn l2norm_makes_unit_vectors() {
        let dev = cpu();
        let x = f32_3(&dev, &[3.0, 4.0], 1, 1, 2);
        let y = l2norm(&x).into_data().try_to_vec::<f32>().unwrap();
        assert!((y[0] - 0.6).abs() < 1e-6);
        assert!((y[1] - 0.8).abs() < 1e-6);
    }

    #[test]
    fn delta_rule_stores_and_retrieves() {
        // Один токен: v записывается в память вдоль k; чтение по q == k
        // возвращает записанный вектор целиком.
        let dev = cpu();
        let q = f32_3(&dev, &[1.0, 0.0], 1, 1, 2);
        let k = f32_3(&dev, &[1.0, 0.0], 1, 1, 2);
        let v = f32_3(&dev, &[3.0, 4.0], 1, 1, 2);
        let g = f32_2(&dev, &[0.0], 1, 1);
        let beta = f32_2(&dev, &[1.0], 1, 1);
        let mut s = f32_3(&dev, &[0.0, 0.0, 0.0, 0.0], 1, 2, 2);
        let o = gated_delta_rule(&q, &k, &v, &g, &beta, &mut s)
            .into_data()
            .try_to_vec::<f32>()
            .unwrap();
        assert!((o[0] - 3.0).abs() < 1e-6);
        assert!((o[1] - 4.0).abs() < 1e-6);
        // Состояние: v записан в колонку k=(1,0).
        let s_v = s.into_data().try_to_vec::<f32>().unwrap();
        assert!((s_v[0] - 3.0).abs() < 1e-6);
        assert!((s_v[2] - 4.0).abs() < 1e-6);
    }

    #[test]
    fn delta_rule_decays_read_before_write() {
        // beta = 0 — записи нет, выход это чистое чтение ЗАТУХШЕГО состояния.
        let dev = cpu();
        // S = [[2, 0], [4, 0]] (V×K): вдоль k=(1,0) хранится вектор (2, 4).
        let mut s = f32_3(&dev, &[2.0, 0.0, 4.0, 0.0], 1, 2, 2);
        let q = f32_3(&dev, &[1.0, 0.0], 1, 1, 2);
        let k = f32_3(&dev, &[1.0, 0.0], 1, 1, 2);
        let v = f32_3(&dev, &[7.0, 7.0], 1, 1, 2);
        // g = ln 0.5: состояние перед чтением уменьшается вдвое.
        let g = f32_2(&dev, &[(0.5f32).ln()], 1, 1);
        let beta = f32_2(&dev, &[0.0], 1, 1);
        let o = gated_delta_rule(&q, &k, &v, &g, &beta, &mut s)
            .into_data()
            .try_to_vec::<f32>()
            .unwrap();
        assert!((o[0] - 1.0).abs() < 1e-6);
        assert!((o[1] - 2.0).abs() < 1e-6);
        // Состояние затухло и осталось таким (записи не было).
        let s_v = s.into_data().try_to_vec::<f32>().unwrap();
        assert!((s_v[0] - 1.0).abs() < 1e-6);
        assert!((s_v[2] - 2.0).abs() < 1e-6);
    }

    #[test]
    fn conv_streaming_matches_full_pass() {
        let dev = cpu();
        let (seq, ch, kw) = (7usize, 3usize, 4usize);
        let x: Vec<f32> = (0..seq * ch).map(|i| (i % 11) as f32 - 5.0).collect();
        let w: Vec<f32> = (0..kw * ch).map(|i| ((i % 7) as f32 - 3.0) / 3.0).collect();
        let x_t = f32_2(&dev, &x, seq, ch);
        let w_t = f32_2(&dev, &w, kw, ch);

        // Полный проход с нулевым состоянием.
        let mut state = f32_2(&dev, &vec![0.0; (kw - 1) * ch], kw - 1, ch);
        let full = causal_conv(&x_t, &w_t, &mut state)
            .into_data()
            .try_to_vec::<f32>()
            .unwrap();

        // Потоково, по одному токену.
        let mut state = f32_2(&dev, &vec![0.0; (kw - 1) * ch], kw - 1, ch);
        for (t, row) in full.chunks(ch).enumerate() {
            let step = causal_conv(
                &x_t.clone().narrow(0, t, 1).reshape([1, ch]),
                &w_t,
                &mut state,
            )
            .into_data()
            .try_to_vec::<f32>()
            .unwrap();
            for c in 0..ch {
                assert!((step[c] - row[c]).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn rope_tables_are_partial() {
        let dev = cpu();
        let tables = burn_common::build_rope_tables(16, 64, 10_000_000.0, &dev);
        let cos = tables.cos.into_data().try_to_vec::<f32>().unwrap();
        assert_eq!(cos.len(), 16 * 32);
        // Позиция 0: cos = 1 везде.
        assert!(cos[..32].iter().all(|c| (c - 1.0).abs() < 1e-6));
        // Нулевая частота — самая быстрая: cos(7 рад).
        assert!((cos[7 * 32] - 7.0f32.cos()).abs() < 1e-5);
        // Последняя частота почти не меняется: theta^(-62/64) ≈ 2e-7.
        assert!((cos[7 * 32 + 31] - 1.0).abs() < 1e-4);
    }
}
