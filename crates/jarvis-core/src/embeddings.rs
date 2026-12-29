//! Локальный Giga-Embeddings-instruct-480M-0826. Один текст за вызов, без KV-кэша.
use anyhow::{Context, Result, ensure};
use burn::tensor::{Device, Int, Tensor, TensorData};
use burn_store::{BurnpackStore, ModuleSnapshot};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use tokenizers::Tokenizer;

#[allow(clippy::all, reason = "burn-onnx 0.22 generated graph")]
mod encoder;

// Match the stored matrix precision for GEMM, but never carry half precision
// into residuals, RMSNorm, rotary embeddings, attention scores or pooling.
fn project(layer: &burn::nn::Linear, input: Tensor<2>) -> Tensor<2> {
    let dtype = layer.weight.val().dtype();
    layer
        .forward(input.cast(dtype))
        .cast(burn::tensor::DType::F32)
}

/// Размер L2-нормализованного вектора.
pub const DIM: usize = 1024;
const MAX_TOKENS: usize = 8192;

/// Загруженный энкодер. Создавайте один раз вне UI-потока.
pub struct Embeddings {
    tokenizer: Tokenizer,
    device: Device,
    model: encoder::Model,
}

impl Embeddings {
    /// Читает `tokenizer.json` и `encoder.bpk` из каталога модели.
    /// # Errors
    /// Возвращает ошибку, если файлы недоступны или веса неполны.
    pub fn load(dir: impl AsRef<Path>) -> Result<Self> {
        let dir = dir.as_ref();
        let mut tokenizer =
            Tokenizer::from_file(dir.join("tokenizer.json")).map_err(anyhow::Error::from_boxed)?;
        tokenizer
            .with_padding(None)
            .with_truncation(None)
            .map_err(anyhow::Error::from_boxed)?;
        let path = dir.join("encoder.bpk");
        std::fs::File::open(&path).with_context(|| path.display().to_string())?;
        let device = Device::default();
        let mut model = encoder::Model::new(&device);
        let mut store = BurnpackStore::from_file(&path).validate(true);
        let report = model
            .load_from(&mut store)
            .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        ensure!(
            report.errors.is_empty()
                && report.missing.is_empty()
                && report.skipped.is_empty()
                && !report.applied.is_empty(),
            "incomplete Giga Burnpack: {report:?}"
        );
        Ok(Self {
            tokenizer,
            device,
            model,
        })
    }

    /// Добавляет инструкцию поиска только к запросу.
    /// # Errors
    /// Пустая инструкция, пустой текст или ошибки, как у [`Self::embed_document`].
    pub fn embed_query(&self, task: &str, text: &str) -> Result<Vec<f32>> {
        ensure!(
            !task.trim().is_empty() && !text.trim().is_empty(),
            "empty task or query"
        );
        self.embed_document(&format!("Instruct: {task}\nQuery: {text}"))
    }

    /// Кодирует документ без префикса, включая BOS/EOS в среднее.
    /// # Errors
    /// Пустой текст, больше 8192 токенов, ошибка токенизации, чтения или нормализации.
    pub fn embed_document(&self, text: &str) -> Result<Vec<f32>> {
        ensure!(!text.trim().is_empty(), "empty document");
        let enc = self
            .tokenizer
            .encode(text, true)
            .map_err(anyhow::Error::from_boxed)?;
        // Padding disabled: full attention sees only real tokens. EOS shares the pad ID.
        ensure!(
            enc.get_attention_mask().iter().all(|&m| m == 1),
            "unexpected padding"
        );
        let rows = self.hidden(enc.get_ids())?;
        normalize(masked_mean(&rows, enc.get_attention_mask())?)
    }

    fn hidden(&self, ids: &[u32]) -> Result<Vec<f32>> {
        let n = ids.len();
        ensure!(
            (1..=MAX_TOKENS).contains(&n) && ids.iter().all(|&id| id < 128256),
            "invalid token sequence ({n})"
        );
        let capacity = n.checked_mul(64).context("RoPE length overflow")?;
        let mut cos = Vec::with_capacity(capacity);
        let mut sin = Vec::with_capacity(capacity);
        // Qwen rotate_half: [-x2, x1]. The graph swaps halves; fold the sign into sin.
        for pos in 0..u16::try_from(n)? {
            for i in 0..64_u16 {
                let angle = f32::from(pos) * 10000_f32.powf(-f32::from(i % 32) / 32.);
                let (s, c) = angle.sin_cos();
                cos.push(c);
                sin.push(if i < 32 { -s } else { s });
            }
        }
        let rope =
            |v: Vec<f32>| Tensor::<3>::from_data(TensorData::new(v, [n, 1, 64]), &self.device);
        let input = Tensor::<1, Int>::from_data(
            TensorData::new(ids.iter().copied().map(i64::from).collect(), [n]),
            &self.device,
        );
        let rows = self.model.forward(input, rope(cos), rope(sin));
        ensure!(rows.dims() == [n, DIM], "unexpected encoder shape");
        rows.try_into_data_as::<f32>()
            .map_err(|e| anyhow::anyhow!("read embeddings: {e}"))?
            .try_to_vec::<f32>()
            .map_err(|e| anyhow::anyhow!("embedding dtype: {e:?}"))
    }
}

