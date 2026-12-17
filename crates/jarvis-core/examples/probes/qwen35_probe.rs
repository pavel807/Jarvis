//! Численная сверка реализации Qwen3.5 на burn: печатает топ-5 логитов
//! для фиксированной последовательности токенов.
//!
//! Использование:
//! ```text
//! cargo run -p jarvis-core --example qwen35_probe -- models/qwen3.5-0.8b
//! ```

use jarvis_core::llm::burn_common::pick_device;
use jarvis_core::llm::qwen35::Qwen35Model;
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "models/qwen3.5-0.8b".to_string()),
    );
    let device = pick_device();
    let model = Qwen35Model::load(&dir, &device)?;
    let mut cache = model.new_cache();

    let ids: Vec<u32> = vec![1, 2, 3, 4, 5, 6, 7, 8];
    let logits = model.forward(&ids, 0, &mut cache)?;
    let vals: Vec<f32> = logits
        .cast(burn::tensor::DType::F32)
        .into_data()
        .try_to_vec::<f32>()
        .map_err(|e| anyhow::anyhow!("Не удалось прочитать логиты: {e}"))?;

    println!("BURN len={}", vals.len());
    let mut idx: Vec<usize> = (0..vals.len()).collect();
    idx.sort_by(|a, b| vals[*b].partial_cmp(&vals[*a]).unwrap());
    for (pos, i) in idx.iter().take(5).enumerate() {
        println!("BURN top{pos} id={i} logit={:.6}", vals[*i]);
    }
    println!("BURN head {:?}", &vals[..8]);
    let checksum: f64 = vals.iter().map(|v| *v as f64).sum();
    println!("BURN checksum {checksum:.6}");
    println!("BURN argmax {}", idx[0]);

    // Выгрузка логитов для точного сравнения.
    let mut bytes: Vec<u8> = Vec::with_capacity(vals.len() * 4);
    for v in &vals {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write("/tmp/burn_logits.bin", &bytes).unwrap();

    // Декод: один токен на позиции 8 (проверка KV-кэша).
    let step = model.forward(&[9], ids.len(), &mut cache)?;
    let step_vals: Vec<f32> = step
        .cast(burn::tensor::DType::F32)
        .into_data()
        .try_to_vec::<f32>()
        .map_err(|e| anyhow::anyhow!("Не удалось прочитать логиты: {e}"))?;
    let mut sb: Vec<u8> = Vec::with_capacity(step_vals.len() * 4);
    for v in &step_vals {
        sb.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write("/tmp/burn_logits_step.bin", &sb).unwrap();
    let mut sidx: Vec<usize> = (0..step_vals.len()).collect();
    sidx.sort_by(|a, b| step_vals[*b].partial_cmp(&step_vals[*a]).unwrap());
    println!(
        "BURN step top0 id={} logit={:.6}",
        sidx[0], step_vals[sidx[0]]
    );
    Ok(())
}
