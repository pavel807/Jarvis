//! Конвертация чекпоинта GigaAM-v4 (safetensors) в GGUF — без внешнего python.
//!
//! Официальный конвертер audio.cpp (tools/gguf/gigaam_asr_convert.py) делает
//! две вещи: перекладывает тензоры под имена, которые ждёт движок (префикс
//! model., без RoPE-таблиц, с транспонированными весами обходных путей), и
//! собирает из них GGUF утилитой audiocpp_gguf. Первая часть — перебор
//! тензоров safetensors, и она делается здесь, на Rust: формат файла
//! простой (8 байт длины + JSON-заголовок + данные), а зависимость от
//! python с numpy/safetensors в приложении не нужна.
//!
//! Вторая часть (сборка GGUF) остаётся за бинарником audiocpp_gguf из
//! сборки audio.cpp.

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// Тип данных тензора safetensors (нужны только те, что встречаются в
/// чекпоинте GigaAM-v4: веса encoder'а в f16, головы и фронтенд в f32).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DType {
    F32,
    F16,
    BF16,
}

impl DType {
    fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "F32" => DType::F32,
            "F16" => DType::F16,
            "BF16" => DType::BF16,
            other => bail!("Тип данных {other} в чекпоинте не поддерживается"),
        })
    }

    fn name(self) -> &'static str {
        match self {
            DType::F32 => "F32",
            DType::F16 => "F16",
            DType::BF16 => "BF16",
        }
    }

    fn size(self) -> usize {
        match self {
            DType::F32 => 4,
            DType::F16 | DType::BF16 => 2,
        }
    }
}

/// Тензор: тип, форма и байты (little-endian, как в safetensors).
#[derive(Clone)]
struct Tensor {
    dtype: DType,
    shape: Vec<usize>,
    data: Vec<u8>,
}

impl Tensor {
    /// Значения в f32 (для транспонирования).
    fn to_f32(&self) -> Result<Vec<f32>> {
        let count = self.data.len() / self.dtype.size();
        let mut out = Vec::with_capacity(count);
        match self.dtype {
            DType::F32 => {
                for chunk in self.data.chunks_exact(4) {
                    out.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
                }
            }
            DType::F16 => {
                for chunk in self.data.chunks_exact(2) {
                    let bits = u16::from_le_bytes([chunk[0], chunk[1]]);
                    out.push(f16_to_f32(bits));
                }
            }
            DType::BF16 => {
                for chunk in self.data.chunks_exact(2) {
                    let bits = u16::from_le_bytes([chunk[0], chunk[1]]) as u32;
                    out.push(f32::from_bits(bits << 16));
                }
            }
        }
        Ok(out)
    }

    /// Собрать тензор из значений f32, сохранив исходный тип данных.
    fn from_f32(dtype: DType, shape: Vec<usize>, values: &[f32]) -> Result<Self> {
        let mut data = Vec::with_capacity(values.len() * dtype.size());
        for v in values {
            match dtype {
                DType::F32 => data.extend_from_slice(&v.to_le_bytes()),
                DType::F16 => data.extend_from_slice(&f32_to_f16(*v).to_le_bytes()),
                DType::BF16 => data.extend_from_slice(&((v.to_bits() >> 16) as u16).to_le_bytes()),
            }
        }
        Ok(Self { dtype, shape, data })
    }
}

/// Прочитать safetensors в карту «имя → тензор».
fn read_safetensors(path: &Path) -> Result<BTreeMap<String, Tensor>> {
    let raw = std::fs::read(path).with_context(|| format!("прочитать {}", path.display()))?;
    if raw.len() < 8 {
        bail!("Файл safetensors слишком короткий: {}", path.display());
    }
    let header_len = u64::from_le_bytes(raw[0..8].try_into().unwrap()) as usize;
    if 8 + header_len > raw.len() {
        bail!(
            "Заголовок safetensors не помещается в файл: {}",
            path.display()
        );
    }
    let header: Value = serde_json::from_slice(&raw[8..8 + header_len])
        .context("разобрать заголовок safetensors")?;
    let data = &raw[8 + header_len..];
    let mut out = BTreeMap::new();
    let Some(map) = header.as_object() else {
        bail!("Заголовок safetensors — не объект");
    };
    for (name, entry) in map {
        if name == "__metadata__" {
            continue;
        }
        let dtype = DType::parse(entry.get("dtype").and_then(|v| v.as_str()).unwrap_or("F32"))?;
        let shape: Vec<usize> = entry
            .get("shape")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_u64())
                    .map(|v| v as usize)
                    .collect()
            })
            .unwrap_or_default();
        let offsets: Vec<usize> = entry
            .get("data_offsets")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_u64())
                    .map(|v| v as usize)
                    .collect()
            })
            .unwrap_or_default();
        if offsets.len() != 2 || offsets[1] > data.len() {
            bail!("Тензор {name}: битые смещения");
        }
        out.insert(
            name.clone(),
            Tensor {
                dtype,
                shape,
                data: data[offsets[0]..offsets[1]].to_vec(),
            },
        );
    }
    Ok(out)
}

