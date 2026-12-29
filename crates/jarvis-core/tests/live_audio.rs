//! Живая проверка голосового стека на настоящих моделях:
//! GigaEdge (потоковый синтез) и GigaAM-v4 (распознавание речи).
//!
//! Тесты помечены `#[ignore]`: они поднимают модели на 306 МБ (GigaEdge)
//! и 490 МБ (GigaAM-v4) и считают их на CPU/Metal, поэтому в обычный
//! `cargo test` не попадают.
//!
//! Запуск:
//! ```sh
//! JARVIS_MODELS_DIR=../../models cargo test -p jarvis-core --test live_audio -- --ignored --nocapture
//! ```

use jarvis_core::asr::audiocpp::{GigaAmAsr, Head};
use jarvis_core::tts::SpeechEngine;
use jarvis_core::tts_gigaedge::GigaEdgeEngine;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// Каталог моделей: `JARVIS_MODELS_DIR`, иначе `models/` в корне репозитория.
fn models_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("JARVIS_MODELS_DIR") {
        return PathBuf::from(dir);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(|repo| repo.join("models"))
        .unwrap_or_else(|| PathBuf::from("models"))
}

/// WAV (RIFF, 16-бит PCM) — чтобы послушать результат синтеза.
fn write_wav(path: &Path, samples: &[f32], rate: u32) {
    let bytes = (samples.len() * 2) as u32;
    let mut data = Vec::with_capacity(44 + bytes as usize);
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&(36 + bytes).to_le_bytes());
    data.extend_from_slice(b"WAVEfmt ");
    data.extend_from_slice(&16u32.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&rate.to_le_bytes());
    data.extend_from_slice(&(rate * 2).to_le_bytes());
    data.extend_from_slice(&2u16.to_le_bytes());
    data.extend_from_slice(&16u16.to_le_bytes());
    data.extend_from_slice(b"data");
    data.extend_from_slice(&bytes.to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        data.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, data).expect("записать WAV");
}

/// Потоковый синтез GigaEdge: речь должна приходить чанками, а не одним
/// куском в конце (иначе первый звук задерживается на всю фразу).
#[test]
#[ignore = "нужна модель GigaEdge (306 МБ)"]
fn gigaedge_streaming_works() {
    let engine = GigaEdgeEngine::load("jarvis").expect("не поднять движок GigaEdge");

    let cancel = AtomicBool::new(false);
    let started = std::time::Instant::now();
    let mut chunks = 0usize;
    let mut audio_chunks = 0usize;
    let mut total = 0usize;
    let mut first_chunk_ms = 0u128;
    let mut samples: Vec<f32> = Vec::new();

    engine
        .speak_streaming(
            "Привет! Это проверка потокового синтеза Джарвиса.              Речь должна приходить по частям, а не целиком в конце.",
            1.0,
            &cancel,
            &mut |chunk, _last| {
                chunks += 1;
                if chunks == 1 {
                    first_chunk_ms = started.elapsed().as_millis();
                }
                if !chunk.is_empty() {
                    audio_chunks += 1;
                    total += chunk.len();
                    samples.extend_from_slice(&chunk);
                }
            },
        )
        .expect("синтез не удался");

    println!(
        "GigaEdge: чанков {chunks} (с аудио {audio_chunks}), сэмплов {total}, \
         первый чанк через {first_chunk_ms} мс"
    );
    assert!(
        audio_chunks >= 2,
        "потока нет: всего {audio_chunks} чанк(а) с аудио"
    );
    assert!(total > 24_000, "слишком мало аудио: {total} сэмплов");
    let mut delivered = 0;
    engine
        .speak_streaming(
            "Длинная проверка отмены синтеза. Это продолжение не должно звучать.",
            1.0,
            &cancel,
            &mut |block, last| {
                assert!(!last && !block.is_empty());
                delivered += 1;
                cancel.store(true, std::sync::atomic::Ordering::Release);
            },
        )
        .unwrap();
    assert_eq!(delivered, 1);
    assert!(
        !engine
            .speak("Проверка после отмены.", 1.0)
            .unwrap()
            .is_empty()
    );

    let wav = std::env::temp_dir().join("jarvis_live_tts.wav");
    write_wav(&wav, &samples, 24_000);
    println!("WAV: {}", wav.display());
}

