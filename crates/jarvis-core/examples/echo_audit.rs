//! Synthetic room, real speech models and production interruption detector. No device I/O.
use anyhow::{Result, ensure};
use jarvis_core::{
    audio::{echo_cancel::Playback, resample_audio},
    engine::BargeTracker,
    stt::Stt,
};
use std::time::{Duration, Instant};
fn power(x: &[f32]) -> f32 {
    x.iter().map(|s| s * s).sum()
}
fn main() -> Result<()> {
    jarvis_core::init_tuning();
    let tts = jarvis_core::tts::open_gigaedge_voice("jarvis")?;
    let synth = |s: &str, speed| -> Result<Vec<f32>> {
        Ok(resample_audio(&tts.speak(s, speed)?, 24000, 16000))
    };
    let mut source = synth(
        "Сейчас я расскажу о погоде. Сегодня вечером ожидается небольшой дождь, поэтому советую взять с собой зонтик.",
        1.,
    )?;
    for s in source.iter_mut().take(20000) {
        *s *= 0.12;
    }
    let user = synth("Останови музыку", 0.9)?;
    ensure!(
        jarvis_core::model_fetch::voice_verified()?,
        "model checksum"
    );
    let mut stt = Stt::load_local(&jarvis_core::paths::models_dir())?;
    let mut dry = user.clone();
    Playback::default().filter().process(&mut dry);
    ensure!(dry == user);
    let headphones = Playback::default();
    let mut isolated = headphones.filter();
    for (output, input) in source
        .get(32000..)
        .ok_or_else(|| anyhow::anyhow!("short playback"))?
        .chunks(320)
        .zip(dry.chunks_mut(320))
    {
        headphones.push(output, 16000, 1);
        isolated.process(input);
    }
    let error = user
        .iter()
        .zip(&dry)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f32>()
        / power(&user);
    println!("headphones: relative error power={error:.5}");
    ensure!(error < 0.01);
    // Abrupt stop followed by silence and a rate switch must not reuse the old reference.
    headphones.push(&[0.; 960], 48000, 2);
    isolated.process(&mut []);
    let mut after_stop = user.clone();
    for frame in after_stop.chunks_mut(160) {
        isolated.process(frame);
    }
    ensure!(after_stop == user);

    for (rate, block, lag, gain, overlap) in [
        (16000, 320, 240, 0.7, false),
        (44100, 171, 1367, -0.95, false),
        (48000, 1024, 4800, 0.8, false),
        (48000, 320, 1187, 0.45, true),
    ] {
        let reference = Playback::default();
        let mut filter = reference.filter();
        let mut barge = BargeTracker::new(true);
        let mut play = source.clone();
        play.resize(play.len() + 12000, 0.);
        let stereo: Vec<_> = resample_audio(&play, 16000, rate)
            .into_iter()
            .flat_map(|s| [s, s])
            .collect();
        let mut mic = Vec::new();
        let mut voice = Vec::new();
        let mut seed = 37u32;
        for i in 0..play.len() {
            let tap = |d: usize| {
                i.checked_sub(lag + d)
                    .and_then(|j| play.get(j))
                    .copied()
                    .unwrap_or_default()
            };
            let near = if overlap {
                i.checked_sub(32000)
                    .and_then(|j| user.get(j))
                    .copied()
                    .unwrap_or_default()
            } else {
                0.
            };
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = (f32::from(seed.to_be_bytes()[0]) - 128.) * 0.000003;
            voice.push(near);
            mic.push(near + gain * (tap(0) + 0.25 * tap(97) - 0.13 * tap(301)) + noise);
        }
        let before = power(&mic);
        let start = Instant::now();
        let mut elapsed = Duration::ZERO;
        let mut trigger = None;
        let mut unfiltered = BargeTracker::new(true);
        let mut raw_trigger = false;
        for (n, chunk) in mic.chunks_mut(block).enumerate() {
            let i = n * block;
            let a = i * rate / 16000 * 2;
            let b = ((i + chunk.len()) * rate / 16000 * 2).min(stereo.len());
            for data in stereo[a..b].chunks(1024) {
                reference.push(data, rate, 2);
            }
            raw_trigger |= unfiltered.on_playback_chunk(
                chunk,
                start + Duration::from_secs_f64(i as f64 / 16000.),
                0.018,
            );
            let t = Instant::now();
            filter.process(chunk);
            elapsed += t.elapsed();
            if barge.on_playback_chunk(
                chunk,
                start + Duration::from_secs_f64(i as f64 / 16000.),
                0.018,
            ) {
                trigger = Some(i);
            }
        }
        let erle = 10. * (before / power(&mic)).log10();
        println!(
            "{rate} Hz delay={lag} samples, mix={overlap}, raw_trigger={raw_trigger}, reduction={erle:.1} dB, trigger={trigger:?}, dsp={elapsed:?} for {:.1}s",
            mic.len() as f64 / 16000.
        );
        if overlap {
            let corr = mic.iter().zip(&voice).map(|(x, y)| x * y).sum::<f32>()
                / (power(&mic) * power(&voice)).sqrt();
            let text = stt.transcribe(&mic)?.to_lowercase();
            println!("correlation={corr:.3} text={text}");
            ensure!(corr > 0.85 && text.contains("музык") && text.contains("останов"));
            ensure!(trigger.is_some_and(|i| i >= 32000 && i < 32000 + user.len()));
        } else {
            ensure!(raw_trigger && trigger.is_none() && erle > 15.);
        }
        let mut after = user.clone();
        for chunk in after.chunks_mut(171) {
            filter.process(chunk);
        }
        ensure!(after == user, "stale playback");
    }
    Ok(())
}
