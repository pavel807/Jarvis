//! Synthetic microphone clock, real wake detector. No device I/O.
use anyhow::{Context, Result, ensure};
use jarvis_core::{stt::Stt, wake, wake_worker::WakeWorker};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
fn main() -> Result<()> {
    jarvis_core::init_tuning();
    let tts = jarvis_core::tts::open_gigaedge_voice("jarvis")?;
    let stt = Arc::new(Mutex::new(Stt::load_local(
        &jarvis_core::paths::models_dir(),
    )?));
    for speed in [1., 0.8, 0.9, 1., 1.1, 1.] {
        let samples = tts.speak("Джарвис", speed)?;
        let audio = jarvis_core::audio::resample_audio(&samples, 24000, 16000);
        let mut stream = vec![0.; 16000];
        stream.extend(audio);
        let end = stream
            .iter()
            .rposition(|s| s.abs() > 0.005)
            .context("silence")? as f64
            / 16000.;
        stream.resize(stream.len() + 24000, 0.);
        let worker = WakeWorker::spawn(wake::create_engine(&stt, "джарвис", -0.13, 3000)?);
        let clock = Instant::now();
        let mut found = false;
        for (i, chunk) in stream.chunks(171).enumerate() {
            let pos = ((i + 1) * 171).min(stream.len());
            std::thread::sleep(
                Duration::from_secs_f64(pos as f64 / 16000.).saturating_sub(clock.elapsed()),
            );
            worker.push_audio(chunk.to_vec());
            if worker.take_reply().is_some_and(|r| r.hit.is_some()) {
                ensure!(pos >= 16000, "false wake in initial silence");
                println!(
                    "speed={speed} detect={:.0}ms",
                    (clock.elapsed().as_secs_f64() - end) * 1000.
                );
                found = true;
                break;
            }
        }
        drop(worker);
        let deadline = Instant::now() + Duration::from_secs(2);
        while Arc::strong_count(&stt) > 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        ensure!(
            Arc::strong_count(&stt) == 1,
            "detector still holds Metal model"
        );
        ensure!(found, "missed wake {speed}");
    }
    Ok(())
}
