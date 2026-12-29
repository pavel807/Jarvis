//! Конечный автомат ассистента: wake word → команда → LLM.

use crate::asr::stream_worker::{StreamCmd, StreamOut, spawn_stream_worker};
use crate::asr::stt::Stt;
use crate::audio::speaker::{FocusPurpose, SpeakerQuery, SpeakerReply, Verdict};
use crate::audio::speech::AudioMessage;
use crate::audio::{calculate_rms, spawn_stream};
use crate::core::router;
use crate::core::text;
use crate::core::text::{
    clean_prompt_text, clean_wakewords_and_prompt, extract_repeat_text, is_valid, prompt_for_llm,
};
use crate::io::paths;
use crate::io::settings::Settings;
use crate::llm::{self, ChatTurn, SharedLlm};
use crate::store::commands::{CommandsConfig, execute_command, get_global_config};
use crate::store::events::{EventTx, JarvisEvent};
use crate::store::topic;
use crate::voice::wake;
use anyhow::{Context, Result};
use rand::Rng;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

pub(crate) mod echo;
mod run;

use run::{
    BargeTracker, QUIET_START_SECS, command_start_expired, command_start_window,
    followup_deadline_after, followup_expired_or_none, handle_transcript, normalize_gain,
    quiet_start_floor, reset_phrase_state, speech_floor, update_noise_floor, verify_slice,
};

pub const HISTORY_BUFFER_SECS: usize = 1;
pub const MIC_LEVEL_INTERVAL_MS: u64 = 40;
/// Сколько миллисекунд речи нужно принять до того, как она станет фразой,
/// от которой берётся преролл (начало слова). 500 мс: потеря первого слога
/// («проиграй» → «играй») недопустима для команд; буфер истории — 1 с.
pub const PREROLL_SECS: f32 = 0.5;
/// Сколько миллисекунд после озвучки ещё игнорируем вход: в буфере микрофона
/// остаётся хвост только что сказанного.
pub const POST_SPEAK_GUARD_MS: u64 = 250;

/// Предел ожидания результата распознавания. Зависший STT-воркер не должен
/// оставлять ассистента в состоянии «распознаю» навсегда.
pub const STT_TIMEOUT: Duration = Duration::from_secs(45);

/// Сколько секунд звука после конца ответа Джарвиса сохраняется как
/// пре-ролл следующей фразы. Пользователь нередко начинает говорить сразу
/// после ответа — раньше этот хвост выбрасывался, и начало фразы терялось.
pub const POST_SPEAK_KEEP_SECS: f32 = 0.6;

/// Пре-ролл фразы: начало слова из кольца истории микрофона.
///
/// Возвращает копию: начало слова — часть реплики, и поток распознавания
/// должен получить его вместе с остальной фразой.
pub fn take_preroll(history: &VecDeque<f32>, preroll_samples: usize) -> Vec<f32> {
    let hist_len = history.len();
    let take_samples = hist_len.min(preroll_samples);
    if take_samples == 0 {
        return Vec::new();
    }
    let start_idx = hist_len - take_samples;
    history.iter().skip(start_idx).copied().collect()
}

/// Начать живую фразу: поток сбрасывается, и в него пойдут новые чанки.
pub fn stream_begin(tx: &Sender<StreamCmd>) {
    let _ = tx.send(StreamCmd::Start);
}

/// Подождать итог живого потока: он может прийти чуть позже офлайна.
///
/// Ждём недолго и только когда офлайн-текст пуст — обычно итог уже на месте.
pub fn wait_stream_final(
    rx: &Receiver<StreamOut>,
    slot: &mut Option<String>,
    timeout: Duration,
) -> Option<String> {
    let deadline = Instant::now() + timeout;
    while let Ok(out) = rx.try_recv() {
        if let StreamOut::Final(text) = out {
            *slot = Some(text)
        }
    }
    while slot.is_none() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match rx.recv_timeout(left) {
            Ok(StreamOut::Final(text)) => *slot = Some(text),
            Ok(StreamOut::Interim(_)) => continue,
            Ok(StreamOut::Failed(_)) | Err(_) => break,
        }
    }
    slot.clone()
}

#[derive(PartialEq, Debug, Clone, Copy)]
pub enum AppState {
    WaitingForWakeWord,
    WaitingForCommand,
    Processing,
}

pub struct EngineHandles {
    pub shared_tts: crate::audio::tts::SharedTts,
    pub commands: Arc<RwLock<CommandsConfig>>,
    pub settings: Arc<RwLock<Settings>>,
    pub audio_tx: Sender<AudioMessage>,
    pub is_speaking: Arc<AtomicBool>,
    pub stop_audio_flag: Arc<AtomicBool>,
    pub paused: Arc<AtomicBool>,
    pub wakeword_reload: Arc<AtomicBool>,
    pub llm_cancel: Arc<AtomicBool>,
    pub llm_history: Arc<Mutex<Vec<ChatTurn>>>,
    pub llm: SharedLlm,
    pub events: EventTx,
    /// Голосовой воркер: запросы верификации и ответы.
    pub speaker_tx: std::sync::mpsc::SyncSender<SpeakerQuery>,
    pub speaker_rx: Receiver<SpeakerReply>,
}

/// Per-frame audio controls only: never clone credentials or model catalogs in the mic loop.
struct AudioControls {
    silence_rms_threshold: f32,
    silence_timeout_secs: f32,
    min_command_duration_secs: f32,
    max_command_duration_secs: f32,
    followup_window_secs: u64,
    command_start_window_secs: f32,
    speaker_filter: bool,
    speaker_focus: bool,
    speaker_threshold: f32,
}

impl AudioControls {
    fn speaker_mode(&self, paused: bool) -> Option<(bool, bool, u32)> {
        (!paused && (self.speaker_focus || self.speaker_filter)).then_some((
            self.speaker_focus,
            self.speaker_filter,
            self.speaker_threshold.to_bits(),
        ))
    }
}

#[test]
fn owner_and_threshold_changes_invalidate_focus() {
    let mut ctrl = AudioControls::from(&Settings::default());
    ctrl.speaker_filter = true;
    assert!(ctrl.speaker_mode(false).is_some());
    ctrl.speaker_filter = false;
    ctrl.speaker_focus = true;
    let initial = ctrl.speaker_mode(false);
    ctrl.speaker_filter = true;
    assert_ne!(initial, ctrl.speaker_mode(false));
    ctrl.speaker_filter = false;
    ctrl.speaker_threshold = 0.8;
    assert_ne!(initial, ctrl.speaker_mode(false));
    assert_eq!(ctrl.speaker_mode(true), None);
}

impl From<&Settings> for AudioControls {
    fn from(s: &Settings) -> Self {
        Self {
            silence_rms_threshold: s.silence_rms_threshold,
            silence_timeout_secs: s.silence_timeout_secs,
            min_command_duration_secs: s.min_command_duration_secs,
            max_command_duration_secs: s.max_command_duration_secs,
            followup_window_secs: s.followup_window_secs,
            command_start_window_secs: s.command_start_window_secs,
            speaker_filter: s.speaker_filter,
            speaker_focus: s.speaker_focus,
            speaker_threshold: s.speaker_threshold,
        }
    }
}

struct FocusCheck {
    tx: SyncSender<SpeakerQuery>,
    threshold: f32,
    owner: bool,
    pad: usize,
    preroll: usize,
}
struct SttJob {
    id: u64,
    samples: Vec<f32>,
    focus: Option<FocusCheck>,
}

