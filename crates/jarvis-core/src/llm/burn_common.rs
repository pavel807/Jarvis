//! Фундамент локального LLM на burn 0.22 (CubeCL + kernel fusion).
//!
//! Здесь три вещи, общие для всех архитектур:
//!
//! 1. **Устройство.** Единственный backend — wgpu (Metal на macOS, Vulkan и
//!    DX12 на Windows и Linux), поэтому достаточно `Device::default()`:
//!    burn выбирает его первым. CPU-бэкенд не включён намеренно (он тянет
//!    prebuilt-LLVM под динамическую CRT и ломает линковку на Windows),
//!    а без GPU остаются бэкенд uzu и облачное API.
//! 2. **Чтение весов.** `burn::store` завязан на систему Module/Record, а
//!    модели здесь рукописные, поэтому safetensors читаем сами: первые 8 байт
//!    файла — длина JSON-заголовка, дальше заголовок, дальше сами данные.
//!    Файл открывается через mmap: 1.7 ГБ весов не копируются в RAM целиком.
//! 3. **Математика.** RMSNorm (обычный и zero-centered), каузальная маска и
//!    таблицы RoPE — то, что повторяется в каждой архитектуре.
//!
//! Про dtype: веса лежат в том же dtype, что и в чекпоинте (bf16), — это вдвое
//! меньше памяти и вдвое меньше трафика к GPU, чем f32. Математика, где
//! чувствительна к округлению (RMSNorm, softmax, рекуррентность дельта-правила),
//! считается в f32 — как в референсе PyTorch.

use anyhow::{Context, Result, bail};
use burn::prelude::*;
use burn::tensor::{Tensor, TensorCreationOptions, TensorData};
use std::collections::HashMap;
use std::path::PathBuf;

/// Тип данных burn (bf16, f32, ...).
pub type DType = burn::tensor::DType;

/// Потолок таблиц RoPE. У моделей `max_position_embeddings` — сотни тысяч,
/// держать таблицу такого размера незачем: промпт с ответом заведомо
/// укладываются в 8k токенов.
pub const ROPE_TABLE_MAX_SEQ: usize = 8192;

/// Устройство для инференса: GPU через wgpu (Metal/Vulkan/DX12).
///
/// `Device::default()` в burn выбирает лучший доступный backend, а wgpu
/// в списке первый — значит это GPU. CPU-фича у burn не включена: она
/// тянет cubecl-cpu с prebuilt-LLVM под динамическую CRT, и на Windows
/// линковка падала с LNK2038. Без GPU остаются бэкенд uzu и облако.
pub fn pick_device() -> Device {
    let device = Device::default();
    println!("✅ LLM: устройство burn {device:?}");
    device
}

// =========================================================================
// Чтение safetensors
// =========================================================================

/// Описание одного тензора внутри safetensors-файла.
struct TensorEntry {
    /// Индекс файла в [`Weights::files`].
    file: usize,
    /// Тип данных в чекпоинте.
    dtype: DType,
    /// Форма тензора.
    shape: Vec<usize>,
    /// Смещение и длина данных в файле (от начала блока данных).
    start: usize,
    end: usize,
}

/// Веса модели: несколько safetensors-файлов, общий доступ по имени тензора.
///
/// Файлы открываются через mmap: байты не копируются в RAM целиком, тензор
/// читается прямо из отображения при создании на устройстве.
pub struct Weights {
    /// Отображения файлов (данные + заголовок).
    files: Vec<memmap2::Mmap>,
    /// Имя тензора → где он лежит.
    entries: HashMap<String, TensorEntry>,
}