type CachedVector = (String, Arc<[f32]>);
pub(crate) struct Index {
    model: Embeddings,
    cache: Mutex<VecDeque<CachedVector>>,
}

pub(crate) fn shared() -> Option<&'static Index> {
    static INDEX: OnceLock<Index> = OnceLock::new();
    static LOAD: Mutex<()> = Mutex::new(());
    if let Some(index) = INDEX.get() {
        return Some(index);
    }
    let dir = crate::paths::models_dir().join("giga-embeddings");
    if !dir.join("encoder.bpk").is_file() || !dir.join("tokenizer.json").is_file() {
        return None;
    }
    // A failed load during an interrupted installation must not poison future requests.
    let _guard = LOAD.lock().unwrap_or_else(|e| e.into_inner());
    if INDEX.get().is_none() {
        match Embeddings::load(dir) {
            Ok(model) => {
                INDEX.get_or_init(|| Index::new(model));
            }
            Err(e) => {
                eprintln!("Giga-Embeddings unavailable: {e:#}");
                return None;
            }
        }
    }
    INDEX.get()
}

impl Index {
    pub(crate) fn new(model: Embeddings) -> Self {
        Self {
            model,
            cache: Mutex::default(),
        }
    }
    pub(crate) fn vector(&self, text: &str) -> Result<Arc<[f32]>> {
        const LIMIT: usize = 512;
        if let Some((_, v)) = self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(k, _)| k == text)
        {
            return Ok(Arc::clone(v));
        }
        // Do not hold the cache lock across GPU work: STT must not wait for a catalog scan.
        let v: Arc<[f32]> = self.model.embed_document(text)?.into();
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() == LIMIT {
            cache.pop_front();
        }
        cache.push_back((text.to_owned(), Arc::clone(&v)));
        Ok(v)
    }
    pub(crate) fn scores(
        &self,
        task: &str,
        text: &str,
        docs: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Result<Vec<f32>> {
        ensure!(!text.trim().is_empty(), "empty retrieval query");
        let query = self.vector(&format!("Instruct: {task}\nQuery: {text}"))?;
        docs.into_iter()
            .map(|d| Ok(similarity(&query, self.vector(d.as_ref())?.as_ref())))
            .collect()
    }
}