type Recognition = (u64, anyhow::Result<Option<String>>);

fn spawn_stt_worker(
    history: Arc<Mutex<echo::Echo>>,
    stt: Arc<Mutex<crate::asr::stt::Stt>>,
) -> (SyncSender<SttJob>, Receiver<Recognition>) {
    let (tx, rx) = sync_channel::<SttJob>(2);
    let (out_tx, out_rx) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        let semantic = echo::Semantic::default();
        while let Ok(job) = rx.recv() {
            if let Some(check) = job.focus {
                let samples = verify_slice(
                    &job.samples,
                    check.pad,
                    check.preroll,
                    wake::SAMPLE_RATE * 4 / 5,
                );
                if let Err(message) = crate::audio::speaker::check_command(
                    &check.tx,
                    samples,
                    check.threshold,
                    check.owner,
                ) {
                    if out_tx
                        .send((job.id, Err(anyhow::Error::msg(message))))
                        .is_err()
                    {
                        break;
                    }
                    continue;
                }
            }
            let mut stt = stt.lock().unwrap_or_else(|e| e.into_inner());
            let started = Instant::now();
            // Одна голова на все сценарии — e2e: пунктуация и регистр.
            // Командный разбор и wake-матчинг нормализуют текст сами, а
            // raw-голова остаётся только в диагностическом примере.
            let res = stt.transcribe(&job.samples);
            drop(stt);
            let res = res.map(|text| {
                let now = Instant::now();
                let mut snapshot = history.lock().unwrap_or_else(|e| e.into_inner()).clone();
                semantic.filter(&mut snapshot, &text, now)
            });
            let secs = job.samples.len() as f32 / wake::SAMPLE_RATE as f32;
            println!(
                "📝 STT[e2e]: {:.1?} на {:.1} с аудио",
                started.elapsed(),
                secs
            );
            if out_tx.send((job.id, res)).is_err() {
                break;
            }
        }
    });

    (tx, out_rx)
}

pub fn match_quick_social_response(text: &str, name: &str) -> Option<String> {
    use crate::core::text::clean_text;

    let cleaned = clean_text(text);
    let words: Vec<&str> = cleaned.split_whitespace().collect();

    if words
        .iter()
        .any(|&w| matches!(w, "спасибо" | "спасибочки" | "благодарю" | "спс" | "мерси"))
    {
        Some("Пожалуйста! Рад помочь.".into())
    } else if words.iter().any(|&w| {
        matches!(
            w,
            "привет" | "здравствуй" | "здорово" | "приветствую" | "хай"
        )
    }) {
        Some("Привет! Чем могу помочь?".into())
    } else if words
        .iter()
        .any(|&w| matches!(w, "пока" | "прощай" | "отключись"))
        || cleaned.contains("до свидания")
    {
        Some("До связи!".into())
    } else if cleaned.contains("как дела") || cleaned.contains("как ты") {
        Some("Всё отлично, готов к работе!".into())
    } else if cleaned.contains("кто ты") || cleaned.contains("как тебя зовут") {
        Some(format!("Я {name}, твой персональный голосовой ассистент."))
    } else {
        None
    }
}

#[derive(PartialEq)]
pub enum Outcome {
    Wake,
    Followup,
}

/// Ждёт вердикт фильтра говорящего с ожидаемым `id`, пропуская устаревшие
/// проверки (фоновые проверки перебивания). Таймаут — тоже
/// [`Verdict::Unverified`]: при включённом фильтре фраза не проходит без
/// проверки (fail-closed).
pub fn wait_for_verdict(
    rx: &Receiver<SpeakerReply>,
    expected_id: u64,
    timeout: Duration,
) -> Verdict {
    let deadline = Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Verdict::Unverified("фильтр не ответил вовремя");
        }
        match rx.recv_timeout(left) {
            Ok(SpeakerReply::Verified { id, verdict }) => {
                if id == expected_id {
                    return verdict;
                }
                // Ответ чужого запроса (например, фоновой проверки перебивания
                // прошлой реплики): не наш вердикт, ждём свой.
                continue;
            }
            Err(_) => return Verdict::Unverified("фильтр не ответил вовремя"),
        }
    }
}

