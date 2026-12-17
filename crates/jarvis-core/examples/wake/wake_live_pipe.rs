//! Временная диагностика: живой путь целиком.
//!
//! Микрофон (48 кГц, чанки по 512) -> потоковый ресемплер -> 16 кГц ->
//! WakeWorker (как в движке) -> срабатывание.
use jarvis_core::stt::Stt;
use jarvis_core::wake::create_engine;
use jarvis_core::wake_worker::WakeWorker;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn read_mono(path: &str) -> (Vec<f32>, usize) {
    let mut r = hound::WavReader::open(path).unwrap();
    let spec = r.spec();
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().map(|s| s.unwrap_or(0.0)).collect(),
        hound::SampleFormat::Int => r
            .samples::<i32>()
            .map(|s| s.unwrap_or(0) as f32 / (1i32 << (spec.bits_per_sample - 1)) as f32)
            .collect(),
    };
    let mono: Vec<f32> = if spec.channels == 1 {
        raw
    } else {
        raw.chunks(spec.channels as usize)
            .map(|c| c.iter().sum::<f32>() / c.len() as f32)
            .collect()
    };
    (mono, spec.sample_rate as usize)
}

fn main() -> anyhow::Result<()> {
    jarvis_core::init_tuning();
    let args: Vec<String> = std::env::args().collect();
    let file = args.get(1).cloned().unwrap_or_default();
    let phrase = args.get(2).cloned().unwrap_or_else(|| "джарвис".into());
    let mic_rate: usize = args.get(3).and_then(|v| v.parse().ok()).unwrap_or(48_000);
    let frame: usize = args.get(4).and_then(|v| v.parse().ok()).unwrap_or(512);
    let gain: f32 = args.get(5).and_then(|v| v.parse().ok()).unwrap_or(1.0);
    let noise: f32 = args.get(6).and_then(|v| v.parse().ok()).unwrap_or(0.0);

    let (mono, src_rate) = read_mono(&file);
    let mic = jarvis_core::audio::resample_audio(&mono, src_rate, mic_rate);
    let mut sig: Vec<f32> = mic.iter().map(|s| s * gain).collect();
    if noise > 0.0 {
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        for s in sig.iter_mut() {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let n = ((seed >> 40) as f32 / 8_388_608.0) - 1.0;
            *s += n * noise;
        }
    }
    let rms = (sig.iter().map(|x| x * x).sum::<f32>() / sig.len() as f32).sqrt();

    println!(
        "фраза «{}», микрофон {} Гц, чанк {}, gain {}, шум {}, RMS {:.4}",
        phrase, mic_rate, frame, gain, noise, rms
    );

    let stt = Arc::new(Mutex::new(Stt::load(&jarvis_core::paths::models_dir())?));
    let det = create_engine(&stt, &phrase, -0.13, 3000)?;
    let worker = WakeWorker::spawn(det);

    let mut resampler = jarvis_core::resample::Resampler::new(mic_rate, 16_000)?;
    let mut stream = vec![0.0f32; mic_rate * 3];
    stream.extend_from_slice(&sig);
    stream.extend(std::iter::repeat_n(0.0f32, mic_rate * 3));

    let mut fired = false;
    let mut frames = 0usize;
    for chunk in stream.chunks(frame) {
        frames += 1;
        let mut out = Vec::new();
        resampler.process(chunk, &mut out);
        if !out.is_empty() {
            worker.push_audio(out);
        }
        while let Some(reply) = worker.take_reply() {
            if let Some(hit) = reply.hit {
                fired = true;
                println!(
                    "СРАБОТАЛО: «{}» счёт {:.3} (после {} кадров)",
                    hit.name, hit.score, frames
                );
                println!("   диаг: {}", reply.diag);
            } else if reply.score.is_some() {
                println!(
                    "   near-miss: счёт {:?} декод «{}» правок {:?}",
                    reply.score, reply.decoded, reply.edits
                );
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(50));
        while let Some(reply) = worker.take_reply() {
            if let Some(hit) = reply.hit {
                fired = true;
                println!("СРАБОТАЛО (хвост): «{}» счёт {:.3}", hit.name, hit.score);
            }
        }
    }
    println!(
        "{}",
        if fired {
            "СРАБОТАЛО"
        } else {
            "НЕ СРАБОТАЛО"
        }
    );
    Ok(())
}
