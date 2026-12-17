//! Реальный конвейер озвучки без колонок: боевые normalize → split_speech →
//! speak_streaming (как в плеере). Пишет WAV-куски в /tmp/jarvis_real_*.wav —
//! можно прослушать ровно то, что услышит пользователь, и меряет TTFA
//! (до первого звука) и время синтеза каждого куска.
//!
//! USAGE: cargo run --example tts_real -p jarvis-core -- [текст]
//! Текст по умолчанию — реалистичный ответ Джарвиса с цифрами и именем.

use anyhow::Result;
use jarvis_core::tts::SpeechEngine;
use jarvis_core::tts::open_omnivoice_voice;
use std::sync::Arc;

fn main() -> Result<()> {
    jarvis_core::init_tuning();
    let voice_name = std::env::var("JARVIS_SMOKE_VOICE").unwrap_or_else(|_| "jarvis".into());
    let engine: Arc<dyn SpeechEngine> = open_omnivoice_voice(&voice_name)?;

    let default_text = "Сэр, все системы работают в штатном режиме. Курс установлен, скорость \
максимальная. Обнаружено входящее сообщение от полковника Флэнегана, содержащее семнадцать \
документов и три приложения. Рекомендую ознакомиться в ближайшее время. Также напомню: в \
половине восьмого у вас встреча с представителями Stark Industries.";
    let text = std::env::args()
        .nth(1)
        .unwrap_or_else(|| default_text.into());

    // Боевой конвейер плеера: нормализация → куски ≤180 симв.
    let text = jarvis_core::tts_normalizer::normalize(&text);
    let chunks = jarvis_core::tts::split_speech(&text, 180);
    println!(
        "текст {} симв → {} куска/кусков",
        text.chars().count(),
        chunks.len()
    );

    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut first_audio: Option<std::time::Duration> = None;
    let started = std::time::Instant::now();
    let mut total_audio = 0f32;
    let mut chunk_index = 0usize;

    for (i, chunk) in chunks.iter().enumerate() {
        let chunk_started = std::time::Instant::now();
        let mut audio: Vec<f32> = Vec::new();
        let mut last_flag = false;
        engine.speak_streaming(chunk, 1.0, &cancel, &mut |block, last| {
            if first_audio.is_none() {
                first_audio = Some(chunk_started.elapsed());
                println!(
                    "🔊 TTFA (кусок 1): {:.2} с",
                    first_audio.unwrap().as_secs_f32()
                );
            }
            last_flag = last;
            audio.extend_from_slice(&block);
        })?;
        let chunk_secs = chunk_started.elapsed().as_secs_f32();
        let audio_secs = audio.len() as f32 / engine.sample_rate() as f32;
        total_audio += audio_secs;

        let path = format!("/tmp/jarvis_real_{i}.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: engine.sample_rate(),
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec)?;
        for s in &audio {
            writer.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
        }
        writer.finalize()?;
        println!(
            "кусок {i} ({}): {} симв → {:.1} с аудио за {:.1} с, {}",
            if last_flag {
                "последний"
            } else {
                "..."
            },
            chunk.chars().count(),
            audio_secs,
            chunk_secs,
            path
        );
        chunk_index += 1;
    }

    println!(
        "ИТОГО: кусков {chunk_index}, аудио {total_audio:.1} с, полный конвейер {:.1} с, TTFA {:.2} с",
        started.elapsed().as_secs_f32(),
        first_audio.map(|t| t.as_secs_f32()).unwrap_or(0.0)
    );
    Ok(())
}