/// GigaAM-v4 на синтезированной речи: сквозной тест «синтез → распознавание».
#[test]
#[ignore = "нужны модели GigaEdge и GigaAM-v4"]
fn gigaam_v4_recognizes_speech() {
    let dir = models_dir();
    let gguf = dir.join("gigaam").join("gigaam-v4-rnnt-f16.gguf");
    assert!(gguf.exists(), "нет модели GigaAM-v4: {}", gguf.display());

    let backend = if cfg!(target_os = "macos") {
        "metal"
    } else {
        "cpu"
    };
    let threads = (std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        / 2)
    .max(1) as i32;

    // Metal может быть недоступен в локальной сборке библиотеки — тогда
    // пробуем CPU, распознавание от этого не меняется.
    let asr = match GigaAmAsr::load(&gguf, backend, threads) {
        Ok(m) => m,
        Err(e) => {
            println!("backend {backend} не подошёл: {e:#}");
            GigaAmAsr::load(&gguf, "cpu", threads).expect("не поднять GigaAM-v4 и на CPU")
        }
    };

    // Речь для распознавания — синтез GigaEdge (24 кГц).
    let engine = GigaEdgeEngine::load("jarvis").expect("не поднять движок GigaEdge");
    let cancel = AtomicBool::new(false);
    let mut samples: Vec<f32> = Vec::new();
    engine
        .speak_streaming(
            "Джарвис готов к работе. Проверка распознавания речи.",
            1.0,
            &cancel,
            &mut |chunk, _last| samples.extend_from_slice(&chunk),
        )
        .expect("синтез не удался");
    assert!(!samples.is_empty(), "синтез вернул пустое аудио");

    // GigaAM ждёт 16 кГц mono.
    let pcm16 = jarvis_core::resample::resample_buffer(&samples, 24_000, 16_000);
    let wav = std::env::temp_dir().join("jarvis_live_asr.wav");
    write_wav(&wav, &pcm16, 16_000);
    println!("WAV: {}", wav.display());
    assert!(pcm16.iter().all(|s| s.is_finite()));

    let text = asr
        .transcribe(&pcm16, Head::E2e)
        .expect("распознавание не удалось");
    let raw = asr
        .transcribe(&pcm16, Head::Raw)
        .expect("raw-голова не удалась");

    println!("GigaAM-v4 e2e: {text:?}");
    println!("GigaAM-v4 raw: {raw:?}");
    assert!(
        !text.trim().is_empty(),
        "распознавание вернуло пустой текст"
    );
}

#[test]
#[ignore = "requires local GigaEdge weights"]
fn tts_retry_after_install_clears_startup_failure() {
    use jarvis_core::tts::{SharedTtsState, VOICE, spawn_tts_loader};
    use std::sync::{Arc, atomic::Ordering};
    let shared = Arc::new(SharedTtsState::new());
    let failed = Arc::new(AtomicBool::new(true));
    spawn_tts_loader(&shared, &failed, VOICE);
    let (slot, _) = shared
        .condvar
        .wait_timeout_while(
            shared.tts.lock().unwrap(),
            std::time::Duration::from_secs(20),
            |slot| slot.is_none(),
        )
        .unwrap();
    let engine = slot.as_ref().expect("TTS did not start");
    assert!(!failed.load(Ordering::Acquire));
    assert!(!engine.speak("Привет, как дела?", 1.0).unwrap().is_empty());
}

#[test]
#[ignore = "requires local GigaEdge and speakrs CPU weights"]
fn speaker_embedding_from_synthesized_audio() -> anyhow::Result<()> {
    let mut pipeline = speakrs::OwnedDiarizationPipeline::from_dir(
        models_dir().join("speakrs"),
        speakrs::ExecutionMode::Cpu,
    )?;
    let engine = GigaEdgeEngine::load("jarvis")?;
    let audio = engine.speak(
        "Добрый день, я готов к работе. Это проверка голосового профиля и распознавания речи.",
        1.0,
    )?;
    let pcm = jarvis_core::resample::resample_buffer(&audio, 24_000, 16_000);
    let result = pipeline.run(&pcm)?;
    assert!(result.embeddings.rows().into_iter().any(|chunk| {
        chunk
            .rows()
            .into_iter()
            .any(|v| v.iter().all(|x| x.is_finite()) && v.iter().any(|x| x.abs() > 1e-6))
    }));
    Ok(())
}
