//! Проверка живого потока распознавания: промежуточный текст приходит
//! по ходу речи, а итог совпадает с офлайном.
//!
//! Нужна модель GigaAM-v4: без неё (CI, свежая установка) проверка
//! пропускается — так же, как проверка совместимости audio.cpp.

use jarvis_core::asr::audiocpp::gguf_path;
use jarvis_core::audio::resample_audio;
use jarvis_core::paths;
use jarvis_core::stt::Stt;
use std::path::Path;

/// Прочитать wav и привести к моно 16 кГц f32.
fn read_wav_16k(path: &Path) -> Option<Vec<f32>> {
    let mut reader = hound::WavReader::open(path).ok()?;
    let spec = reader.spec();
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().map(|s| s.unwrap_or(0.0)).collect(),
        hound::SampleFormat::Int => reader
            .samples::<i32>()
            .map(|s| s.unwrap_or(0) as f32 / (1i32 << (spec.bits_per_sample - 1)) as f32)
            .collect(),
    };
    let mono: Vec<f32> = if spec.channels == 1 {
        raw
    } else {
        raw.chunks(spec.channels as usize)
            .map(|c| c.iter().sum::<f32>() / spec.channels as f32)
            .collect()
    };
    Some(resample_audio(&mono, spec.sample_rate as usize, 16_000))
}

/// Чанк микрофона: примерно столько, сколько приходит в движок.
const CHUNK: usize = 16_000 * 85 / 1000;

#[test]
fn живой_поток_даёт_текст_и_совпадает_с_офлайном() {
    let models_dir = paths::models_dir();
    if !gguf_path(&models_dir).exists() {
        eprintln!("модель GigaAM-v4 не найдена — проверка пропущена");
        return;
    }
    // Образец речи лежит в репозитории: cargo запускает тест из каталога
    // крейта, поэтому путь строим от него вверх.
    let wav = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources/audio/ok3.wav");
    let Some(audio) = read_wav_16k(&wav) else {
        eprintln!("нет образца речи — проверка пропущена");
        return;
    };

    let mut stt = match Stt::load(&models_dir) {
        Ok(stt) => stt,
        Err(e) => {
            eprintln!("модель не поднялась: {e:#} — проверка пропущена");
            return;
        }
    };

    let offline = stt.transcribe(&audio).expect("оффлайн-распознавание");

    assert!(
        !offline.trim().is_empty(),
        "на образце речи получен пустой текст"
    );
    // Живой проход: ровно как в движке.
    let mut stream = stt.open_stream(640).expect("живая сессия");
    stream.start().expect("старт потока");
    let mut interims = 0usize;
    let mut last = String::new();
    for block in audio.chunks(CHUNK) {
        if let Some(text) = stream.push(block).expect("чанк в поток") {
            interims += 1;
            last = text;
        }
    }
    let final_text = stream.finish().expect("итог потока");

    assert!(
        interims > 0,
        "живой поток не отдал ни одного промежуточного текста (промежуточный: «{last}»)"
    );
    assert_eq!(
        final_text.trim(),
        offline.trim(),
        "итог живого потока разошёлся с офлайном"
    );
}