impl Weights {
    /// Открывает safetensors-файлы и строит индекс тензоров.
    pub fn open(paths: &[PathBuf]) -> Result<Self> {
        let mut files = Vec::with_capacity(paths.len());
        let mut entries: HashMap<String, TensorEntry> = HashMap::new();

        for path in paths {
            let file = std::fs::File::open(path)
                .with_context(|| format!("Не удалось открыть веса {}", path.display()))?;
            // SAFETY: отображение только для чтения, файл модели не меняется
            // во время работы приложения (тот же паттерн, что был в candle).
            let mmap = unsafe { memmap2::Mmap::map(&file) }
                .with_context(|| format!("Не удалось отобразить веса {}", path.display()))?;

            if mmap.len() < 8 {
                bail!("Файл весов {} слишком короткий", path.display());
            }
            let header_len = u64::from_le_bytes(mmap[0..8].try_into().unwrap()) as usize;
            let header_end = 8 + header_len;
            if header_end > mmap.len() {
                bail!(
                    "Файл весов {} повреждён: заголовок не помещается",
                    path.display()
                );
            }
            let header: serde_json::Value = serde_json::from_slice(&mmap[8..header_end])
                .with_context(|| format!("Файл весов {}: заголовок не JSON", path.display()))?;

            let file_index = files.len();
            let object = header
                .as_object()
                .with_context(|| format!("Файл весов {}: заголовок не объект", path.display()))?;
            for (name, info) in object {
                // Служебный ключ с метаданными — не тензор.
                if name == "__metadata__" {
                    continue;
                }
                let dtype = parse_dtype(&info["dtype"])
                    .with_context(|| format!("Файл весов {}: тензор {name}", path.display()))?;
                let shape = info["shape"]
                    .as_array()
                    .with_context(|| format!("Тензор {name}: нет формы"))?
                    .iter()
                    .map(|v| v.as_u64().unwrap_or(0) as usize)
                    .collect::<Vec<_>>();
                let offsets = info["data_offsets"]
                    .as_array()
                    .with_context(|| format!("Тензор {name}: нет смещений"))?;
                let start = offsets.first().and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let end = offsets.get(1).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                entries.insert(
                    name.clone(),
                    TensorEntry {
                        file: file_index,
                        dtype,
                        shape,
                        start: header_end + start,
                        end: header_end + end,
                    },
                );
            }

            files.push(mmap);
        }

        Ok(Self { files, entries })
    }

    /// Есть ли в весах тензор с таким именем.
    pub fn has(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    /// Тензор в dtype чекпоинта.
    pub fn tensor<const D: usize>(&self, name: &str, device: &Device) -> Result<Tensor<D>> {
        self.tensor_as(name, device, None)
    }

    /// Тензор с заданным dtype: если dtype чекпоинта другой, вес
    /// приводится (например, `A_log` из bf16 в f32).
    pub fn tensor_as<const D: usize>(
        &self,
        name: &str,
        device: &Device,
        dtype: Option<DType>,
    ) -> Result<Tensor<D>> {
        let entry = self
            .entries
            .get(name)
            .with_context(|| format!("В весах нет тензора {name}"))?;
        if entry.shape.len() != D {
            bail!(
                "Тензор {name}: ожидался ранг {D}, в чекпоинте {}",
                entry.shape.len()
            );
        }
        let file = &self.files[entry.file];
        if entry.end > file.len() {
            bail!("Тензор {name}: данные выходят за пределы файла");
        }
        let bytes = file[entry.start..entry.end].to_vec();
        let data = TensorData::from_bytes_vec(bytes, entry.shape.clone(), entry.dtype);
        let target = dtype.unwrap_or(entry.dtype);
        let options = TensorCreationOptions::new(device.clone()).with_dtype(target);
        Ok(Tensor::<D>::from_data(data, options))
    }
}

/// Тип данных safetensors → тип данных burn.
fn parse_dtype(value: &serde_json::Value) -> Result<DType> {
    let name = value
        .as_str()
        .with_context(|| "dtype не строка")?
        .to_ascii_uppercase();
    Ok(match name.as_str() {
        "F64" => DType::F64,
        "F32" => DType::F32,
        "F16" => DType::F16,
        "BF16" => DType::BF16,
        "I64" => DType::I64,
        "I32" => DType::I32,
        "I16" => DType::I16,
        "I8" => DType::I8,
        "U64" => DType::U64,
        "U32" => DType::U32,
        "U16" => DType::U16,
        "U8" => DType::U8,
        "BOOL" => DType::Bool(burn::tensor::BoolStore::U8),
        other => bail!("Неизвестный dtype весов: {other}"),
    })
}

// =========================================================================
// Линейный слой
// =========================================================================

/// Линейный слой без bias: `y = x · W`, где вес лежит в раскладке
/// `[in, out]` — так же, как в `burn::nn::Linear`.
///
/// В safetensors веса лежат в раскладке `[out, in]` (как в PyTorch), поэтому
/// при загрузке они транспонируются. Транспонированный **вид** заметно
/// медленнее (matmul читает вес не по порядку — замер: ×19), поэтому
/// транспонирование материализуется один раз при загрузке, прямо на
/// устройстве, без захода в RAM.
pub struct Linear {
    w: Tensor<2>,
}

impl Linear {
    /// Загружает вес `name` и приводит его к раскладке `[in, out]`.
    pub fn load(
        weights: &Weights,
        name: &str,
        out: usize,
        inn: usize,
        device: &Device,
    ) -> Result<Self> {
        let w = weights
            .tensor::<2>(name, device)
            .with_context(|| format!("Нет веса {name}"))?;
        let [w_out, w_in] = w.dims();
        if w_out != out || w_in != inn {
            bail!("Вес {name}: ожидалась форма [{out}, {inn}], получена [{w_out}, {w_in}]");
        }
        Ok(Self {
            w: w.t().reshape([inn, out]),
        })
    }