/// Записать safetensors (заголовок JSON + данные, выравнивание по 8 байт).
fn write_safetensors(path: &Path, tensors: &BTreeMap<String, Tensor>) -> Result<()> {
    let mut header = Map::new();
    let mut data: Vec<u8> = Vec::new();
    for (name, tensor) in tensors {
        let start = data.len();
        data.extend_from_slice(&tensor.data);
        let end = data.len();
        header.insert(
            name.clone(),
            serde_json::json!({
                "dtype": tensor.dtype.name(),
                "shape": tensor.shape,
                "data_offsets": [start, end],
            }),
        );
    }
    let mut header_bytes =
        serde_json::to_vec(&Value::Object(header)).context("собрать заголовок")?;
    // Данные начинаются с 8-байтной границы: заголовок дополняем пробелами.
    while (8 + header_bytes.len()) % 8 != 0 {
        header_bytes.push(b' ');
    }
    let mut out = Vec::with_capacity(8 + header_bytes.len() + data.len());
    out.extend_from_slice(&(header_bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(&header_bytes);
    out.extend_from_slice(&data);
    std::fs::write(path, out).with_context(|| format!("записать {}", path.display()))?;
    Ok(())
}

/// Половинная точность: f16 → f32 (стандартный разбор IEEE-754).
fn f16_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0f32 } else { 1.0f32 };
    let exp = ((bits >> 10) & 0x1f) as i32;
    let mant = (bits & 0x03ff) as f32;
    let value = match exp {
        0 => {
            if mant == 0.0 {
                0.0
            } else {
                (mant / 1024.0) * 2f32.powi(-14)
            }
        }
        0x1f => {
            if mant == 0.0 {
                f32::INFINITY
            } else {
                f32::NAN
            }
        }
        _ => (1.0 + mant / 1024.0) * 2f32.powi(exp - 15),
    };
    sign * value
}

/// Половинная точность: f32 → f16 (округление к ближайшему, к чётному).
fn f32_to_f16(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x007f_ffff;
    if exp == 0xff {
        // Бесконечность или NaN.
        return sign | 0x7c00 | if mant != 0 { 0x0200 } else { 0 };
    }
    let exp = exp - 127 + 15;
    if exp >= 0x1f {
        return sign | 0x7c00;
    }
    if exp <= 0 {
        if exp < -10 {
            return sign;
        }
        // Субнормальные значения f16.
        let full = mant | 0x0080_0000;
        let shift = (14 - exp) as u32;
        let mut half = (full >> shift) as u16;
        let rem = full & ((1u32 << shift) - 1);
        let halfway = 1u32 << (shift - 1);
        if rem > halfway || (rem == halfway && half & 1 == 1) {
            half += 1;
        }
        return sign | half;
    }
    let mut half = ((exp as u16) << 10) | ((mant >> 13) as u16);
    let rem = mant & 0x1fff;
    if rem > 0x1000 || (rem == 0x1000 && half & 1 == 1) {
        half += 1;
    }
    sign | half
}