/// Однократная обработка фразы без микрофона (CLI `--say`): тот же путь
/// `handle_transcript`, что после распознавания речи, — роутер, LLM,
/// инструменты, озвучка. Ждёт готовность LLM, чтобы действие не ушло
/// в ложный отказ.
pub fn say_once(text: &str, h: &EngineHandles) {
    if !crate::core::batch::local_only(text) && !crate::dive::recognizes(text) {
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut guard = h.llm.engine.lock().unwrap_or_else(|e| e.into_inner());
        while guard.is_none() && !h.llm.failed.load(Ordering::SeqCst) && Instant::now() < deadline {
            let (g, _) = h
                .llm
                .condvar
                .wait_timeout(guard, Duration::from_millis(500))
                .unwrap_or_else(|e| e.into_inner());
            guard = g;
        }
        let llm_ready = guard.is_some();
        drop(guard);
        if !llm_ready {
            // Движка нет: фраза всё равно пройдёт свой путь и честно откажется.
            println!("⚠️ LLM не готова — фраза пойдёт без неё");
        }
    }
    let mut rng = rand::thread_rng();
    // Текстовый ввод без микрофона: акустики нет, тон не передаём.
    let before = llm::asks_completed();
    handle_transcript(text, h, &mut rng);
    // ask() ведёт действие в фоне: ждём его конца — иначе CLI выйдет
    // посреди действия и эффект не случится.
    let done_deadline = Instant::now() + Duration::from_secs(180);
    while Instant::now() < done_deadline && llm::asks_completed() <= before {
        std::thread::sleep(Duration::from_millis(150));
    }
    // Даём озвучке доиграть: синтез и проигрывание идут в потоке плеера.
    let spoken_deadline = Instant::now() + Duration::from_secs(60);
    while h.is_speaking.load(Ordering::SeqCst) && Instant::now() < spoken_deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn run_engine(stt: Stt, mut h: EngineHandles) -> Result<()> {
    // Прогреваем соединение с поисковиком заранее: тогда первый запрос
    // пользователя не платит за DNS и TLS-рукопожатие.
    crate::net::web::warm_up();

    // Токен отмены движка регистрируем в общем списке: «стоп» и «замолчи»
    // гасят не только голосовую генерацию, но и запросы из интерфейса.
    // Движок живёт до конца процесса, поэтому токен остаётся
    // зарегистрированным: «стоп» из интерфейса должен доставать до него.
    let _cancel_id = llm::register_cancel(Arc::clone(&h.llm_cancel));

    // Каналы и планировщик (по логике OpenJarvis): Telegram-бот и задачи
    // по расписанию живут в фоновых потоках движка и молчат, если не
    // настроены (токен/[[mcp_servers]] в settings.toml).
    let history = Arc::clone(&h.shared_tts.history);
    let background_audio = h.audio_tx.clone();
    crate::net::telegram::spawn(
        Arc::clone(&h.llm),
        background_audio.clone(),
        h.events.clone(),
        Arc::clone(&h.llm_cancel),
        Arc::clone(&h.llm_history),
    );
    crate::io::schedule::spawn(Arc::clone(&h.llm), background_audio, h.events.clone());

    let (mic_tx, mic_rx) = sync_channel::<Vec<f32>>(128);

    println!("🎤 Запрашиваю доступ к микрофону...");
    // Цикл ожидания доступа: macOS при запрете не возвращает ошибку, а молча
    // подаёт тишину, поэтому без проверки здесь ассистент «работал» без ушей.
    // Пока доступа нет — показываем системный запрос и событие в UI и ждём;
    // как только пользователь разрешил, микрофон открывается без перезапуска.
    // Поток держим до конца функции: если cpal::Stream выбросить, микрофон
    // закроется. Имя с подчёркиванием — нам не нужно его трогать.
    let (_stream, native_sr) = {
        #[cfg(target_os = "macos")]
        let mut told_user = false;
        let mut first_mic_fail = true;
        let opened;
        loop {
            #[cfg(target_os = "macos")]
            {
                if !crate::voice::mic_access::access_step() {
                    if !told_user {
                        told_user = true;
                        let _ = h.events.send(JarvisEvent::MicPermission { granted: false });
                        println!("🎤 Жду доступа к микрофону (открыт системный запрос)…");
                    }
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
                if told_user {
                    let _ = h.events.send(JarvisEvent::MicPermission { granted: true });
                }
            }
            match spawn_stream(mic_tx.clone()) {
                Ok(pair) => {
                    opened = pair;
                    break;
                }
                Err(e) => {
                    // Устройство могло быть занято/переподключено: движок не
                    // умирает, а ждёт и пробует снова — как с моделью вакворда.
                    let hint = "Подключи/выбери микрофон — Джарвис подхватит его сам.";
                    if first_mic_fail {
                        first_mic_fail = false;
                        eprintln!("⏳ {e:#}. {hint}");
                        let _ = h.events.send(JarvisEvent::Error {
                            message: format!("{e:#}. {hint}"),
                        });
                    }
                    std::thread::sleep(Duration::from_secs(3));
                }
            }
        }
        opened
    };
    // Поток уже запущен внутри spawn_stream: там же замеряется фактическая
    // частота кадров (до запуска cpal колбэк не вызывает, и замер был бы
    // мёртвым кодом).

    // Потоковый ресемплер микрофона: держит состояние фильтра между
    // чанками, поэтому фаза не рвётся на стыках и в речевую полосу не
    // складывается 8–24 кГц микрофона (алиасинг). Прежняя обработка
    // каждого чанка отдельно линейной интерполяцией без фильтра портила
    // речь именно так, что CTC-модель переставала её узнавать.
    let mut mic_resampler = crate::audio::resample::Resampler::new(native_sr, wake::SAMPLE_RATE)
        .context("Не удалось создать ресемплер микрофона")?;
    let mut mic_resampler_rate = native_sr;

    println!("✅ Микрофон запущен и готов к работе");
    println!("💡 Скажи 'Джарвис' для активации...");

    let stt = Arc::new(Mutex::new(stt));
    let (stt_tx, stt_rx) = spawn_stt_worker(Arc::clone(&history), Arc::clone(&stt));
    // Живое распознавание: аудио уходит в поток по ходу речи, поэтому
    // интерфейс показывает текст раньше, чем фраза закончилась.
    let streaming = crate::asr::audiocpp::streaming_enabled();
    let (stream_tx, stream_rx) = spawn_stream_worker(
        Arc::clone(&stt),
        crate::asr::audiocpp::default_context_ms(),
        streaming,
    );

    let mut first_wait = true;
    let det = loop {
        let (ctc_threshold, word, window_ms) = {
            let s = h.settings.read().unwrap_or_else(|e| e.into_inner());
            (s.wake_ctc_threshold, s.wake_word.clone(), s.wake_window_ms)
        };
        match wake::create_engine(&stt, &word, ctc_threshold, window_ms) {
            Ok(det) => break det,
            Err(e) => {
                let hint = "Задай wake_word в настройках (settings.toml) и перезапусти.";
                if first_wait {
                    first_wait = false;
                    eprintln!("⏳ Wake-детектор не собран: {e:#}. {hint}");
                    let _ = h.events.send(JarvisEvent::Error {
                        message: format!("Wake-детектор не собран: {e:#}. {hint}"),
                    });
                }
                // Ждём: настройки могут поправить без перезапуска процесса.
                std::thread::sleep(Duration::from_secs(3));
            }
        }
    };
    // Детектор считает окно на Metal — отдельным потоком, чтобы цикл
    // микрофона никогда не ждал GPU (см. wake_worker).
    let wake_worker = crate::voice::wake_worker::WakeWorker::spawn(det);

    let history_capacity = wake::SAMPLE_RATE * HISTORY_BUFFER_SECS;
    let mut audio_history = VecDeque::<f32>::with_capacity(history_capacity);

    let mut state = AppState::WaitingForWakeWord;
    // С какого момента движок ждёт результат распознавания: без предела
    // времени зависший STT-воркер оставлял ассистента в состоянии
    // «распознаю» навсегда — ни новое слово, ни перебивание не работали.
    let mut processing_since: Option<Instant> = None;
    let mut last_score_log = Instant::now();
    // Последнее распознанное слово: чтобы не писать в журнал одно и то же.
    let mut last_wake_decoded = String::new();
    // Когда последний раз писали «фраза услышана, но порог не взят».
    let mut last_near_miss_log = Instant::now() - Duration::from_secs(1);
    let mut command_buffer = Vec::new();
    let mut followup_deadline: Option<Instant> = None;
    // Дедлайн начала команды после фразы-активации: пока пользователь не
    // заговорил, движок ждёт короткое окно, а не всё окно прямого слушания.
    let mut command_start_deadline: Option<Instant> = None;
    // Сколько секунд открыто текущее окно прямого слушания (для журнала).
    let mut listen_window_secs: u64 = 8;

    let mut has_speech_started = false;
    // «Джарвис», услышанный, пока Джарвис думал или говорил: ждём, когда
    // движок освободится, и тогда отменим текущую работу.
    let mut wake_pending: Option<(Instant, f32, String)> = None;
    let mut silence_samples = 0;
    // Выдержка тихой речи ниже жёсткого порога: сколько сэмплов подряд
    // выше мягкого порога — после неё фраза начинается.
    let mut quiet_streak = 0usize;
    // Сколько сэмплов было именно речью (а не тишиной) в текущей фразе.
    let mut voiced_samples = 0usize;
    let mut stt_id = 0_u64;
    let mut speaker_mode = None;
    let mut reset_focus = false;
    let mut activation: Option<(wake::WakeHit, Receiver<Verdict>, Instant)> = None;
    let mut response: Option<(std::thread::JoinHandle<()>, Instant)> = None;
    let mut last_hold = Instant::now();
    // Оценка фонового шума комнаты: по ней поднимаем порог речи, чтобы
    // вентилятор/улица не запускали распознавание.
    let mut noise_floor = 0.0f32;
    let mut was_speaking = false;
    // Перебивание: микрофон слушает и во время ответа Джарвиса.
    let barge_enabled = {
        let s = h.settings.read().unwrap_or_else(|e| e.into_inner());
        s.barge_in
    };
    let mut barge = BargeTracker::new(barge_enabled);
    // A candidate is not an interruption until both voice and text pass.
    // Restore this state on rejection; even an untrusted energy spike during a
    // notification must not open the command window or renew its deadline.
    let mut candidate: Option<(AppState, usize)> = None;
    // Звук, дождавшийся своей очереди на обработку. Канал микрофона вмещает
    // 128 чанков по ~85 мс — это ~11 секунд звука. Раньше здесь дропались
    // старые чанки («свежесть важнее полноты»), но это ломало непрерывность:
    // окно wake-детектора и запись команды получали дыры, детектор слеп
    // ровно во время речи. Теперь — сплошной drain без потерь: задержку
    // ограничивает самопочинка wake-воркера, а цикл движка быстрый (wake
    // вынесен в отдельный поток).
    let mut pending_audio: VecDeque<Vec<f32>> = VecDeque::new();
    // Сколько чанков ждёт обработки — для диагностики в журнал.
    let mut last_backlog_log = Instant::now();
    // Последний исход диалога был Followup: после конца ответа окно
    // уточнения начинается заново (раньше оно истекало во время речи).
    let mut last_outcome_followup = false;
    let mut rng = rand::thread_rng();
    let mut last_mic_level_emit = Instant::now() - Duration::from_millis(MIC_LEVEL_INTERVAL_MS);
    let mut mic_held_level = 0.0f32;
    // Итог живого потока: приходит раньше офлайна и подменяет его, если тот
    // не узнал ничего.
    let mut stream_final: Option<String> = None;
    let fast_response = crate::latency::fast();

    let _ = h.events.send(JarvisEvent::StateChanged {
        state: "wake_word".into(),
    });

    loop {
        // Живой поток: промежуточный текст текущей фразы уходит в интерфейс
        // сразу, итог — в запас. Дренаж каждый виток (чанк микрофона ≈ 85 мс),
        // поэтому текст в интерфейсе живой.
        let settings_snap =
            AudioControls::from(&*h.settings.read().unwrap_or_else(|e| e.into_inner()));
        let focus = settings_snap.speaker_focus || settings_snap.speaker_filter;
        let paused = h.paused.load(Ordering::Acquire);
        let next_mode = settings_snap.speaker_mode(paused);
        if speaker_mode != next_mode {
            reset_focus |= speaker_mode.is_some();
            speaker_mode = next_mode;
            stt_id = stt_id
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("Слишком много фраз"))?;
            wake_pending = None;
            processing_since = None;
            state = AppState::WaitingForWakeWord;
            stream_final = None;
            activation = None;
            candidate = None;
            response = None;
            followup_deadline = None;
            command_start_deadline = None;
            last_outcome_followup = false;
            barge.reset_playback();
            reset_phrase_state(
                &mut command_buffer,
                &mut has_speech_started,
                &mut silence_samples,
                &mut voiced_samples,
            );
            audio_history.clear();
            pending_audio.clear();
            wake_worker.reset();
            if stream_tx.send(StreamCmd::Abort).is_err() {
                anyhow::bail!("Поток распознавания остановлен");
            }
        }
        if reset_focus {
            match h.speaker_tx.try_send(SpeakerQuery::ResetFocus) {
                Ok(()) => reset_focus = false,
                Err(std::sync::mpsc::TrySendError::Full(_)) => {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(_) => anyhow::bail!("Проверка голоса остановлена"),
            }
        }
        let playing = h.is_speaking.load(Ordering::Acquire);
        history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .advance(Instant::now(), playing);
        // Retained senders (e.g. scheduled reminders) must not hold a session forever.
        let generating = response.as_ref().is_some_and(|(worker, started)| {
            !worker.is_finished() && started.elapsed() < Duration::from_secs(300)
        });
        if response.is_some() && !generating {
            response = None;
            if focus && last_outcome_followup {
                followup_deadline = Some(Instant::now() + Duration::from_secs(listen_window_secs));
            }
        }
        if focus
            && !paused
            && (playing || generating)
            && last_hold.elapsed() >= Duration::from_secs(5)
            && h.speaker_tx.try_send(SpeakerQuery::HoldFocus).is_ok()
        {
            last_hold = Instant::now();
        }
        if activation
            .as_ref()
            .is_some_and(|(_, _, started)| started.elapsed() >= Duration::from_secs(12))
        {
            activation = None;
            wake_worker.reset();
        }
        let live = streaming && !focus && candidate.is_none();
        while let Ok(out) = stream_rx.try_recv() {
            if !live {
                continue;
            }
            match out {
                StreamOut::Interim(text) => {
                    let Some(text) = history
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .filter(&text, Instant::now())
                    else {
                        continue;
                    };
                    crate::dive::interim(&text);
                    let _ = h.events.send(JarvisEvent::PartialTranscript { text });
                }
                StreamOut::Final(text) => stream_final = Some(text),
                StreamOut::Failed(reason) => {
                    eprintln!("⚠️ Живое распознавание не работает: {reason}");
                }
            }
        }

        if h.wakeword_reload.load(Ordering::SeqCst) && state == AppState::WaitingForWakeWord {
            h.wakeword_reload.store(false, Ordering::SeqCst);
            let snap = h.settings.read().unwrap_or_else(|e| e.into_inner()).clone();
            match wake::create_engine(
                &stt,
                &snap.wake_word,
                snap.wake_ctc_threshold,
                snap.wake_window_ms,
            ) {
                Ok(d) => {
                    // Предзаполняем окно хвостом pre-roll: свежий детектор
                    // иначе первые window_ms слеп (буфер копится заново).
                    let prefill: Vec<f32> = audio_history.iter().copied().collect();
                    wake_worker.replace_with_prefill(d, prefill);
                    println!("🔄 Модель wake word обновлена");
                }
                Err(e) => eprintln!("❌ Не удалось подменить wake word: {e}"),
            }
        }

        let min_command_samples =
            (wake::SAMPLE_RATE as f32 * settings_snap.min_command_duration_secs) as usize;
        let max_command_samples =
            (wake::SAMPLE_RATE as f32 * settings_snap.max_command_duration_secs) as usize;
        // Речь короче 0.35 с — почти наверняка щелчок или шумовой всплеск.
        let min_voiced_samples = (wake::SAMPLE_RATE as f32 * 0.25) as usize;
        // Насколько высоко вообще можно поднять порог (чтобы не оглохнуть).
        let noise_ceiling = settings_snap.silence_rms_threshold * 4.0;

        if h.paused.load(Ordering::SeqCst) {
            let _ = mic_rx.recv_timeout(Duration::from_millis(100));
            // Фраза брошена — живой поток сбрасывается.
            let _ = stream_tx.send(StreamCmd::Abort);
            command_buffer.clear();
            wake_worker.reset();
            audio_history.clear();
            has_speech_started = false;
            silence_samples = 0;
            voiced_samples = 0;
            mic_held_level = 0.0;
            let _ = h.events.send(JarvisEvent::AudioLevel {
                level: 0.0,
                source: "mic".into(),
            });
            continue;
        }

        if state == AppState::Processing {
            // Предел ожидания распознавания. Слишком долгое ожидание почти
            // всегда означает зависший воркер, а не «долгую» фразу.
            if let Some(since) = processing_since
                && since.elapsed() > STT_TIMEOUT
            {
                eprintln!(
                    "⚠️ Распознавание не ответило за {:?} — сбрасываю состояние",
                    STT_TIMEOUT
                );
                let _ = h.events.send(JarvisEvent::Error {
                    message: "Распознавание не ответило — начинаем заново".into(),
                });
                processing_since = None;
                barge.reset_playback();
                wake_pending = None;
                state = candidate
                    .take()
                    .map_or(AppState::WaitingForCommand, |(prior, _)| prior);
                command_buffer.clear();
                has_speech_started = false;
                silence_samples = 0;
                voiced_samples = 0;
                continue;
            }
            match stt_rx.try_recv() {
                Ok((id, _)) if id != stt_id => continue,
                Ok((_, res)) => {
                    state = candidate.map_or(AppState::WaitingForCommand, |(prior, _)| prior);
                    processing_since = None;

                    // Пока шло распознавание, пользователь мог снова позвать
                    // «Джарвис». Это не команда, а новый вызов: старую фразу
                    // выбрасываем и открываем окно слушания заново.
                    // Пока шло распознавание, пользователь мог снова позвать
                    // «Джарвис». Текущую работу отменяем, но уже сказанную
                    // команду не выбрасываем: она распознана, и пользователь её
                    // произнёс.
                    let interrupt = candidate.take().is_some();
                    if interrupt {
                        barge.reset_playback();
                    }
                    let wake_again = wake_pending.take().filter(|_| !focus && !interrupt);
                    let text = match res {
                        Ok(Some(t)) => t,
                        Ok(None) => {
                            reset_phrase_state(
                                &mut command_buffer,
                                &mut has_speech_started,
                                &mut silence_samples,
                                &mut voiced_samples,
                            );
                            continue;
                        }
                        Err(e) => {
                            eprintln!("⚠️ Ошибка распознавания: {e}");
                            if focus {
                                h.events
                                    .send(JarvisEvent::Error {
                                        message: e.to_string(),
                                    })
                                    .context("Не удалось сообщить о проверке голоса")?;
                            }
                            command_buffer.clear();
                            has_speech_started = false;
                            silence_samples = 0;
                            voiced_samples = 0;

                            if !interrupt && !focus && followup_expired_or_none(followup_deadline) {
                                let global_cfg = get_global_config(&h.commands);
                                let _ = h
                                    .audio_tx
                                    .send(AudioMessage::PlayWav(global_cfg.reply_error));
                                state = AppState::WaitingForWakeWord;
                                followup_deadline = None;
                                audio_history.clear();
                            }
                            continue;
                        }
                    };
                    // Офлайн не узнал ничего — берём живой итог: он приходит
                    // раньше и иногда слышит то, чего не увидел офлайн-путь.
                    let text = if live && text.trim().is_empty() {
                        match wait_stream_final(
                            &stream_rx,
                            &mut stream_final,
                            Duration::from_millis(400),
                        ) {
                            Some(t) if !t.trim().is_empty() => history
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .filter(&t, Instant::now()),
                            _ => Some(text),
                        }
                    } else {
                        Some(text)
                    };

                    let Some(text) = text.filter(|t| !interrupt || is_valid(t)) else {
                        reset_phrase_state(
                            &mut command_buffer,
                            &mut has_speech_started,
                            &mut silence_samples,
                            &mut voiced_samples,
                        );
                        continue;
                    };
                    if interrupt && wake_again.is_none() {
                        llm::cancel_all();
                        h.llm_cancel.store(true, Ordering::Release);
                        h.stop_audio_flag.store(true, Ordering::SeqCst);
                        h.audio_tx
                            .send(AudioMessage::Stop)
                            .context("Аудиоплеер остановлен")?;
                    }
                    if let Some((_at, score, name)) = wake_again {
                        eprintln!(
                            "🎯 Wake word повторно: {} ({:.3}) — отменяю текущую работу",
                            name, score
                        );
                        llm::cancel_all();
                        h.llm_cancel.store(true, Ordering::SeqCst);
                        h.stop_audio_flag.store(true, Ordering::SeqCst);
                        let _ = h.audio_tx.send(AudioMessage::Stop);
                        let _ = h.events.send(JarvisEvent::WakeWordDetected {
                            name: name.clone(),
                            score,
                        });
                        // Отклик — как при обычном срабатывании.
                        let global_cfg = get_global_config(&h.commands);
                        let ack = paths::resolve_data_path(&global_cfg.reply_ack);
                        let _ = h
                            .audio_tx
                            .send(AudioMessage::PlayWav(ack.to_string_lossy().to_string()));
                        std::thread::sleep(Duration::from_millis(60));
                        reset_phrase_state(
                            &mut command_buffer,
                            &mut has_speech_started,
                            &mut silence_samples,
                            &mut voiced_samples,
                        );
                        quiet_streak = 0;
                        while h.speaker_rx.try_recv().is_ok() {}
                        wake_worker.reset();
                        audio_history.clear();
                        // Пустая фраза — просто ждём новую команду. Непустая
                        // уже сказанная команда выполняется: повторное «Джарвис»
                        // не должно выбрасывать то, что пользователь просил.
                        if text.trim().is_empty() {
                            listen_window_secs = settings_snap.followup_window_secs;
                            followup_deadline =
                                Some(Instant::now() + Duration::from_secs(listen_window_secs));
                            // Как и после обычного срабатывания: ждём начала
                            // команды недолго, иначе второе «Джарвис» уйдёт в
                            // команду.
                            command_start_deadline =
                                command_start_window(settings_snap.command_start_window_secs)
                                    .map(|d| Instant::now() + d);
                            let _ = h.events.send(JarvisEvent::StateChanged {
                                state: "listening".into(),
                            });
                            continue;
                        }
                        let _ = h.events.send(JarvisEvent::Log {
                            message: "«Джарвис» услышан повторно — текущая работа отменена,                                       сказанная команда выполняется"
                                .into(),
                        });
                    }

                    // «Распознано» печатаем после вердикта фильтра: иначе в
                    // консоли чужая фраза выглядела принятой, хотя она отброшена.

                    println!("📝 Распознано: {:?}", text);

                    let _ = h
                        .events
                        .send(JarvisEvent::Transcript { text: text.clone() });

                    let noise_input = !is_valid(&text);
                    let outcome = if !noise_input {
                        let (tx, worker) = echo::track_turn(h.audio_tx.clone());
                        let player = std::mem::replace(&mut h.audio_tx, tx);
                        let outcome = handle_transcript(&text, &h, &mut rng);
                        h.audio_tx = player;
                        response = Some((worker, Instant::now()));
                        if focus {
                            if matches!(outcome, Outcome::Wake) {
                                // All non-noise Wake outcomes are explicit silence requests.
                                reset_focus = true;
                                response = None;
                            } else {
                                h.speaker_tx
                                    .send(SpeakerQuery::HoldFocus)
                                    .context("Проверка голоса остановлена")?;
                            }
                        }
                        outcome
                    } else {
                        eprintln!("🔇 Шум или пустой ввод");
                        if !generating && followup_expired_or_none(followup_deadline) {
                            let global_cfg = get_global_config(&h.commands);
                            let _ = h
                                .audio_tx
                                .send(AudioMessage::PlayWav(global_cfg.reply_error));
                            Outcome::Wake
                        } else {
                            Outcome::Followup
                        }
                    };

                    command_buffer.clear();
                    has_speech_started = false;
                    silence_samples = 0;
                    voiced_samples = 0;

                    match outcome {
                        Outcome::Wake => {
                            state = AppState::WaitingForWakeWord;
                            followup_deadline = None;
                            last_outcome_followup = false;
                            audio_history.clear();
                            wake_worker.reset();
                            let _ = h.events.send(JarvisEvent::StateChanged {
                                state: "wake_word".into(),
                            });
                        }
                        Outcome::Followup => {
                            state = AppState::WaitingForCommand;
                            last_outcome_followup = true;
                            // Пустое распознавание (шум) окно не продлевает:
                            // иначе фоновый шум держит ассистента в режиме
                            // слушания бесконечно, съедая цикл за циклом.
                            if !noise_input || followup_deadline.is_none() {
                                listen_window_secs = settings_snap.followup_window_secs;
                                followup_deadline = followup_deadline_after(listen_window_secs);
                            }
                            audio_history.clear();
                            let _ = h.events.send(JarvisEvent::StateChanged {
                                state: "listening".into(),
                            });
                        }
                    }

                    continue;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    return Err(anyhow::anyhow!("STT-воркер остановился"));
                }
            }
        }

        // Догоняем без потерь: пока движок был занят, в канале лежит хвост
        // звука — забираем ВСЁ. Дропать нельзя: окно wake-детектора и
        // запись команды получают дыры, детектор слепнет во время речи.
        while pending_audio.len() < 128
            && let Ok(newer) = mic_rx.try_recv()
        {
            pending_audio.push_back(newer);
        }
        if pending_audio.len() > 24 && last_backlog_log.elapsed() > Duration::from_secs(5) {
            last_backlog_log = Instant::now();
            eprintln!(
                "🎤 Отставание микрофона: в очереди {} чанков (движок не успевал)",
                pending_audio.len()
            );
        }

        let chunk = match pending_audio.pop_front() {
            Some(c) => c,
            None => match mic_rx.recv_timeout(if fast_response && state == AppState::Processing {
                // Pick up a completed STT job promptly even between microphone frames.
                Duration::from_millis(10)
            } else {
                Duration::from_millis(50)
            }) {
                Ok(c) => c,
                Err(_) => continue,
            },
        };

        // Ресемплинг с сохранением состояния: без него на стыках чанков
        // были щелчки, а с линейной интерполяцией без фильтра — алиасинг,
        // из-за которого CTC-детектор не узнавал активационное слово.
        if native_sr != mic_resampler_rate {
            // Сменилось устройство/частота — пересоздаём ресемплер.
            mic_resampler = crate::audio::resample::Resampler::new(native_sr, wake::SAMPLE_RATE)
                .unwrap_or_else(|e| {
                    eprintln!("⚠️ Ресемплер микрофона: {e}");
                    mic_resampler
                });
            mic_resampler_rate = native_sr;
        }
        let mut chunk_16k = Vec::with_capacity(chunk.len() * wake::SAMPLE_RATE / native_sr + 64);
        mic_resampler.process(&chunk, &mut chunk_16k);

        // Уровень микрофона летит в UI всегда, даже пока Джарвис говорит или
        // LLM обрабатывает запрос: звук принимается, просто не обрабатывается
        // как команда. Без этого спектрограмма замирала на всё время ответа.
        let now = Instant::now();
        if now.duration_since(last_mic_level_emit) >= Duration::from_millis(MIC_LEVEL_INTERVAL_MS) {
            let rms = calculate_rms(&chunk_16k);
            let peak_abs = chunk_16k.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
            let raw = (rms.max(peak_abs * 0.65) * 6.0).min(1.0);

            mic_held_level = if raw > mic_held_level {
                raw
            } else {
                mic_held_level * 0.75
            };

            let _ = h.events.send(JarvisEvent::AudioLevel {
                level: mic_held_level,
                source: "mic".into(),
            });
            last_mic_level_emit = now;
        }

        // Историю пополняем всегда, даже когда Джарвис говорит: первые ~0.3 с
        // речи пользователя приходятся на момент, когда он ещё не умолк, и
        // без истории фраза начиналась бы с середины слова.
        let history_capacity = wake::SAMPLE_RATE * HISTORY_BUFFER_SECS;
        let preroll_samples = (wake::SAMPLE_RATE as f32 * PREROLL_SECS) as usize;
        for &s in &chunk_16k {
            if audio_history.len() >= history_capacity {
                audio_history.pop_front();
            }
            audio_history.push_back(s);
        }

        // Пока Джарвис говорит, микрофон как команда не слушаем: иначе хвост
        // его же речи будет распознан как ответ пользователя. Но за уровнем
        // следим: пользователь может перебить (barge_in).
        let speaking_now =
            h.is_speaking.load(Ordering::SeqCst) && !crate::io::timers::alarm_ringing();
        if speaking_now && candidate.is_none() {
            was_speaking = true;
            audio_history.clear();
            activation = None;
            if state == AppState::Processing || (focus && state == AppState::WaitingForWakeWord) {
                continue;
            }
            let floor = speech_floor(settings_snap.silence_rms_threshold, noise_floor);
            if barge.on_playback_chunk(&chunk_16k, now, floor) {
                command_buffer = barge.take_preroll();
                candidate = Some((state, command_buffer.len()));
                has_speech_started = true;
                stream_final = None;
                voiced_samples = command_buffer.len();
                silence_samples = 0;
                quiet_streak = 0;
                state = AppState::WaitingForCommand;
                command_start_deadline = None;
            }
            continue;
        }

        if was_speaking && !speaking_now {
            was_speaking = false;
            barge.reset_playback();
            if candidate.is_some() || state == AppState::Processing {
                if last_outcome_followup {
                    followup_deadline = followup_deadline_after(listen_window_secs);
                }
                continue;
            }
            has_speech_started = false;
            silence_samples = 0;
            voiced_samples = 0;
            command_buffer.clear();
            // Хвост не выбрасываем: пользователь нередко начинает говорить
            // сразу после ответа, и раньше начало его фразы просто
            // исчезало. Последние POST_SPEAK_KEEP_SECS уходят в пре-ролл
            // следующей фразы.
            let mut tail: Vec<f32> = Vec::new();
            while let Ok(c) = mic_rx.try_recv() {
                tail.extend_from_slice(&c);
            }
            while let Some(c) = pending_audio.pop_back() {
                tail.extend_from_slice(&c);
            }
            let keep = (wake::SAMPLE_RATE as f32 * POST_SPEAK_KEEP_SECS) as usize;
            if tail.len() > keep {
                tail.drain(..tail.len() - keep);
            }
            for &sample in &tail {
                if audio_history.len() >= history_capacity {
                    audio_history.pop_front();
                }
                audio_history.push_back(sample);
            }
            // Ответ закончился: окно уточнения начинается заново, если
            // предыдущая реплика была вопросом владельца (а не шумом).
            if last_outcome_followup
                && (settings_snap.followup_window_secs > 0
                    || crate::core::choice::remaining().is_some())
            {
                listen_window_secs = settings_snap.followup_window_secs;
                followup_deadline = followup_deadline_after(listen_window_secs);
            }
            std::thread::sleep(Duration::from_millis(POST_SPEAK_GUARD_MS));
            audio_history.clear();
            continue;
        }

        // Окно начала команды: после фразы-активации ждём, пока владелец
        // заговорит. Не заговорил — возвращаемся в режим активации: иначе
        // второе «Джарвис» подряд уходило в команду и терялось.
        if command_start_expired(command_start_deadline, Instant::now(), has_speech_started) {
            command_start_deadline = None;
            if state == AppState::WaitingForCommand {
                println!(
                    "⏳ Пользователь не начал говорить за {} сек — возвращаюсь в режим активации",
                    settings_snap.command_start_window_secs
                );
                state = AppState::WaitingForWakeWord;
                reset_focus |= focus && !generating;
                followup_deadline = None;
                command_buffer.clear();
                wake_worker.reset();
                audio_history.clear();
                has_speech_started = false;
                silence_samples = 0;
                voiced_samples = 0;
                quiet_streak = 0;
                let _ = h.events.send(JarvisEvent::StateChanged {
                    state: "wake_word".into(),
                });
            }
        }

        if let Some(deadline) = followup_deadline
            && !(focus && (generating || playing))
            && state != AppState::Processing
            // A pending utterance may finish but cannot renew the lease until verified.
            && !(focus && has_speech_started)
            && Instant::now() > deadline
        {
            if state == AppState::WaitingForCommand && has_speech_started {
                // Пользователь уже говорит: окно прямого слушания больше не
                // актуально. Не обрываем фразу на полуслове — продлеваем
                // до конца речи, итог выставит обработка транскрипта.
                followup_deadline =
                    Some(Instant::now() + Duration::from_secs(listen_window_secs.max(1)));
            } else if state == AppState::WaitingForCommand {
                // Ожидающий выбор живёт дольше обычного окна: пока он не
                // истёк, остаёмся в режиме слушания.
                if let Some(left) = crate::core::choice::remaining() {
                    followup_deadline = Some(Instant::now() + left);
                    continue;
                }
                // То же и для отправки сообщения: на вопрос «Кому писать?»
                // нужно время, а обычное окно слушания короткое.
                if crate::net::messaging::is_pending() {
                    followup_deadline = Some(Instant::now() + Duration::from_secs(30));
                    continue;
                }
                crate::core::choice::expire();
                crate::net::messaging::clear();
                println!(
                    "🔒 Окно прямого слушания ({} сек) истекло. Переход в режим вакворда.",
                    listen_window_secs
                );

                state = AppState::WaitingForWakeWord;
                reset_focus |= focus;
                last_outcome_followup = false;
                command_buffer.clear();
                wake_worker.reset();
                audio_history.clear();

                has_speech_started = false;
                silence_samples = 0;
                voiced_samples = 0;
                quiet_streak = 0;
                followup_deadline = None;
                let _ = h.events.send(JarvisEvent::StateChanged {
                    state: "wake_word".into(),
                });
            } else {
                followup_deadline = None;
            }
        }

        match state {
            AppState::WaitingForWakeWord => {
                // Звук отдаём детектору: он считает окно на Metal отдельным
                // потоком. Здесь мы только кладём звук и забираем готовый
                // результат — цикл микрофона не ждёт GPU никогда.
                wake_worker.push_audio(chunk_16k);

                let reply = wake_worker.take_reply();

                // Диагностика: что «слышит» детектор — в журнал. С совпадением
                // — раз в 2 с; без него (тишина/чужая речь) — раз в 10 с, но
                // обязательно: без этих строк глухоту детектора не отличить
                // от мёртвого микрофона (репорт 2026-11-21: «вообще ничего»).
                if let Some(reply) = reply.as_ref() {
                    let interval = if reply.score.is_some() { 2 } else { 10 };
                    if last_score_log.elapsed() > Duration::from_secs(interval) {
                        last_score_log = Instant::now();
                        let _ = h.events.send(JarvisEvent::Log {
                            message: format!(
                                "🎯 wake: {:?} — {} (расчёт {:?})",
                                reply.score, reply.diag, reply.elapsed
                            ),
                        });
                    }

                    // Почти срабатывание: декод изменился, но порог не взят.
                    // Без этих строк непонятно, каких слов не хватает
                    // детектору, — журнал показывает только окончательные
                    // «тишину» и совпадения.
                    if reply.hit.is_none()
                        && reply.score.is_some()
                        && !reply.decoded.is_empty()
                        && reply.decoded != last_wake_decoded
                        && last_near_miss_log.elapsed() > Duration::from_secs(2)
                    {
                        last_wake_decoded = reply.decoded.clone();
                        last_near_miss_log = Instant::now();
                        let _ = h.events.send(JarvisEvent::Log {
                            message: format!(
                                "🎯 wake почти: «{}» (порог {:.3}, счёт {:?})",
                                reply.decoded, reply.threshold, reply.score
                            ),
                        });
                    }
                }

                let hit = if let Some((hit, rx, started)) = activation.take() {
                    match rx.try_recv() {
                        Ok(Verdict::Owner) => Some(hit),
                        Err(TryRecvError::Empty) => {
                            activation = Some((hit, rx, started));
                            continue;
                        }
                        _ => {
                            wake_worker.reset();
                            None
                        }
                    }
                } else if let Some((hit, window)) =
                    reply.and_then(|r| r.hit.map(|hit| (hit, r.activation)))
                {
                    if focus {
                        let (reply, rx) = sync_channel(0);
                        let started = Instant::now();
                        let query = SpeakerQuery::Focus {
                            samples: window.to_vec(),
                            threshold: settings_snap.speaker_threshold,
                            require_owner: settings_snap.speaker_filter,
                            purpose: FocusPurpose::Activation,
                            reply,
                            started,
                        };
                        if h.speaker_tx.try_send(query).is_ok() {
                            activation = Some((hit, rx, started));
                        }
                        continue;
                    }
                    Some(hit)
                } else {
                    None
                };
                if let Some(d) = hit {
                    eprintln!("🎯 Wake word: {} ({:.3})", d.name, d.score);
                    last_wake_decoded.clear();
                    let _ = h.events.send(JarvisEvent::WakeWordDetected {
                        name: d.name.clone(),
                        score: d.score,
                    });

                    let global_cfg = get_global_config(&h.commands);
                    let ack = paths::resolve_data_path(&global_cfg.reply_ack);
                    let _ = h
                        .audio_tx
                        .send(AudioMessage::PlayWav(ack.to_string_lossy().to_string()));

                    // Небольшая пауза, чтобы хвост подтверждающего звука
                    // не попал в буфер команды.
                    std::thread::sleep(Duration::from_millis(60));

                    wake_worker.reset();
                    audio_history.clear();

                    state = AppState::WaitingForCommand;
                    listen_window_secs = settings_snap.followup_window_secs;
                    followup_deadline =
                        Some(Instant::now() + Duration::from_secs(listen_window_secs));
                    // Окно начала команды: ждём, пока владелец заговорит.
                    // Не заговорил — возвращаемся в режим активации.
                    command_start_deadline =
                        command_start_window(settings_snap.command_start_window_secs)
                            .map(|d| Instant::now() + d);

                    command_buffer.clear();
                    has_speech_started = false;
                    silence_samples = 0;
                    voiced_samples = 0;
                    quiet_streak = 0;
                    let _ = h.events.send(JarvisEvent::StateChanged {
                        state: "listening".into(),
                    });
                }
            }

            AppState::WaitingForCommand => {
                let chunk_rms = calculate_rms(&chunk_16k);

                // Порог речи: не ниже настройки и заметно выше фонового шума.
                let mut speech_floor =
                    speech_floor(settings_snap.silence_rms_threshold, noise_floor);
                if candidate.is_some() && speaking_now {
                    speech_floor = barge.capture_floor(speech_floor);
                }
                // Мягкий порог старта: тихая речь (тише жёсткого порога, но
                // заметно выше фона) начинает фразу после короткой выдержки —
                // мусор, пролезший через него, отсекает лимит минимальной фразы.
                let start_floor = quiet_start_floor(
                    speech_floor,
                    noise_floor,
                    settings_snap.silence_rms_threshold,
                );

                if chunk_rms >= speech_floor {
                    quiet_streak = 0;
                    voiced_samples += chunk_16k.len();
                    if !has_speech_started {
                        has_speech_started = true;
                        // Живая фраза начинается с пре-ролла: начало слова —
                        // часть реплики, и поток должен знать о нём сразу.
                        stream_final = None;
                        if live {
                            stream_begin(&stream_tx);
                        }
                        let preroll = take_preroll(&audio_history, preroll_samples);
                        if !preroll.is_empty() {
                            command_buffer.extend_from_slice(&preroll);
                            if live {
                                let _ = stream_tx.send(StreamCmd::Push(preroll));
                            }
                        }
                    }
                    silence_samples = 0;
                } else if !has_speech_started && chunk_rms >= start_floor {
                    // Тихая речь: копим выдержку, затем начинаем фразу.
                    quiet_streak += chunk_16k.len();
                    if quiet_streak >= (QUIET_START_SECS * wake::SAMPLE_RATE as f32) as usize {
                        quiet_streak = 0;
                        has_speech_started = true;
                        // Тихая фраза — тоже живая: пре-ролл уходит в поток.
                        stream_final = None;
                        if live {
                            stream_begin(&stream_tx);
                        }
                        let preroll = take_preroll(&audio_history, preroll_samples);
                        if !preroll.is_empty() {
                            command_buffer.extend_from_slice(&preroll);
                            if live {
                                let _ = stream_tx.send(StreamCmd::Push(preroll));
                            }
                        }
                        voiced_samples = command_buffer.len();
                        silence_samples = 0;
                    }
                } else {
                    quiet_streak = 0;
                    // Тишина: обновляем оценку фона (только когда не говорим),
                    // чтобы порог подстраивался под комнату.
                    if !has_speech_started {
                        noise_floor = update_noise_floor(noise_floor, chunk_rms, noise_ceiling);
                    }
                    if has_speech_started {
                        // Считаем реальную тишину. Отдельного детектора речи
                        // в движке нет: фразу закрывает только пауза.
                        silence_samples += chunk_16k.len();
                    }
                }

                // Пользователь заговорил — окно начала команды закрыто:
                // дальше работает обычное окно прямого слушания.
                if has_speech_started {
                    command_start_deadline = None;
                }

                if has_speech_started {
                    command_buffer.extend_from_slice(&chunk_16k);
                    // Живой поток: чанк уходит в распознаватель, пока
                    // пользователь говорит. Усиление — как у офлайн-пути:
                    // тихая речь без него не узнаётся.
                    if live {
                        let _ = stream_tx
                            .send(StreamCmd::Push(normalize_gain(&chunk_16k).into_owned()));
                    }

                    // Вердикт фильтра от прошлой фразы: текущая его не ждёт —
                    // ответ вычитываем и выбрасываем.
                    while h.speaker_rx.try_recv().is_ok() {}

                    // Конец фразы — по тишине: сколько секунд подряд звук ниже
                    // порога речи (silence_timeout_secs), либо исчерпан лимит
                    // длины фразы.
                    let reached_max = command_buffer.len() >= max_command_samples;
                    let silence_trigger_samples = crate::latency::end_pause(
                        settings_snap.silence_timeout_secs,
                        voiced_samples,
                        wake::SAMPLE_RATE,
                        fast_response,
                    );
                    // A shorter pause must never disqualify an otherwise valid short word.
                    let enough_audio = command_buffer.len() >= min_command_samples;
                    let usual =
                        (wake::SAMPLE_RATE as f32 * settings_snap.silence_timeout_secs) as usize;
                    let endpoint = reached_max
                        || silence_samples >= usual
                        || (enough_audio && silence_samples >= silence_trigger_samples);

                    if endpoint {
                        // Мало и буфера, и собственно речи — это шум, а не фраза.
                        let too_quiet = voiced_samples < min_voiced_samples;
                        if command_buffer.len() < min_command_samples || too_quiet {
                            if let Some((prior, _)) = candidate.take() {
                                state = prior;
                            }
                            barge.reset_playback();
                            // Не фраза — живой поток тоже выбрасываем.
                            let _ = stream_tx.send(StreamCmd::Abort);
                            command_buffer.clear();
                            has_speech_started = false;
                            silence_samples = 0;
                            voiced_samples = 0;
                            continue;
                        }

                        let pad = (wake::SAMPLE_RATE as f32 * 0.2) as usize;
                        // Тихая фраза усиливается до целевого уровня: ASR и
                        // эмбеддинги обучены на речи нормальной громкости.
                        let voiced_phrase = normalize_gain(&command_buffer);
                        let mut padded = Vec::with_capacity(voiced_phrase.len() + pad * 2);

                        padded.extend(std::iter::repeat_n(0.0f32, pad));
                        padded.extend_from_slice(&voiced_phrase);
                        padded.extend(std::iter::repeat_n(0.0f32, pad));

                        // Живой поток закрывается вместе с фразой: воркер
                        // вернёт итоговый текст, которым заменим пустой офлайн.
                        if live {
                            let _ = stream_tx.send(StreamCmd::Finish);
                        }

                        stt_id = stt_id
                            .checked_add(1)
                            .ok_or_else(|| anyhow::anyhow!("Слишком много фраз"))?;
                        let focus = focus.then(|| FocusCheck {
                            tx: h.speaker_tx.clone(),
                            threshold: settings_snap.speaker_threshold,
                            owner: settings_snap.speaker_filter,
                            pad,
                            preroll: candidate.map_or(0, |(_, len)| len),
                        });
                        if stt_tx
                            .send(SttJob {
                                samples: padded,
                                id: stt_id,
                                focus,
                            })
                            .is_err()
                        {
                            return Err(anyhow::anyhow!("STT-воркер недоступен"));
                        }

                        state = AppState::Processing;
                        processing_since = Some(Instant::now());
                        // Детектору звук больше не нужен: очередь чистим,
                        // чтобы он не выстрелил старым окном после ответа.
                        wake_worker.reset();

                        // Сообщаем UI, что фраза закончилась и пошла обработка.
                        // Без этого события интерфейс узнавал о работе только
                        // от llm_status, и пауза на распознавание выглядела
                        // зависшей визуализацией.
                        let _ = h.events.send(JarvisEvent::StateChanged {
                            state: "processing".into(),
                        });
                    }
                }
            }

            AppState::Processing => {
                // Джарвис думает или говорит — но он всё равно слушает: если
                // пользователь снова сказал «Джарвис», запомним это и отменим
                // текущую работу, как только движок освободится. Пока Джарвис
                // говорит (эхо в микрофоне) — не реагируем.
                wake_worker.push_audio(chunk_16k);
                let reply = wake_worker.take_reply();
                if let Some(d) = reply.and_then(|r| r.hit)
                    && candidate.is_none()
                    && !focus
                    && (!h.is_speaking.load(Ordering::SeqCst) || crate::io::timers::alarm_ringing())
                {
                    eprintln!(
                        "🎯 «Джарвис» услышан во время работы ({:.3}) — отменим текущий ответ",
                        d.score
                    );
                    let _ = h.events.send(JarvisEvent::Log {
                        message: "«Джарвис» услышан во время работы — отменяю текущий ответ".into(),
                    });
                    wake_pending = Some((Instant::now(), d.score, d.name));
                }
            }
        }
    }
}