    /// Линейный слой из уже готового тензора `[in, out]`.
    pub fn from_tensor(w: Tensor<2>) -> Self {
        Self { w }
    }

    /// Прямой проход: `x` — `[seq, in]`, результат — `[seq, out]`.
    pub fn forward(&self, x: &Tensor<2>) -> Tensor<2> {
        x.clone().matmul(self.w.clone())
    }
}

// =========================================================================
// Нормализация
// =========================================================================

/// RMSNorm по последней размерности: `x · rsqrt(mean(x²) + eps) · w`.
///
/// Считается в f32 (как в PyTorch): округление bf16 в норме заметно бьёт по
/// качеству ответов, а веса при этом остаются в чекпоинтовом dtype.
pub fn rms_norm<const D: usize>(x: &Tensor<D>, weight: &Tensor<1>, eps: f64) -> Tensor<D> {
    let dtype = x.dtype();
    let xf = x.clone().cast(DType::F32);
    let var = xf.clone().powf_scalar(2.0).mean_dim(D - 1);
    let scale = var.add_scalar(eps).sqrt().recip().expand(x.dims());
    let normed = xf.mul(scale);
    normed
        .mul(weight.clone().cast(DType::F32).expand(x.dims()))
        .cast(dtype)
}

/// Zero-centered RMSNorm Qwen3.5: вес хранится как отклонение от единицы
/// и применяется как `1 + weight`.
pub fn rms_norm_zero_centered<const D: usize>(
    x: &Tensor<D>,
    weight: &Tensor<1>,
    eps: f64,
) -> Tensor<D> {
    let dtype = x.dtype();
    let xf = x.clone().cast(DType::F32);
    let var = xf.clone().powf_scalar(2.0).mean_dim(D - 1);
    let scale = var.add_scalar(eps).sqrt().recip().expand(x.dims());
    let normed = xf.mul(scale);
    let gain = weight
        .clone()
        .cast(DType::F32)
        .add_scalar(1.0)
        .expand(x.dims());
    normed.mul(gain).cast(dtype)
}

// =========================================================================
// Каузальная маска
// =========================================================================

/// Каузальная маска `(seq, total)`: ноль — где можно смотреть, минус
/// бесконечность — где нельзя. Маска нужна только при `seq > 1`: на декоде
/// (один токен) смотрим на весь накопленный контекст.
pub fn causal_mask(seq: usize, total: usize, start_pos: usize, device: &Device) -> Tensor<2> {
    let data: Vec<f32> = (0..seq)
        .flat_map(|i| {
            (0..total).map(move |j| {
                if j <= start_pos + i {
                    0.0
                } else {
                    f32::NEG_INFINITY
                }
            })
        })
        .collect();
    Tensor::<2>::from_data(TensorData::new(data, [seq, total]), device)
}

// =========================================================================
// RoPE
// =========================================================================

/// Пред-вычисленные таблицы RoPE: cos/sin всех позиций до `max_seq`.
pub struct RopeTables {
    /// `(max_seq, rotary_dim / 2)`, f32.
    pub cos: Tensor<2>,
    /// `(max_seq, rotary_dim / 2)`, f32.
    pub sin: Tensor<2>,
}

/// Строит таблицы RoPE: `inv_freq[i] = θ^(-2i/rotary_dim)`.
pub fn build_rope_tables(
    max_seq: usize,
    rotary_dim: usize,
    theta: f32,
    device: &Device,
) -> RopeTables {
    let half = rotary_dim / 2;
    let inv_freq: Vec<f32> = (0..half)
        .map(|i| 1f32 / theta.powf((2 * i) as f32 / rotary_dim as f32))
        .collect();
    let positions: Vec<f32> = (0..max_seq).map(|i| i as f32).collect();

    let inv = Tensor::<2>::from_data(TensorData::new(inv_freq, [1, half]), device);
    let pos = Tensor::<2>::from_data(TensorData::new(positions, [max_seq, 1]), device);
    let freqs = pos.mul(inv.expand([max_seq, half]));
    RopeTables {
        cos: freqs.clone().cos(),
        sin: freqs.sin(),
    }
}

/// RoPE (rotate_half) по готовым таблицам: позиции `start_pos..start_pos+seq`
/// применяются к тензору `(seq, heads, head_dim)`.
///
/// Считается в f32: углы накапливаются с позицией, и округление bf16 в
/// cos/sin заметно уводит дальние позиции.
pub fn rope_cached(x: &Tensor<3>, tables: &RopeTables, start_pos: usize) -> Tensor<3> {
    let [seq, _heads, hd] = x.dims();
    let half = hd / 2;

    let cos = tables
        .cos
        .clone()
        .slice_dim(0, start_pos..start_pos + seq)
        .unsqueeze_dim::<3>(1); // (seq, 1, half)
    let sin = tables
        .sin
        .clone()
        .slice_dim(0, start_pos..start_pos + seq)
        .unsqueeze_dim::<3>(1); // (seq, 1, half)

    let xf = x.clone().cast(DType::F32);
    let x1 = xf.clone().slice_dim(2, 0..half); // (seq, heads, half)
    let x2 = xf.clone().slice_dim(2, half..hd); // (seq, heads, half)

    let cos_e = cos.expand(x1.dims());
    let sin_e = sin.expand(x1.dims());

    let out1 = x1
        .clone()
        .mul(cos_e.clone())
        .sub(x2.clone().mul(sin_e.clone()));
    let out2 = x2.mul(cos_e).add(x1.mul(sin_e));

    Tensor::cat(vec![out1, out2], 2).cast(x.dtype())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_transposes_weights() {
        let dev = Device::default();
        // Вес в раскладке PyTorch [out, in] = [[1, 2, 3], [4, 5, 6]].
        let w = Tensor::<2>::from_data(
            TensorData::new(vec![1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0], [2, 3]),
            &dev,
        );
        let layer = Linear::from_tensor(w.t().reshape([3, 2]));
        let x = Tensor::<2>::from_data(TensorData::new(vec![1.0f32, 1.0, 1.0], [1, 3]), &dev);
        let y = layer.forward(&x).into_data().try_to_vec::<f32>().unwrap();
        // [1,1,1] · [[1,4],[2,5],[3,6]] = [6, 15]
        assert_eq!(y, vec![6.0, 15.0]);
    }

    #[test]
    fn rms_norm_normalizes() {
        let dev = Device::default();
        let x = Tensor::<2>::from_data(TensorData::new(vec![3.0f32, 4.0], [1, 2]), &dev);
        let w = Tensor::<1>::from_data(TensorData::new(vec![1.0f32, 1.0], [2]), &dev);
        let y = rms_norm(&x, &w, 1e-6)
            .into_data()
            .try_to_vec::<f32>()
            .unwrap();
        // RMSNorm делит на sqrt(среднего квадратов), а не на корень суммы.
        let norm = ((9.0f32 + 16.0) / 2.0).sqrt();
        assert!((y[0] - 3.0 / norm).abs() < 1e-5);
        assert!((y[1] - 4.0 / norm).abs() < 1e-5);
    }

    #[test]
    fn causal_mask_blocks_future() {
        let dev = Device::default();
        let m = causal_mask(3, 3, 0, &dev)
            .into_data()
            .try_to_vec::<f32>()
            .unwrap();
        assert_eq!(m[0], 0.0);
        assert_eq!(m[1], f32::NEG_INFINITY);
        assert_eq!(m[3], 0.0);
        assert_eq!(m[4], 0.0);
        assert_eq!(m[5], f32::NEG_INFINITY);
    }
}