/// Транспонировать матрицу (2D): так, как это делает numpy .T.
fn transpose(tensor: &Tensor) -> Result<Tensor> {
    if tensor.shape.len() != 2 {
        bail!(
            "Транспонировать можно только 2D-тензор, а тут {:?}",
            tensor.shape
        );
    }
    let rows = tensor.shape[0];
    let cols = tensor.shape[1];
    let values = tensor.to_f32()?;
    if values.len() != rows * cols {
        bail!(
            "Тензор: форма {:?} не сходится с числом значений {}",
            tensor.shape,
            values.len()
        );
    }
    let mut out = vec![0.0f32; values.len()];
    for r in 0..rows {
        for c in 0..cols {
            out[c * rows + r] = values[r * cols + c];
        }
    }
    Tensor::from_f32(tensor.dtype, vec![cols, rows], &out)
}

/// Собрать конвертированный набор тензоров под имена, которые ждёт audio.cpp.
fn convert_tensors(src: &BTreeMap<String, Tensor>) -> Result<BTreeMap<String, Tensor>> {
    let mut out: BTreeMap<String, Tensor> = BTreeMap::new();
    for (name, tensor) in src {
        let name = name.strip_prefix("model.").unwrap_or(name).to_string();
        // RoPE-таблицы движок считает сам.
        if name.contains(".rope_bank.") {
            continue;
        }
        let tensor = if tensor.shape.is_empty() {
            // Скаляры (нормализация и пр.) пишем как массив из одного числа.
            Tensor {
                dtype: tensor.dtype,
                shape: vec![1],
                data: tensor.data.clone(),
            }
        } else {
            tensor.clone()
        };
        out.insert(name, tensor);
    }
    // Обходные пути стека: OrthogonalLinear ждёт транспонированную копию.
    let extra: Vec<String> = out
        .keys()
        .filter(|n| n.ends_with(".proj.weight") && n.starts_with("encoder.encoder.encoders."))
        .cloned()
        .collect();
    for name in extra {
        let tensor = out.get(&name).cloned().expect("тензор только что был");
        let t = transpose(&tensor)?;
        out.insert(format!("{name}_t"), t);
    }
    Ok(out)
}

/// Конвертировать снимок GigaAM-v4 в GGUF.
///
/// `snapshot` — каталог с model.safetensors, config.json и двумя
/// SentencePiece-токенизаторами; `out_gguf` — файл пакета;
/// `converter` — бинарник audiocpp_gguf; `spec` — JSON спека модели.
/// Параметры энкодера Zapformer, которые движок ждёт массивами целых.
const ZAPFORMER_STACK_KEYS: &[&str] = &[
    "encoder_dim",
    "num_encoder_layers",
    "num_heads",
    "query_head_dim",
    "value_head_dim",
    "feedforward_multiple",
    "conv_params",
];

/// Значения параметра энкодера: в чекпойнте это "a,b,c" (строка), одно
/// число или список. Движок (audio.cpp 0.9.7+) ждёт массив целых — по
/// одному значению на стек.
fn zapformer_values(encoder: &Map<String, Value>, key: &str, count: Option<usize>) -> Result<Vec<i64>> {
    let value = encoder
        .get(key)
        .with_context(|| format!("в конфиге энкодера нет {key}"))?;
    let mut values: Vec<i64> = match value {
        Value::String(text) => text
            .split(',')
            .map(|part| {
                part.trim()
                    .parse::<i64>()
                    .with_context(|| format!("{key}: «{part}» не число"))
            })
            .collect::<Result<Vec<i64>>>()?,
        Value::Number(number) => vec![number.as_i64().context("не целое число")?],
        Value::Array(items) => items
            .iter()
            .map(|item| {
                item.as_i64()
                    .with_context(|| format!("{key}: не целое число в списке"))
            })
            .collect::<Result<Vec<i64>>>()?,
        _ => bail!("{key}: неожиданный тип значения"),
    };
    if let Some(count) = count {
        if values.len() == 1 {
            values = values.repeat(count);
        }
        if values.len() != count {
            bail!("{key}: {} значений вместо {count}", values.len());
        }
    }
    Ok(values)
}