// All vectors from the encoder are L2 normalized.
pub(crate) fn similarity(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn masked_mean(rows: &[f32], mask: &[u32]) -> Result<Vec<f32>> {
    ensure!(
        !mask.is_empty() && !rows.is_empty() && rows.len().is_multiple_of(mask.len()),
        "invalid pooling shape"
    );
    let width = rows.len().checked_div(mask.len()).context("empty mask")?;
    let mut sum = vec![0.; width];
    let mut count = 0_f32;
    for (row, &keep) in rows.chunks_exact(width).zip(mask) {
        if keep != 0 {
            for (dst, x) in sum.iter_mut().zip(row) {
                *dst += x;
            }
            count += 1.;
        }
    }
    ensure!(count > 0., "all padding");
    for x in &mut sum {
        *x /= count;
    }
    Ok(sum)
}

fn normalize(mut v: Vec<f32>) -> Result<Vec<f32>> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    ensure!(norm.is_finite() && norm > 0., "invalid embedding norm");
    for x in &mut v {
        *x /= norm;
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires local Giga Burnpack"]
    fn retrieval_ranks_relevant_document() -> Result<()> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/giga-embeddings");
        let index = Index::new(Embeddings::load(dir)?);
        let docs = ["Мой любимый напиток — чай.", "Я живу в Санкт-Петербурге."];
        let scores = index.scores(
            "Найди факт, отвечающий на вопрос",
            "В каком городе я живу?",
            docs,
        )?;
        assert!(scores[1] > scores[0]);
        assert!(std::sync::Arc::ptr_eq(
            &index.vector(docs[1])?,
            &index.vector(docs[1])?
        ));
        Ok(())
    }

    #[test]
    fn mean_excludes_padding_not_eos() {
        let mean = masked_mean(&[2., 4., 4., 4., 99., 99.], &[1, 1, 0]).unwrap();
        assert_eq!(mean, [3., 4.]);
        let unit = normalize(mean).unwrap();
        assert!((unit[0] - 0.6).abs() < 1e-6 && (unit[1] - 0.8).abs() < 1e-6);
        assert!(masked_mean(&[1., 2.], &[0]).is_err());
        assert!(normalize(vec![0.]).is_err());
        assert!(normalize(vec![f32::NAN]).is_err());
    }

    #[test]
    #[ignore = "requires local Giga Burnpack"]
    fn matches_transformers() -> anyhow::Result<()> {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/giga-embeddings");
        check_reference(&Embeddings::load(&dir)?, &dir)
    }

    #[test]
    #[ignore = "requires local Giga Burnpack and a device supporting F16"]
    fn mixed_precision_roundtrip() -> Result<()> {
        use burn::module::{Module, ModuleMapper, Param};
        use burn::tensor::DType;

        #[derive(Default)]
        struct Matrices {
            count: usize,
            verify: bool,
        }
        impl ModuleMapper for Matrices {
            fn map_float<const D: usize>(&mut self, p: Param<Tensor<D>>) -> Param<Tensor<D>> {
                if D != 2 {
                    assert_eq!(p.val().dtype(), DType::F32);
                    return p;
                }
                self.count += 1;
                if self.verify {
                    assert_eq!(p.val().dtype(), DType::F16);
                    p
                } else {
                    p.map(|t| t.cast(DType::F16))
                }
            }
        }
        let dir = std::env::var_os("JARVIS_FP16_SOURCE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/giga-embeddings")
            });
        let stage = tempfile::tempdir_in(&dir)?;
        let path = stage.path().join("encoder.bpk");
        std::fs::copy(
            dir.join("tokenizer.json"),
            stage.path().join("tokenizer.json"),
        )?;
        let mut mapper = Matrices::default();
        Embeddings::load(&dir)?
            .model
            .map(&mut mapper)
            .save_into(&mut BurnpackStore::from_file(&path))
            .map_err(|err| anyhow::anyhow!("save Burnpack: {err}"))?;
        assert_eq!(mapper.count, 1 + 28 * 7);
        let mut candidate = Embeddings::load(stage.path())?;
        let mut audit = Matrices {
            verify: true,
            ..Default::default()
        };
        candidate.model = candidate.model.map(&mut audit);
        assert_eq!(audit.count, mapper.count);
        check_reference(&candidate, &dir)?;
        drop(candidate);
        eprintln!("FP16: {} bytes", path.metadata()?.len());
        if let Some(out) = std::env::var_os("JARVIS_FP16_OUTPUT") {
            // Never overwrite the input or an existing output.
            std::fs::hard_link(path, out)?;
        }
        Ok(())
    }

    fn check_reference(model: &Embeddings, dir: &Path) -> Result<()> {
        let reference_path = if std::env::var_os("JARVIS_FP16_SOURCE").is_some() {
            dir.join("reference.json")
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/giga-embeddings/reference.json")
        };
        let reference: Vec<Vec<f32>> = serde_json::from_slice(&std::fs::read(reference_path)?)?;
        let results = [
            model.embed_query(
                "Given a query, retrieve relevant passages",
                "Где столица России?",
            )?,
            model.embed_document("Москва — столица Российской Федерации.")?,
            model.embed_document("Париж — столица Франции.")?,
        ];
        assert_eq!(reference.len(), results.len());
        let dot = |a: &[f32], b: &[f32]| {
            a.iter()
                .zip(b)
                .map(|(&x, &y)| f64::from(x) * f64::from(y))
                .sum::<f64>()
        };
        for i in 1..results.len() {
            let delta = (dot(&results[0], &results[i]) - dot(&reference[0], &reference[i])).abs();
            eprintln!("query/document {i}: delta={delta:.9}");
            assert!(delta < 0.001);
        }
        for (v, r) in results.iter().zip(reference) {
            assert_eq!((v.len(), r.len()), (1024, 1024));

            let norm = dot(v, v).sqrt();
            let cosine = dot(v, &r) / (norm * dot(&r, &r).sqrt());
            eprintln!("cos={cosine:.9} norm={norm:.9}");
            assert!((norm - 1.).abs() < 1e-5 && cosine > 0.9999);
        }
        let a = model.hidden(&[1, 42, 77, 2])?;
        let b = model.hidden(&[1, 42, 78, 2])?;
        assert!(a[..1024].iter().zip(&b).any(|(x, y)| (x - y).abs() > 1e-4));
        Ok(())
    }
}