/// Переписать настройки энкодера Zapformer массивами целых — так их ждёт
/// audio.cpp. Без этого движок отвергает модель: «frontend_channels must
/// be an integer array of the expected length».
fn normalize_zapformer_encoder(cfg: &mut Value) -> Result<()> {
    let Some(encoder) = cfg.get_mut("encoder").and_then(Value::as_object_mut) else {
        // Не Zapformer (v3 и старше) — трогать нечего.
        return Ok(());
    };
    let stacks = zapformer_values(encoder, "downsampling_factor", None)?;
    let count = stacks.len();
    encoder.insert(
        "downsampling_factor".to_string(),
        Value::Array(stacks.iter().map(|v| Value::from(*v)).collect()),
    );
    let frontend = zapformer_values(encoder, "frontend_channels", Some(3))?;
    encoder.insert(
        "frontend_channels".to_string(),
        Value::Array(frontend.iter().map(|v| Value::from(*v)).collect()),
    );
    for key in ZAPFORMER_STACK_KEYS {
        if *key == "query_head_dim" && encoder.get(*key).is_none() {
            continue;
        }
        let values = zapformer_values(encoder, key, Some(count))?;
        encoder.insert(
            (*key).to_string(),
            Value::Array(values.iter().map(|v| Value::from(*v)).collect()),
        );
    }
    if !encoder.contains_key("query_head_dim") {
        let dims = zapformer_values(encoder, "encoder_dim", Some(count))?;
        let heads = zapformer_values(encoder, "num_heads", Some(count))?;
        let derived: Vec<i64> = dims
            .iter()
            .zip(heads.iter())
            .map(|(d, h)| d / h)
            .collect();
        encoder.insert(
            "query_head_dim".to_string(),
            Value::Array(derived.iter().map(|v| Value::from(*v)).collect()),
        );
    }
    Ok(())
}

pub fn convert_v4_to_gguf(
    snapshot: &Path,
    out_gguf: &Path,
    converter: &Path,
    spec: &str,
) -> Result<()> {
    let staging = snapshot.join("converted");
    std::fs::create_dir_all(&staging)
        .with_context(|| format!("не создать {}", staging.display()))?;

    // 1. Тензоры: снимок → переложенный safetensors.
    let source = read_safetensors(&snapshot.join("model.safetensors"))
        .context("прочитать веса GigaAM-v4")?;
    let tensors = convert_tensors(&source)?;
    let staged_weights = staging.join("model.safetensors");
    write_safetensors(&staged_weights, &tensors).context("записать подготовленные веса")?;

    // 2. Конфиг: движок ждёт внутренний объект cfg, а не обёртку HF.
    let raw_config: Value = serde_json::from_str(
        &std::fs::read_to_string(snapshot.join("config.json")).context("прочитать config.json")?,
    )
    .context("разобрать config.json")?;
    let mut cfg = raw_config.get("cfg").cloned().unwrap_or(raw_config.clone());
    normalize_zapformer_encoder(&mut cfg)?;
    let config_path = staging.join("config.json");
    std::fs::write(&config_path, serde_json::to_string_pretty(&cfg)?)
        .context("записать config.json")?;

    // 3. Токенизаторы обеих голов — в пакет как sidecar.
    let mut tokenizers = Vec::new();
    for name in ["e2e_tokenizer.model", "raw_tokenizer.model"] {
        let src = snapshot.join(name);
        if src.exists() {
            std::fs::copy(&src, staging.join(name))
                .with_context(|| format!("скопировать {}", src.display()))?;
            tokenizers.push(name);
        }
    }
    let spec_path = staging.join("gigaam_asr_spec.json");
    std::fs::write(&spec_path, spec).context("записать спеку модели")?;

    // 4. Сборка GGUF.
    if let Some(parent) = out_gguf.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let mut cmd = std::process::Command::new(converter);
    cmd.arg("--input")
        .arg(&staged_weights)
        .arg("--output")
        .arg(out_gguf)
        .arg("--type")
        .arg("orig")
        .arg("--family")
        .arg("gigaam_asr")
        .arg("--model-spec")
        .arg(&spec_path)
        .arg("--root")
        .arg(&staging)
        .arg("--sidecar")
        .arg(format!("{}={}", config_path.display(), "config.json"));
    for name in &tokenizers {
        cmd.arg("--sidecar")
            .arg(format!("{}={}", staging.join(name).display(), name));
    }
    cmd.arg("--overwrite");
    let output = cmd
        .output()
        .with_context(|| format!("не запустить {}", converter.display()))?;
    if !output.status.success() {
        bail!(
            "Сборка GGUF не удалась ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    if !out_gguf.exists() {
        bail!("После сборки нет файла {}", out_gguf.display());
    }
    Ok(())
}
