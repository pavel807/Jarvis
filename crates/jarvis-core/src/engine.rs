//! Конечный автомат ассистента: wake word → команда → LLM.

use crate::asr::stream_worker::{StreamCmd, StreamOut, spawn_stream_worker};
use crate::audio::{calculate_rms, spawn_stream};
use crate::commands::{CommandsConfig, execute_command, get_global_config};
use crate::events::{EventTx, JarvisEvent};
use crate::llm::{self, ChatTurn, SharedLlm};
use crate::paths;
use crate::router;
use crate::settings::Settings;
use crate::speaker::{SpeakerQuery, SpeakerReply, Verdict};
use crate::stt::Stt;
use crate::text::{
    clean_prompt_text, clean_wakewords_and_prompt, extract_repeat_text, is_valid, prompt_for_llm,
};
use crate::speech::AudioMessage;
use crate::wake;
use crate::{text, topic};
use anyhow::{Context, Result};
use rand::Rng;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

const HISTORY_BUFFER_SECS: usize = 1;
const MIC_LEVEL_INTERVAL_MS: u64 = 40;
/// Сколько миллисекунд речи нужно принять до того, как она станет фразой,
/// от которой берётся преролл (начало слова). 500 мс: потеря первого слога
/// («проиграй» → «играй») недопустима для команд; буфер истории — 1 с.
const PREROLL_SECS: f32 = 0.5;
/// Сколько миллисекунд после озвучки ещё игнорируем вход: в буфере микрофона
/// остаётся хвост только что сказанного.
const POST_SPEAK_GUARD_MS: u64 = 250;

/// Предел ожидания результата распознавания. Зависший STT-воркер не должен
/// оставлять ассистента в состоянии «распознаю» навсегда.
const STT_TIMEOUT: Duration = Duration::from_secs(45);

/// Сколько секунд звука после конца ответа Джарвиса сохраняется как
/// пре-ролл следующей фразы. Пользователь нередко начинает говорить сразу
/// после ответа — раньше этот хвост выбрасывался, и начало фразы терялось.
const POST_SPEAK_KEEP_SECS: f32 = 0.6;

/// Пре-ролл фразы: начало слова из кольца истории микрофона.
///
/// Возвращает копию: начало слова — часть реплики, и поток распознавания
/// должен получить его вместе с остальной фразой.
fn take_preroll(history: &VecDeque<f32>, preroll_samples: usize) -> Vec<f32> {
    let hist_len = history.len();
    let take_samples = hist_len.min(preroll_samples);
    if take_samples == 0 {
        return Vec::new();
    }
    let start_idx = hist_len - take_samples;
    history.iter().skip(start_idx).copied().collect()
}

/// Начать живую фразу: поток сбрасывается, и в него пойдут новые чанки.
fn stream_begin(tx: &Sender<StreamCmd>) {
    let _ = tx.send(StreamCmd::Start);
}

/// Подождать итог живого потока: он может прийти чуть позже офлайна.
///
/// Ждём недолго и только когда офлайн-текст пуст — обычно итог уже на месте.
fn wait_stream_final(
    rx: &Receiver<StreamOut>,
    slot: &mut Option<String>,
    timeout: Duration,
) -> Option<String> {
    let deadline = Instant::now() + timeout;
    loop {
        while let Ok(out) = rx.try_recv() {
            if let StreamOut::Final(text) = out {
                *slot = Some(text);
            }
        }
        if slot.is_some() || Instant::now() >= deadline {
            return slot.clone();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[derive(PartialEq, Debug, Clone, Copy)]
enum AppState {
    WaitingForWakeWord,
    WaitingForCommand,
    Processing,
}

pub struct EngineHandles {
    pub commands: Arc<RwLock<CommandsConfig>>,
    pub settings: Arc<RwLock<Settings>>,
    pub audio_tx: Sender<AudioMessage>,
    pub is_speaking: Arc<AtomicBool>,
    pub stop_audio_flag: Arc<AtomicBool>,
    pub paused: Arc<AtomicBool>,
    pub wakeword_reload: Arc<AtomicBool>,
    pub llm_cancel: Arc<AtomicBool>,
    pub llm_history: Arc<Mutex<Vec<ChatTurn>>>,
    /// Голосовая ветка истории: собственный буфер.
    ///
    /// Общий буфер видно и в интерфейсе, и в Telegram, и в голосе. Раньше
    /// голос очищал его при пробуждении — и вместе с ним стирал транскрипт
    /// пользователя посреди выполнения задачи (LG-9).
    pub voice_history: Arc<Mutex<Vec<ChatTurn>>>,
    pub llm: SharedLlm,
    pub events: EventTx,
    /// Голосовой воркер: запросы верификации и ответы.
    pub speaker_tx: std::sync::mpsc::SyncSender<SpeakerQuery>,
    pub speaker_rx: Receiver<SpeakerReply>,
}

pub struct SttJob {
    pub samples: Vec<f32>,
}

pub fn spawn_stt_worker(
    stt: Arc<Mutex<crate::stt::Stt>>,
) -> (SyncSender<SttJob>, Receiver<anyhow::Result<String>>) {
    let (tx, rx) = sync_channel::<SttJob>(2);
    let (out_tx, out_rx) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        while let Ok(job) = rx.recv() {
            let mut stt = stt.lock().unwrap_or_else(|e| e.into_inner());
            let started = Instant::now();
            // Одна голова на все сценарии — e2e: пунктуация и регистр.
            // Командный разбор и wake-матчинг нормализуют текст сами, а
            // raw-голова остаётся только в диагностическом примере.
            let res = stt.transcribe(&job.samples);
            let secs = job.samples.len() as f32 / wake::SAMPLE_RATE as f32;
            println!(
                "📝 STT[e2e]: {:.1?} на {:.1} с аудио",
                started.elapsed(),
                secs
            );
            let _ = out_tx.send(res);
        }
    });

    (tx, out_rx)
}

fn match_quick_social_response(text: &str, name: &str) -> Option<String> {
    use crate::text::clean_text;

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
enum Outcome {
    Wake,
    Followup,
}

/// Ждёт вердикт фильтра говорящего с ожидаемым `id`, пропуская устаревшие
/// проверки (фоновые проверки перебивания). Таймаут — тоже
/// [`Verdict::Unverified`]: при включённом фильтре фраза не проходит без
/// проверки (fail-closed).
fn wait_for_verdict(rx: &Receiver<SpeakerReply>, expected_id: u64, timeout: Duration) -> Verdict {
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
    let mut rng = rand::thread_rng();
    // Текстовый ввод без микрофона: акустики нет, тон не передаём.
    handle_transcript(text, h, &mut rng);
    // ask() ведёт действие в фоне: ждём его конца — иначе CLI выйдет
    // посреди действия и эффект не случится.
    let done_deadline = Instant::now() + Duration::from_secs(180);
    let before = llm::asks_completed();
    while Instant::now() < done_deadline && llm::asks_completed() <= before {
        std::thread::sleep(Duration::from_millis(150));
    }
    // Даём озвучке доиграть: синтез и проигрывание идут в потоке плеера.
    let spoken_deadline = Instant::now() + Duration::from_secs(60);
    while h.is_speaking.load(Ordering::SeqCst) && Instant::now() < spoken_deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn run_engine(stt: Stt, h: EngineHandles) -> Result<()> {
    // Прогреваем соединение с поисковиком заранее: тогда первый запрос
    // пользователя не платит за DNS и TLS-рукопожатие.
    crate::web::warm_up();

    // Токен отмены движка регистрируем в общем списке: «стоп» и «замолчи»
    // гасят не только голосовую генерацию, но и запросы из интерфейса.
    // Движок живёт до конца процесса, поэтому токен остаётся
    // зарегистрированным: «стоп» из интерфейса должен доставать до него.
    let _cancel_id = llm::register_cancel(Arc::clone(&h.llm_cancel));

    // Каналы и планировщик (по логике OpenJarvis): Telegram-бот и задачи
    // по расписанию живут в фоновых потоках движка и молчат, если не
    // настроены (токен/[[mcp_servers]] в settings.toml).
    crate::telegram::spawn(
        Arc::clone(&h.llm),
        h.audio_tx.clone(),
        h.events.clone(),
        Arc::clone(&h.llm_cancel),
        Arc::clone(&h.llm_history),
    );
    crate::schedule::spawn(Arc::clone(&h.llm), h.audio_tx.clone(), h.events.clone());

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
                if !crate::mic_access::access_step() {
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
    let mut mic_resampler = crate::resample::Resampler::new(native_sr, wake::SAMPLE_RATE)
        .context("Не удалось создать ресемплер микрофона")?;
    let mut mic_resampler_rate = native_sr;

    println!("✅ Микрофон запущен и готов к работе");
    println!("💡 Скажи 'Джарвис' для активации...");

    let stt = Arc::new(Mutex::new(stt));
    let (stt_tx, stt_rx) = spawn_stt_worker(Arc::clone(&stt));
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
    let wake_worker = crate::wake_worker::WakeWorker::spawn(det);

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
    // Фильтр говорящего включён для текущей фразы: сегмент ушёл на
    // верификацию голоса, и в Processing нужно забрать вердикт.
    let mut speaker_check_sent = false;
    // Метка текущей проверки фразы: ответы фоновых проверок перебивания
    // с другими id не принимаются за вердикт фразы.
    let mut speaker_check_id: u64 = 0;
    let mut verify_id: u64 = 1;
    // Подсказка «образцов голоса нет» звучит один раз за сессию, а не на
    // каждой фразе.
    let mut speaker_hint_spoken = false;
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
    // Перебивание сработало: после конца речи Джарвиса буфер фразы
    // пользователя (уже посеянный из кольца) не выбрасывать.
    let mut barge_triggered = false;
    // Сколько сэмплов в начале фразы — пре-ролл перебивания: для проверки
    // голоса он вырезается (там эхо ответа Джарвиса), для STT остаётся.
    let mut barge_preroll_samples = 0usize;
    // Проверка владельца во время ответа: один запрос в полёте, свежий
    // вердикт «владелец» открывает окно триггера перебивания.
    let mut barge_probe_id: Option<u64> = None;
    let mut barge_last_probe: Option<Instant> = None;
    let mut barge_owner_until: Option<Instant> = None;
    // Профиль отсутствует: перебивание по чистой энергии (как раньше).
    let mut barge_free_gate = false;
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

    let _ = h.events.send(JarvisEvent::StateChanged {
        state: "wake_word".into(),
    });

    loop {
        // Живой поток: промежуточный текст текущей фразы уходит в интерфейс
        // сразу, итог — в запас. Дренаж каждый виток (чанк микрофона ≈ 85 мс),
        // поэтому текст в интерфейсе живой.
        while let Ok(out) = stream_rx.try_recv() {
            match out {
                StreamOut::Interim(text) => {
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

        let settings_snap = h.settings.read().unwrap_or_else(|e| e.into_inner()).clone();
        let min_command_samples =
            (wake::SAMPLE_RATE as f32 * settings_snap.min_command_duration_secs) as usize;
        let max_command_samples =
            (wake::SAMPLE_RATE as f32 * settings_snap.max_command_duration_secs) as usize;
        let silence_trigger_samples =
            (wake::SAMPLE_RATE as f32 * settings_snap.silence_timeout_secs) as usize;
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
                wake_pending = None;
                state = AppState::WaitingForCommand;
                command_buffer.clear();
                has_speech_started = false;
                silence_samples = 0;
                voiced_samples = 0;
                continue;
            }
            match stt_rx.try_recv() {
                Ok(res) => {
                    state = AppState::WaitingForCommand;
                    processing_since = None;

                    // Пока шло распознавание, пользователь мог снова позвать
                    // «Джарвис». Это не команда, а новый вызов: старую фразу
                    // выбрасываем и открываем окно слушания заново.
                    // Пока шло распознавание, пользователь мог снова позвать
                    // «Джарвис». Текущую работу отменяем, но уже сказанную
                    // команду не выбрасываем: она распознана, и пользователь её
                    // произнёс.
                    let wake_again = wake_pending.take();
                    let text = match res {
                        Ok(t) => t,
                        Err(e) => {
                            eprintln!("⚠️ Ошибка распознавания: {e}");
                            speaker_check_sent = false;
                            command_buffer.clear();
                            has_speech_started = false;
                            silence_samples = 0;
                            voiced_samples = 0;

                            if followup_expired_or_none(followup_deadline) {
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
                    let text = if text.trim().is_empty() {
                        match wait_stream_final(
                            &stream_rx,
                            &mut stream_final,
                            Duration::from_millis(400),
                        ) {
                            Some(t) if !t.trim().is_empty() => t,
                            _ => text,
                        }
                    } else {
                        text
                    };

                    if let Some((_at, score, name)) = wake_again {
                        eprintln!(
                            "🎯 Wake word повторно: {} ({:.3}) — отменяю текущую работу",
                            name, score
                        );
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
                        speaker_check_sent = false;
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

                    // Вердикт фильтра говорящего: чужая речь не идёт ни в
                    // LLM, ни в команды — движок просто ждёт дальше. Запас до
                    // 4 с: первая фраза после записи нового образца может
                    // застать пересборку профиля (без кэша — ~2 с).
                    if speaker_check_sent {
                        let verdict = wait_for_verdict(
                            &h.speaker_rx,
                            speaker_check_id,
                            Duration::from_millis(4000),
                        );
                        speaker_check_sent = false;
                        match verdict {
                            Verdict::Owner => {}
                            Verdict::Stranger => {
                                println!("🎙️ Посторонний голос — фраза не принята");
                                let _ = h.events.send(JarvisEvent::Log {
                                    message: "Посторонний голос на фоне — фраза пропущена".into(),
                                });
                                reset_phrase_state(
                                    &mut command_buffer,
                                    &mut has_speech_started,
                                    &mut silence_samples,
                                    &mut voiced_samples,
                                );
                                // Followup закрываем: чужая фраза не продолжение
                                // диалога с владельцем.
                                state = AppState::WaitingForWakeWord;
                                followup_deadline = None;
                                wake_worker.reset();
                                audio_history.clear();
                                continue;
                            }
                            Verdict::Unverified(reason) => {
                                // Fail-closed: профиль есть, проверить не вышло —
                                // фраза не проходит, но владелец получает честную
                                // просьбу повторить вместо молчаливого игнора.
                                eprintln!("🎙️ Голос не верифицирован ({reason}) — вежливый отказ");
                                let _ = h.events.send(JarvisEvent::Log {
                                    message: format!(
                                        "Голос не верифицирован: {reason} — фраза не принята"
                                    ),
                                });
                                let _ = h.audio_tx.send(AudioMessage::SynthesizeAndPlay(
                                    "Не смог проверить голос. Повтори ещё раз, пожалуйста.".into(),
                                ));
                                reset_phrase_state(
                                    &mut command_buffer,
                                    &mut has_speech_started,
                                    &mut silence_samples,
                                    &mut voiced_samples,
                                );
                                state = AppState::WaitingForWakeWord;
                                followup_deadline = None;
                                wake_worker.reset();
                                audio_history.clear();
                                continue;
                            }
                            Verdict::Unavailable(reason) => {
                                // Проверять нечем (пайплайн не загрузился) —
                                // фильтр не работает, но фраза проходит.
                                // Раньше здесь был отказ, и ассистент становился
                                // глухим навсегда: выйти можно было только
                                // выключив фильтр в настройках.
                                if !speaker_hint_spoken {
                                    speaker_hint_spoken = true;
                                    println!(
                                        "🎙️ Фильтр голоса недоступен ({reason}) — пропускаю всё"
                                    );
                                    let _ = h.events.send(JarvisEvent::Log {
                                        message: format!(
                                            "Фильтр голоса недоступен ({reason}) — проверка отключена"
                                        ),
                                    });
                                }
                                // Фраза идёт дальше как обычная.
                            }
                            Verdict::NoProfile => {
                                // Фильтр включён, но образцов нет: пропускаем,
                                // но один раз честно говорим, что он не работает.
                                if !speaker_hint_spoken {
                                    speaker_hint_spoken = true;
                                    println!("🎙️ Фильтр голоса не активен: образцов владельца нет");
                                    let _ = h.events.send(JarvisEvent::Log {
                                        message: "Фильтр «только мой голос» не работает: нет записанных образцов".into(),
                                    });
                                    let _ = h.audio_tx.send(AudioMessage::SynthesizeAndPlay(
                                        "Образцы моего голоса не записаны, фильтр «только мой голос» не работает. Запиши их в разделе «Обучение».".into(),
                                    ));
                                }
                            }
                        }
                    }

                    println!("📝 Распознано: {:?}", text);

                    let _ = h
                        .events
                        .send(JarvisEvent::Transcript { text: text.clone() });

                    let noise_input = !is_valid(&text);
                    let outcome = if !noise_input {
                        handle_transcript(&text, &h, &mut rng)
                    } else {
                        eprintln!("🔇 Шум или пустой ввод");
                        if followup_expired_or_none(followup_deadline) {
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
                            h.voice_history
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .clear();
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
        while let Ok(newer) = mic_rx.try_recv() {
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
            None => match mic_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(c) => c,
                Err(_) => continue,
            },
        };

        // Ресемплинг с сохранением состояния: без него на стыках чанков
        // были щелчки, а с линейной интерполяцией без фильтра — алиасинг,
        // из-за которого CTC-детектор не узнавал активационное слово.
        if native_sr != mic_resampler_rate {
            // Сменилось устройство/частота — пересоздаём ресемплер.
            mic_resampler = crate::resample::Resampler::new(native_sr, wake::SAMPLE_RATE)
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
        let speaking_now = h.is_speaking.load(Ordering::SeqCst);
        if speaking_now {
            was_speaking = true;
            audio_history.clear();
            if barge_triggered {
                // Перебивание уже сработало: чанк копится в кольцо трекера,
                // а посеянная фраза пользователя не трогается — Джарвис ещё
                // доигрывает последние миллисекунды до стопа.
                let floor = speech_floor(settings_snap.silence_rms_threshold, noise_floor);
                barge.on_playback_chunk(&chunk_16k, now, floor);
                continue;
            }
            command_buffer.clear();
            has_speech_started = false;

            // --- Перебивание по голосу владельца (speakrs) ---
            // Энергетический трекер даёт «кто-то говорит громче эха»;
            // фоновая проверка speakrs подтверждает, что это ВЛАДЕЛЕЦ, а не
            // телевизор или видео: эхо синтезированного голоса Джарвиса на профиль
            // владельца не похоже. Нет профиля или фильтр выключен —
            // перебивание работает по энергии, как раньше.
            if settings_snap.speaker_filter
                && !barge_free_gate
                && barge.warmed_up()
                && barge_probe_id.is_none()
                && barge_last_probe.map_or(true, |t| {
                    now.duration_since(t) >= Duration::from_millis(BARGE_VERIFY_INTERVAL_MS)
                })
                && barge.ring_secs() >= BARGE_VERIFY_WINDOW_SECS
            {
                barge_last_probe = Some(now);
                // id ставим ТОЛЬКО после успешной отправки: иначе при
                // переполненной очереди гейта id оставался бы занятым
                // навсегда, и перебивание по голосу владельца перестало бы
                // работать до конца сессии.
                let probe_id = verify_id;
                verify_id = verify_id.wrapping_add(1);
                if h.speaker_tx
                    .try_send(SpeakerQuery::Verify {
                        id: probe_id,
                        samples: barge.recent_window(BARGE_VERIFY_WINDOW_SECS),
                        threshold: (settings_snap.speaker_threshold - BARGE_VERIFY_DELTA).max(0.4),
                    })
                    .is_ok()
                {
                    barge_probe_id = Some(probe_id);
                }
            }

            // Ответы фоновых проверок: свежий «владелец» открывает окно
            // триггера; «нет профиля» — постоянный пропуск проверки.
            while let Ok(reply) = h.speaker_rx.try_recv() {
                let SpeakerReply::Verified { id, verdict } = reply;
                if Some(id) == barge_probe_id {
                    barge_probe_id = None;
                    match verdict {
                        Verdict::Owner => {
                            barge_owner_until =
                                Some(now + Duration::from_millis(BARGE_OWNER_TTL_MS));
                        }
                        Verdict::NoProfile => barge_free_gate = true,
                        _ => {}
                    }
                }
                // Чужой id — устаревший ответ, пропускаем.
            }

            let floor = speech_floor(settings_snap.silence_rms_threshold, noise_floor);
            let owner_confirmed =
                barge_free_gate || barge_owner_until.is_some_and(|until| now <= until);
            if owner_confirmed && barge.on_playback_chunk(&chunk_16k, now, floor) {
                barge_triggered = true;
                println!("🎤 Перебивание: голос владельца — глушу речь");
                let _ = h.events.send(JarvisEvent::Log {
                    message: "Перебивание: голос владельца во время ответа".into(),
                });
                // Мгновенная тишина + отмена остатка ответа — тот же путь,
                // что у голосовой команды «замолчи».
                h.stop_audio_flag.store(true, Ordering::SeqCst);
                h.llm_cancel.store(true, Ordering::SeqCst);
                llm::cancel_all();
                let _ = h.audio_tx.send(AudioMessage::Stop);
                // Сказанное до триггера — начало фразы пользователя.
                command_buffer = barge.take_preroll();
                barge_preroll_samples = command_buffer.len();
                has_speech_started = true;
                // Живая фраза начинается с пре-ролла перебивания.
                stream_begin(&stream_tx);
                if !command_buffer.is_empty() {
                    let _ = stream_tx.send(StreamCmd::Push(command_buffer.clone()));
                }
                voiced_samples = command_buffer.len();
                silence_samples = 0;
                quiet_streak = 0;
                state = AppState::WaitingForCommand;
                listen_window_secs = settings_snap.followup_window_secs;
                followup_deadline = Some(Instant::now() + Duration::from_secs(listen_window_secs));
            }
            continue;
        }

        if was_speaking {
            // Озвучка только что закончилась. Обычный случай: выбрасываем хвост
            // из буфера микрофона и коротко молчим, чтобы пользователь не начал
            // говорить в пустоту. После перебивания: фраза пользователя уже
            // посеяна — сохраняем её и продолжаем захват без стража.
            was_speaking = false;
            let keep_phrase = barge_triggered;
            barge_triggered = false;
            barge.reset_playback();
            // Фоновые проверки перебивания завершены вместе с ответом.
            barge_probe_id = None;
            barge_last_probe = None;
            barge_owner_until = None;
            barge_free_gate = false;
            if keep_phrase {
                while mic_rx.try_recv().is_ok() {}
                pending_audio.clear();
                // Хвост эха уже вырезан триггером: пре-ролл фразы важнее
                // стража, спать нельзя — потеряем кусок живой речи.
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
                && (settings_snap.followup_window_secs > 0 || crate::choice::remaining().is_some())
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
                if let Some(left) = crate::choice::remaining() {
                    followup_deadline = Some(Instant::now() + left);
                    continue;
                }
                // То же и для отправки сообщения: на вопрос «Кому писать?»
                // нужно время, а обычное окно слушания короткое.
                if crate::messaging::is_pending() {
                    followup_deadline = Some(Instant::now() + Duration::from_secs(30));
                    continue;
                }
                crate::choice::expire();
                crate::messaging::clear();
                println!(
                    "🔒 Окно прямого слушания ({} сек) истекло. Переход в режим вакворда.",
                    listen_window_secs
                );

                state = AppState::WaitingForWakeWord;
                command_buffer.clear();
                wake_worker.reset();
                audio_history.clear();
                h.voice_history
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clear();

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
                wake_worker.push_audio(chunk_16k.clone());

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

                if let Some(d) = reply.and_then(|r| r.hit) {
                    eprintln!("🎯 Wake word: {} ({:.3})", d.name, d.score);
                    last_wake_decoded.clear();
                    let _ = h.events.send(JarvisEvent::WakeWordDetected {
                        name: d.name.clone(),
                        score: d.score,
                    });

                    // Обращение НЕ верифицируем по голосу: проверка короткого
                    // «Джарвис» по профилю из диктанта отшивала владельца
                    // (репорт пользователя 2026-11-06). Контракт такой: отклик
                    // получает всякий, кого признал детектор wake word
                    // (обучен на образцах владельца), а строгая проверка —
                    // на фразе ПОСЛЕ обращения; чужая команда там отбрасывается.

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
                let speech_floor = speech_floor(settings_snap.silence_rms_threshold, noise_floor);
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
                        stream_begin(&stream_tx);
                        let preroll = take_preroll(&audio_history, preroll_samples);
                        if !preroll.is_empty() {
                            command_buffer.extend_from_slice(&preroll);
                            let _ = stream_tx.send(StreamCmd::Push(preroll));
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
                        stream_begin(&stream_tx);
                        let preroll = take_preroll(&audio_history, preroll_samples);
                        if !preroll.is_empty() {
                            command_buffer.extend_from_slice(&preroll);
                            let _ = stream_tx.send(StreamCmd::Push(preroll));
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
                    let _ = stream_tx.send(StreamCmd::Push(normalize_gain(&chunk_16k)));

                    // Вердикт фильтра от прошлой фразы: текущая его не ждёт —
                    // ответ вычитываем и выбрасываем.
                    while h.speaker_rx.try_recv().is_ok() {}

                    // Конец фразы — по тишине: сколько секунд подряд звук ниже
                    // порога речи (silence_timeout_secs), либо исчерпан лимит
                    // длины фразы.
                    let reached_max = command_buffer.len() >= max_command_samples;
                    let endpoint = silence_samples >= silence_trigger_samples || reached_max;

                    if endpoint {
                        // Мало и буфера, и собственно речи — это шум, а не фраза.
                        let too_quiet = voiced_samples < min_voiced_samples;
                        if command_buffer.len() < min_command_samples || too_quiet {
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

                        // Фильтр говорящего: сегмент уходит на проверку голоса
                        // параллельно с STT — вердикт забирается в Processing.
                        // На проверку идёт фраза БЕЗ пре-ролла перебивания
                        // (там эхо ответа Джарвиса портит сходство).
                        speaker_check_sent = settings_snap.speaker_filter;
                        if speaker_check_sent {
                            let clean = verify_slice(
                                &padded,
                                pad,
                                barge_preroll_samples,
                                (crate::speaker::MIN_SEGMENT_SECS * wake::SAMPLE_RATE as f32)
                                    as usize,
                            )
                            .to_vec();
                            speaker_check_id = verify_id;
                            verify_id = verify_id.wrapping_add(1);
                            let query = SpeakerQuery::Verify {
                                id: speaker_check_id,
                                samples: clean,
                                threshold: settings_snap.speaker_threshold,
                            };
                            if h.speaker_tx.try_send(query).is_err() {
                                // Очередь гейта переполнена — фильтр пропускает фразу.
                                speaker_check_sent = false;
                            }
                        }

                        // Живой поток закрывается вместе с фразой: воркер
                        // вернёт итоговый текст, которым заменим пустой офлайн.
                        let _ = stream_tx.send(StreamCmd::Finish);

                        if stt_tx.send(SttJob { samples: padded }).is_err() {
                            return Err(anyhow::anyhow!("STT-воркер недоступен"));
                        }

                        state = AppState::Processing;
                        processing_since = Some(Instant::now());
                        // Детектору звук больше не нужен: очередь чистим,
                        // чтобы он не выстрелил старым окном после ответа.
                        wake_worker.reset();
                        barge_preroll_samples = 0;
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
                wake_worker.push_audio(chunk_16k.clone());
                let reply = wake_worker.take_reply();
                if let Some(d) = reply.and_then(|r| r.hit)
                    && !h.is_speaking.load(Ordering::SeqCst)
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

/// Во сколько раз речь должна быть громче фона, чтобы считаться речью.
const NOISE_MARGIN: f32 = 1.8;

// --- Перебивание (barge-in) ---

/// Сколько подряд идущих «громких» сэмплов микрофона подтверждают речь
/// пользователя (сек): короче — щелчок, длиннее — заметная задержка реакции.
const BARGE_CONFIRM_SECS: f32 = 0.22;
/// Речь пользователя должна быть во столько раз громче эха голоса Джарвиса
/// (при играющих колонках), чтобы считаться перебиванием.
const BARGE_BASELINE_MARGIN: f32 = 1.8;
/// Разогрев: сколько секунд непрерывной речи Джарвиса слушать, прежде чем
/// разрешить перебивание. За это время базлайн эха выходит на рабочий
/// уровень И короткие системные звуки (отклик на «Джарвис» ~0.6 с, таймеры)
/// не вооружают детектор — иначе ложное перебивание на собственную речь
/// владельца сразу после отклика вклеивало эхо в начало его команды и
/// проверка голоса отвергала чистую фразу.
const BARGE_WARMUP_SECS: f32 = 1.2;
/// Хвост кольца, который становится началом фразы пользователя, сек.
const BARGE_PREROLL_SECS: f32 = 0.35;
/// Глубина кольца микрофона во время речи Джарвиса, сек.
const BARGE_RING_SECS: f32 = 3.0;
/// Пауза между перебиваниями, мс.
const BARGE_COOLDOWN_MS: u64 = 2000;

// --- Подтверждение владельца для перебивания (speakrs) ---

/// Как часто во время ответа проверять окно микрофона на голос владельца, мс.
const BARGE_VERIFY_INTERVAL_MS: u64 = 350;
/// Окно микрофона для фоновой проверки, сек: короче — шумный эмбеддинг.
const BARGE_VERIFY_WINDOW_SECS: f32 = 2.0;
/// Порог для подтверждения владельца: мягче основного (окно содержит эхо
/// ответа вперемешку с голосом), но не ниже разумного пола.
const BARGE_VERIFY_DELTA: f32 = 0.1;
/// Сколько живёт вердикт «владелец» для триггера, мс.
const BARGE_OWNER_TTL_MS: u64 = 1000;

/// Детектор перебивания: во время речи Джарвиса следит за микрофоном поверх
/// эха его собственного голоса и решает, заговорил ли пользователь.
///
/// Эхо (речь Джарвиса из колонок) и голос пользователя неразличимы по
/// природе — только по уровню: пользователь у микрофона громче. Базлайн эха
/// — EMA по чанкам во время ответа; триггер — устойчивое превышение
/// `max(базлайн × поле, порог речи)` в течение [`BARGE_CONFIRM_SECS`].
struct BargeTracker {
    enabled: bool,
    /// Кольцо последних секунд микрофона (источник пре-ролла фразы).
    ring: VecDeque<f32>,
    ring_capacity: usize,
    /// EMA уровня эха во время ответа.
    baseline: f32,
    /// Сэмплы подряд выше порога.
    speech_samples: usize,
    /// Сэмплы с начала текущей речи Джарвиса (для разогрева).
    playback_samples: usize,
    cooldown_until: Option<Instant>,
    /// Перебивание уже сработало в этой реплике.
    triggered: bool,
}

impl BargeTracker {
    fn new(enabled: bool) -> Self {
        let ring_capacity = (BARGE_RING_SECS * wake::SAMPLE_RATE as f32) as usize;
        Self {
            enabled,
            ring: VecDeque::with_capacity(ring_capacity),
            ring_capacity,
            baseline: 0.0,
            speech_samples: 0,
            playback_samples: 0,
            cooldown_until: None,
            triggered: false,
        }
    }

    /// Чанк микрофона во время речи Джарвиса. `true` — перебивание: движок
    /// глушит звук и берёт [`Self::take_preroll`] как начало фразы.
    fn on_playback_chunk(&mut self, chunk: &[f32], now: Instant, speech_floor: f32) -> bool {
        for &s in chunk {
            if self.ring.len() >= self.ring_capacity {
                self.ring.pop_front();
            }
            self.ring.push_back(s);
        }
        if !self.enabled || self.triggered {
            return false;
        }
        if let Some(until) = self.cooldown_until {
            if now < until {
                return false;
            }
            self.cooldown_until = None;
        }

        let rms = calculate_rms(chunk);
        // Разогрев: первые мгновения ответа калибруют базлайн, триггер молчит.
        self.playback_samples += chunk.len();
        if (self.playback_samples as f32 / wake::SAMPLE_RATE as f32) < BARGE_WARMUP_SECS {
            self.baseline = self.baseline * 0.5 + rms * 0.5;
            return false;
        }
        let echo_line = self.baseline * BARGE_BASELINE_MARGIN;
        let trigger_line = echo_line.max(speech_floor);
        // Базлайн поднимает только фоновый уровень: всплески (возможно,
        // пользователь) в калибровку не попадают.
        if rms <= trigger_line {
            self.baseline = self.baseline * 0.9 + rms * 0.1;
            self.speech_samples = self.speech_samples.saturating_sub(chunk.len() / 2);
            return false;
        }
        self.speech_samples += chunk.len();
        if self.speech_samples as f32 / wake::SAMPLE_RATE as f32 >= BARGE_CONFIRM_SECS {
            self.triggered = true;
            self.cooldown_until = Some(now + Duration::from_millis(BARGE_COOLDOWN_MS));
            return true;
        }
        false
    }

    /// Начало фразы пользователя: хвост кольца перед триггером.
    fn take_preroll(&self) -> Vec<f32> {
        let take = ((BARGE_PREROLL_SECS * wake::SAMPLE_RATE as f32) as usize).min(self.ring.len());
        self.ring
            .iter()
            .skip(self.ring.len() - take)
            .copied()
            .collect()
    }

    /// Последние `secs` секунд кольца — окно для фоновой проверки владельца.
    fn recent_window(&self, secs: f32) -> Vec<f32> {
        let take = ((secs * wake::SAMPLE_RATE as f32) as usize).min(self.ring.len());
        self.ring
            .iter()
            .skip(self.ring.len() - take)
            .copied()
            .collect()
    }

    /// Глубина кольца в секундах.
    fn ring_secs(&self) -> f32 {
        self.ring.len() as f32 / wake::SAMPLE_RATE as f32
    }

    /// Разогрев пройден: перебивание разрешено решать.
    fn warmed_up(&self) -> bool {
        (self.playback_samples as f32 / wake::SAMPLE_RATE as f32) >= BARGE_WARMUP_SECS
    }

    /// Речь Джарвиса закончилась без перебивания — сброс калибровки.
    fn reset_playback(&mut self) {
        self.ring.clear();
        self.baseline = 0.0;
        self.speech_samples = 0;
        self.playback_samples = 0;
        self.triggered = false;
    }
}

/// Сброс состояния захвата фразы (после отклонённой/обработанной реплики).
fn reset_phrase_state(
    command_buffer: &mut Vec<f32>,
    has_speech_started: &mut bool,
    silence_samples: &mut usize,
    voiced_samples: &mut usize,
) {
    command_buffer.clear();
    *has_speech_started = false;
    *silence_samples = 0;
    *voiced_samples = 0;
}

/// Сегмент для проверки голоса: без пре-ролла перебивания. Префикс фразы,
/// захваченный триггером перебивания, содержит эхо ответа Джарвиса из
/// колонок — смешанный эмбеддинг не дотягивал до порога, и владелец
/// получал «Посторонний голос». STT при этом видит всю фразу целиком.
/// Чистого хвоста меньше минимума — возвращаем всё (решение за фильтром).
fn verify_slice<'a>(
    padded: &'a [f32],
    pad: usize,
    preroll: usize,
    min_samples: usize,
) -> &'a [f32] {
    let start = pad.saturating_add(preroll);
    if start < padded.len() && padded.len() - start >= min_samples {
        &padded[start..]
    } else {
        padded
    }
}

/// Порог, выше которого чанк считается речью: настройка пользователя, но не
/// ниже фонового шума комнаты с запасом.
fn speech_floor(threshold: f32, noise_floor: f32) -> f32 {
    threshold.max(noise_floor * NOISE_MARGIN)
}

// --- Тихая речь ---

/// Сколько секунд речи выше мягкого порога начинают фразу: меньше — шорохи,
/// больше — первые слова тихой фразы теряются.
const QUIET_START_SECS: f32 = 0.35;

/// Мягкий порог старта для тихой речи: заметно выше фона комнаты, но ниже
/// жёсткого порога. Мусор, пролезший через него, отсекает VAD speakrs
/// (нейронный: тихую речь видит, шорохи — нет) и лимит минимальной фразы.
fn quiet_start_floor(speech_floor: f32, noise_floor: f32, threshold: f32) -> f32 {
    let by_noise = noise_floor * 1.2;
    let by_setting = threshold * 0.5;
    speech_floor
        .min(by_noise)
        .max(by_setting)
        .max(noise_floor * 1.05)
}

// --- Усиление тихой фразы (AGC) ---

/// Целевой уровень фразы (RMS) после усиления.
const AGC_TARGET_RMS: f32 = 0.09;
/// Потолок усиления: тише этого не поднимаем, чтобы не вытягивать шум.
const AGC_MAX_GAIN: f32 = 8.0;

/// Приведение громкости фразы к целевому уровню: ASR и эмбеддинги обучены
/// на речи нормальной громкости, тихий вход давал «шум» и слабое сходство.
/// Только усиление (громкая речь не ослабляется), приращение ограничено.
fn normalize_gain(samples: &[f32]) -> Vec<f32> {
    let rms = calculate_rms(samples);
    if !rms.is_finite() || rms < 1e-4 {
        return samples.to_vec();
    }
    let gain = (AGC_TARGET_RMS / rms).min(AGC_MAX_GAIN).max(1.0);
    if gain <= 1.0 + f32::EPSILON {
        return samples.to_vec();
    }
    samples
        .iter()
        .map(|s| (s * gain).clamp(-1.0, 1.0))
        .collect()
}

/// Оценка фонового шума: экспоненциальное сглаживание, обновляется только
/// в тишине и не поднимается выше потолка (иначе ассистент «оглохнет»).
fn update_noise_floor(current: f32, rms: f32, ceiling: f32) -> f32 {
    (current * 0.95 + rms * 0.05).min(ceiling)
}

fn followup_expired_or_none(deadline: Option<Instant>) -> bool {
    match deadline {
        Some(dl) => Instant::now() >= dl,
        None => true,
    }
}

/// Дедлайн прямого слушания: обычное окно из настроек, но не короче
/// ожидающего выбора. Вопрос «какое окно?» должен жить столько же, сколько
/// сам выбор, иначе ответ «второе» уже некому услышать.
fn followup_deadline_after(settings_secs: u64) -> Option<Instant> {
    let base = Duration::from_secs(settings_secs);
    let wait = match crate::choice::remaining() {
        Some(left) => left.max(base),
        None => base,
    };
    if wait.is_zero() {
        None
    } else {
        Some(Instant::now() + wait)
    }
}

/// Окно начала команды после фразы-активации.
///
/// Короткое окно намеренно меньше окна прямого слушания: пока владелец не
/// заговорил, второе «Джарвис» — это новый вызов, а не продолжение команды.
/// Ноль или мусор в настройке означают «окно выключено».
fn command_start_window(secs: f32) -> Option<Duration> {
    if !secs.is_finite() || secs <= 0.0 {
        return None;
    }
    Some(Duration::from_secs_f32(secs))
}

/// Истекло ли окно начала команды: пора вернуться в режим активации.
///
/// `now` передаётся снаружи — проверка обязана тестироваться без ожидания
/// реальных секунд.
fn command_start_expired(
    deadline: Option<Instant>,
    now: Instant,
    has_speech_started: bool,
) -> bool {
    match deadline {
        Some(dl) => !has_speech_started && now >= dl,
        None => false,
    }
}

/// Фразы-триггеры детерминированного пути к агенту зрения.
const SCREEN_QUESTION_PATTERNS: &[&str] = &[
    "что на экране",
    "что сейчас на экране",
    "что ты видишь",
    "что видишь",
    "что открыто",
    "что на мониторе",
    "что написано на экране",
    "посмотри на экран",
    "проверь экран",
    "опиши экран",
    "опиши что на экране",
    "что у меня на экране",
];

/// «Что ты видишь на экране?» — детерминированный ответ по Accessibility,
/// без LLM-рулетки. Возвращает `Some(Outcome)`, если фраза распознана.
fn is_screen_question(text: &str) -> bool {
    let lowered = crate::text::clean_wakewords_and_prompt(text).to_lowercase();
    SCREEN_QUESTION_PATTERNS.iter().any(|p| lowered.contains(p))
}

fn try_screen_question(text: &str, h: &EngineHandles) -> Option<Outcome> {
    if !is_screen_question(text) {
        return None;
    }
    // Модель зрения удалена: честный отказ вместо выдуманного описания.
    // Детерминированное описание экрана через Accessibility вернётся вместе
    // с модулем автоматизации.
    println!("👀 Вопрос про экран: модель зрения удалена — честный отказ");
    let reply = "Смотреть экран я пока не умею: модель зрения убрали. Могу выполнять команды вслепую — скажи, что сделать.";
    let _ = h
        .audio_tx
        .send(AudioMessage::SynthesizeAndPlay(reply.into()));
    let _ = h.events.send(JarvisEvent::Reply { text: reply.into() });
    Some(Outcome::Followup)
}

/// Ответ на вопрос «задача N сделана?». Молчание и невнятный ответ оставляют
/// задачу открытой — лучше лишняя открытая галочка, чем потерянная задача.
fn handle_task_confirmation(
    expect: &crate::tasks::ExpectDone,
    answer: &str,
    h: &EngineHandles,
) -> Outcome {
    if crate::tasks::is_negative(answer) {
        println!("↩️ Задача {} остаётся открытой", expect.task_id);
        let _ = h.audio_tx.send(AudioMessage::SynthesizeAndPlay(
            "Хорошо, оставляю открытой.".into(),
        ));
        let _ = h.events.send(JarvisEvent::Log {
            message: format!("Задача {} осталась открытой", expect.task_id),
        });
        return Outcome::Followup;
    }

    if !crate::tasks::is_affirmative(answer) {
        println!("🤷 Не понял ответ на вопрос по задаче: {answer:?}");
        let _ = h.audio_tx.send(AudioMessage::SynthesizeAndPlay(
            "Не понял, задача открыта. Скажи да или нет.".into(),
        ));
        return Outcome::Followup;
    }

    match crate::tasks::set_done(expect.task_id, true) {
        Some(task) => {
            println!("✅ Задача {} закрыта: {}", task.id, task.text);
            let _ = h.events.send(JarvisEvent::Log {
                message: format!("✅ Задача {} закрыта: {}", task.id, task.text),
            });
            let next = crate::tasks::speak_next();
            let _ = h.audio_tx.send(AudioMessage::SynthesizeAndPlay(next));
        }
        None => {
            eprintln!("⚠️ Задача {} не найдена при подтверждении", expect.task_id);
            let _ = h
                .audio_tx
                .send(AudioMessage::SynthesizeAndPlay("Закрыл.".into()));
        }
    }

    Outcome::Followup
}

/// Возврат к незакрытой теме: «мы это забыли», «о чём говорили».
///
/// Тема возвращается в историю диалога целиком — вопрос и прошлый ответ, —
/// а модели уходит короткая инструкция «продолжи». Так она продолжает с
/// нужного места и не начинает тему заново. Если возвращаться не к чему,
/// честно говорим об этом, а не выдумываем продолжение.
fn resume_topic(spoken: &str, h: &EngineHandles) -> Outcome {
    let resume = topic::resume();

    let Some(resume) = resume else {
        let reply = "Не помню, о чём мы говорили. Напомни тему.";
        println!("🧠 Возврат к теме: нечего вспоминать");
        let _ = h.events.send(JarvisEvent::Log {
            message: "Просьба вернуться к теме, но память тем пуста".into(),
        });
        let _ = h
            .audio_tx
            .send(AudioMessage::SynthesizeAndPlay(reply.into()));
        return Outcome::Followup;
    };

    println!("🧠 Возврат к теме: {}", resume.topic);
    let _ = h.events.send(JarvisEvent::Log {
        message: format!("Возврат к теме: {}", resume.topic),
    });
    let _ = h.events.send(JarvisEvent::TopicResumed {
        topic: resume.topic,
    });

    let prompt = resume.prompt;
    {
        let mut buf = h.llm_history.lock().unwrap_or_else(|e| e.into_inner());
        // Место под возвращаемый обмен режем заранее, иначе обрезка по
        // лимиту могла бы отрезать его начало — и продолжить было бы нечего.
        let excess = buf.len().saturating_sub(llm::MAX_HISTORY_ENTRIES - 2);
        buf.drain(..excess);
        // Прошлый обмен кладём в историю целиком: без него модели нечего
        // продолжать, и она выдумает тему с нуля.
        buf.push((resume.question, resume.answer));
        buf.push((
            spoken.to_string(),
            "Пользователь попросил вернуться к этой теме и продолжить её.".to_string(),
        ));
    }

    crate::agent_loop::ask(
        Arc::clone(&h.llm),
        llm::CHAT_SYSTEM_PROMPT,
        prompt,
        Arc::clone(&h.llm_history),
        h.audio_tx.clone(),
        h.events.clone(),
        Arc::clone(&h.llm_cancel),
    );

    Outcome::Followup
}

/// Подготовить голосовую ветку истории: свой буфер, скопированный с общего
/// контекста, чтобы «а теперь закрой вкладку» продолжало разговор.
///
/// Возвращает буфер и индекс, с которого считаются новые ходы: их надо
/// перенести в общий буфер, иначе интерфейс не покажет диалог.
fn voice_branch(h: &EngineHandles) -> (Arc<Mutex<Vec<ChatTurn>>>, usize) {
    let voice = Arc::clone(&h.voice_history);
    let from = {
        let mut v = voice.lock().unwrap_or_else(|e| e.into_inner());
        if v.is_empty() {
            let shared = h.llm_history.lock().unwrap_or_else(|e| e.into_inner());
            let tail: Vec<ChatTurn> = shared.iter().rev().take(6).rev().cloned().collect();
            *v = tail;
        }
        v.len()
    };
    (voice, from)
}

/// Перенести новые ходы голосовой ветки в общий буфер: диалог должен быть
/// виден в интерфейсе, но очистка голосовой ветки его не стирает.
fn mirror_voice_turns(
    voice: &Arc<Mutex<Vec<ChatTurn>>>,
    shared: &Arc<Mutex<Vec<ChatTurn>>>,
    from: usize,
) {
    let turns: Vec<ChatTurn> = {
        let v = voice.lock().unwrap_or_else(|e| e.into_inner());
        v.iter().skip(from).cloned().collect()
    };
    if turns.is_empty() {
        return;
    }
    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
    for turn in turns {
        if s.last() != Some(&turn) {
            s.push(turn);
        }
    }
}

fn handle_transcript(text: &str, h: &EngineHandles, rng: &mut impl Rng) -> Outcome {
    h.llm_cancel.store(false, Ordering::SeqCst);
    // Номер обращения: фоновый веб-поиск проверит его перед озвучкой.
    let req_id = llm::new_request();

    // Ожидается ответ на выбор окна: «второе», «2» или название. Явная
    // отмена закрывает выбор; нераспознанная фраза снимает его и идёт
    // обычным путём, чтобы новая команда не потерялась.
    match crate::choice::resolve_text(text) {
        crate::choice::ChoiceResolution::Picked { .. }
        | crate::choice::ChoiceResolution::Cancelled { .. } => return Outcome::Followup,
        crate::choice::ChoiceResolution::Unrecognized
        | crate::choice::ChoiceResolution::NotPending => {}
    }

    // Отправка сообщения ждёт недостающих данных: «Кому писать?» → «Что
    // написать?» → отправлено. Диалог детерминированный: модель тут не
    // нужна, она бы потеряла шаг или выдумала имя.
    match crate::messaging::accept(text) {
        crate::messaging::Reply::Cancelled => {
            llm::speak(&h.audio_tx, &h.events, "Отменил отправку.");
            return Outcome::Followup;
        }
        crate::messaging::Reply::Need(missing) => {
            llm::speak(&h.audio_tx, &h.events, missing.question());
            return Outcome::Followup;
        }
        crate::messaging::Reply::Ready {
            channel,
            contact,
            text: body,
        } => {
            let outcome = match crate::messaging::send(channel, &contact, &body) {
                Ok(msg) => msg,
                Err(reason) => format!("Не отправил: {reason}"),
            };
            println!("💬 {outcome}");
            llm::speak(&h.audio_tx, &h.events, &outcome);
            return Outcome::Followup;
        }
        crate::messaging::Reply::Choose { candidates } => {
            // На имя откликнулось несколько контактов: предлагаем варианты
            // с номерами — столько, сколько нашлось.
            let list = candidates
                .iter()
                .enumerate()
                .map(|(index, name)| format!("{} — {name}", index + 1))
                .collect::<Vec<_>>()
                .join("; ");
            let prompt = format!(
                "На это имя откликнулось несколько контактов: {list}. Кому писать? Скажите номер или имя."
            );
            let options: Vec<crate::choice::ChoiceOption> = candidates
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    crate::choice::ChoiceOption::new(format!("{} — {name}", index + 1))
                })
                .collect();
            let picked = candidates.clone();
            crate::choice::offer_unlimited(
                prompt.clone(),
                options,
                h.audio_tx.clone(),
                h.events.clone(),
                move |index| {
                    let Some(name) = picked.get(index) else {
                        return crate::choice::ChoiceActionResult::fail("Такого контакта уже нет");
                    };
                    if crate::messaging::set_contact(name) {
                        crate::choice::ChoiceActionResult::ok(
                            crate::messaging::Missing::Text.question(),
                        )
                    } else {
                        crate::choice::ChoiceActionResult::fail("Время вышло — начнём заново")
                    }
                },
            );
            println!("👥 Несколько контактов: {list}");
            llm::speak(&h.audio_tx, &h.events, &prompt);
            return Outcome::Followup;
        }
        crate::messaging::Reply::NotPending => {}
    }

    // Шутка берётся из локальной базы: не зависит от сети и модели.
    if crate::jokes::is_joke_request(text) {
        match crate::jokes::tell() {
            Ok(joke) => {
                println!("😄 Шутка: {joke}");
                llm::speak(&h.audio_tx, &h.events, &joke);
            }
            Err(reason) => {
                let speech = format!("Не могу рассказать шутку: {reason}");
                println!("⚠️ {speech}");
                let _ = h.events.send(JarvisEvent::Error {
                    message: speech.clone(),
                });
                llm::speak(&h.audio_tx, &h.events, &speech);
            }
        }
        return Outcome::Followup;
    }

    // Полезный факт — из той же локальной базы: мгновенно, без LLM и сети,
    // без немедленного повтора (как шутки).
    if crate::facts::is_fact_request(text) {
        match crate::facts::tell() {
            Ok(fact) => {
                println!("💡 Факт: {fact}");
                llm::speak(&h.audio_tx, &h.events, &fact);
            }
            Err(reason) => {
                let speech = format!("Не могу рассказать факт: {reason}");
                println!("⚠️ {speech}");
                let _ = h.events.send(JarvisEvent::Error {
                    message: speech.clone(),
                });
                llm::speak(&h.audio_tx, &h.events, &speech);
            }
        }
        return Outcome::Followup;
    }

    // Точная арифметика — мгновенно и всегда верно, до роутера и LLM:
    // «сколько будет 128*46», «15% от 2400». Модель 2B в арифметике
    // ошибается, поэтому считаем сами.
    if let Some(answer) = crate::calc::math_answer(text) {
        println!("🧮 {}", answer.speech);
        llm::speak(&h.audio_tx, &h.events, &answer.speech);
        return Outcome::Followup;
    }

    // Джарвис только что спросил «задача выполнена?» — короткий ответ закрывает
    // галочку, не уходя в LLM.
    if crate::tasks::expecting_done()
        && let Some(expect) = crate::tasks::take_expect_done()
    {
        let cleaned = clean_wakewords_and_prompt(text);
        return handle_task_confirmation(&expect, &cleaned, h);
    }

    if let Some(phrase_to_repeat) = extract_repeat_text(text) {
        println!("🗣️ Озвучивание текста: \"{}\"", phrase_to_repeat);
        let _ = h
            .audio_tx
            .send(AudioMessage::SynthesizeAndPlay(phrase_to_repeat));
        return Outcome::Followup;
    }

    if let Some(spoken) = text::extract_topic_resume(text) {
        return resume_topic(&spoken, h);
    }

    // Имя ассистента: из настроек — «кто ты» отвечает настроенным именем.
    let name = h
        .settings
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .assistant_name
        .clone();
    if let Some(social_reply) = match_quick_social_response(text, &name) {
        println!("⚡ Социальный ответ: \"{}\"", social_reply);
        let _ = h
            .audio_tx
            .send(AudioMessage::SynthesizeAndPlay(social_reply));
        return Outcome::Followup;
    }

    // «Что ты видишь / что на экране?» — детерминированно агенту зрения.
    // Перездавать это в LLM нельзя: маленькая модель отвечает текстом про
    // «текстовое поле» и галлюцинирует — здесь нужен Holo, который видит
    // пиксели. Описание экрана проговаривается как обычный ответ.
    if let Some(outcome) = try_screen_question(text, h) {
        return outcome;
    }

    let (matched_cmd, global_cfg) = {
        let lock = h.commands.read().unwrap_or_else(|e| e.into_inner());
        // Детерминированно выполняем системные команды — стоп речи и
        // завершение работы обязаны срабатывать мгновенно и надёжно с любым
        // размером модели. Простые action-фразы («открой ютуб», «запусти
        // монтаж», «закрой премьер») тоже решаем без модели: маленькая модель
        // именно на них чаще всего ошибалась. Остальное (url/app/search/
        // web/path с контекстом «яндекс музыка» против «яндекс карты»)
        // по-прежнему отдаём LLM с каталогом run_command.
        let matched_cmd = lock
            .find_command(text)
            .filter(|cmd| matches!(cmd.action_type.trim(), "stop" | "exit"))
            .or_else(|| lock.find_action_command(text));
        (matched_cmd, lock.global.clone())
    };

    if let Some(cmd) = matched_cmd {
        println!("✅ Команда: {}", cmd.name);
        let _ = h.events.send(JarvisEvent::CommandMatched {
            name: cmd.name.clone(),
        });

        if cmd.action_type == "stop" {
            h.stop_audio_flag.store(true, Ordering::SeqCst);
            h.llm_cancel.store(true, Ordering::SeqCst);
            // Гасим и запросы, пришедшие из интерфейса: «стоп» должно
            // останавливать ассистента независимо от того, откуда шёл вопрос.
            llm::cancel_all();
            // «Стоп» прерывает и автоматизацию экрана: цикл останавливается
            // между действиями, экран больше не трогается.
            crate::auto::request_cancel();
            let _ = h.audio_tx.send(AudioMessage::Stop);

            let reply_error = global_cfg.reply_error.clone();
            let err_path = paths::resolve_data_path(&reply_error)
                .to_string_lossy()
                .to_string();
            execute_command(
                &cmd,
                text,
                &h.audio_tx,
                &h.events,
                &h.llm,
                Arc::clone(&h.llm_cancel),
                Arc::clone(&h.llm_history),
                &err_path,
            );
            println!("🛑 Команда СТОП: речь остановлена.");
            return Outcome::Wake;
        }

        let reply_error = global_cfg.reply_error.clone();
        let err_path = paths::resolve_data_path(&reply_error)
            .to_string_lossy()
            .to_string();
        // Исполнение сначала, звук-подтверждение после и только при успехе:
        // раньше звук стоял ДО execute_command, и ошибка url/path/command
        // звучала как успех.
        //
        // Команда выполняется в отдельном потоке: она умеет ждать до 30 с
        // (сеть, shell, приложение). На потоке движка это означало, что
        // микрофон не читался, wake-детектор не получал звук, а команда
        // «отмена»/«стоп» не доходила: ассистент выглядел зависшим.
        let cmd_for_thread = cmd.clone();
        let text_for_thread = text.to_string();
        let audio_tx = h.audio_tx.clone();
        let events = h.events.clone();
        let llm = Arc::clone(&h.llm);
        let llm_cancel = Arc::clone(&h.llm_cancel);
        let llm_history = Arc::clone(&h.llm_history);
        let err_path_for_thread = err_path.clone();
        let success_template = global_cfg.reply_success.clone();
        let spawned = std::thread::Builder::new()
            .name("command-runner".into())
            .spawn(move || {
                let ok = execute_command(
                    &cmd_for_thread,
                    &text_for_thread,
                    &audio_tx,
                    &events,
                    &llm,
                    llm_cancel,
                    llm_history,
                    &err_path_for_thread,
                );
                if ok {
                    // Звук подтверждения выбирается уже в потоке команды:
                    // генератор случайных чисел живёт в своём потоке.
                    let sound_num = rand::thread_rng().gen_range(1..=4);
                    let sound_path = paths::resolve_data_path(
                        &success_template.replace("{}", &sound_num.to_string()),
                    );
                    let _ = audio_tx.send(AudioMessage::PlayWav(
                        sound_path.to_string_lossy().to_string(),
                    ));
                } else {
                    let _ = audio_tx.send(AudioMessage::PlayWav(err_path_for_thread));
                }
            });
        if spawned.is_err() {
            eprintln!("⚠️ Не удалось запустить поток выполнения команды");
            let _ = h.audio_tx.send(AudioMessage::PlayWav(err_path));
        }
        return Outcome::Followup;
    }

    // «Замолчи» (и «стоп», «тише») — локальная остановка речи и диалога.
    // Такие фразы нельзя отдавать модели: она отвечает tool-блоком
    // (\"<tool>{\"name\":\"stop\"}</tool>\"), который парсер не понимает, —
    // пользователь слышит мусор вместо тишины.
    if crate::commands::is_silence_request(text) {
        h.stop_audio_flag.store(true, Ordering::SeqCst);
        h.llm_cancel.store(true, Ordering::SeqCst);
        llm::cancel_all();
        // Останавливаем и автоматизацию экрана: цикл встаёт между действиями.
        crate::auto::request_cancel();
        let _ = h.audio_tx.send(AudioMessage::Stop);
        let _ = h.events.send(JarvisEvent::CommandMatched {
            name: "замолчать".to_string(),
        });
        println!("🤫 Замолчал.");
        return Outcome::Wake;
    }

    // Две формы одной фразы.
    //
    // `prompt` — сравнительная: роутер решает по ней, команды ищутся по
    // ней, кэш сайтов — тоже. Знаки препинания тут только мешают.
    //
    // `llm_prompt` — то, как фразу назвал пользователь: e2e-голова
    // GigaAM-v4 ставит пунктуацию и регистр сама, и модель должна видеть
    // вопрос именно вопросом. Раньше знаки срезались по дороге, и «Открыть
    // YouTube?» приходил к модели как «открыть ютуб» — вопрос не отличить
    // от утверждения.
    let prompt = clean_prompt_text(text);
    let llm_prompt = prompt_for_llm(text);

    if !prompt.trim().is_empty() {
        // Голый wake word в окне слушания («Джарвис», даже записанный STT как
        // «жарвис») — не вопрос: молча продолжаем слушать.
        if crate::text::is_wake_only(&prompt) {
            return Outcome::Followup;
        }

        // Мусор STT («юч», обрывок слова) в LLM не гоняем: ответ по шуму
        // гарантированно бесполезен. Окно слушания остаётся открытым —
        // фразу можно повторить.
        if prompt.chars().filter(|c| c.is_alphanumeric()).count() < 3 {
            println!("🔇 Слишком короткий ввод, пропускаю: \"{prompt}\"");
            return Outcome::Followup;
        }

        // Огрызки речи из одних слов-связок («а после», «ну вот») — тоже не
        // вопрос: ответ LLM будет выдумкой ни о чём.
        if crate::text::is_filler_only(&prompt) {
            println!("🔇 Только слова-связки, пропускаю: \"{prompt}\"");
            return Outcome::Followup;
        }

        // Календарь считаем сами: маленькая модель не умеет прибавлять дни
        // («какой день будет послезавтра» → «не знаю»), а так ответ
        // мгновенный, без LLM и без веб-поиска.
        if let Some(answer) = crate::text::calendar_answer(&prompt) {
            println!("📅 Календарь: {answer}");
            let _ = h.audio_tx.send(AudioMessage::SynthesizeAndPlay(answer));
            return Outcome::Followup;
        }

        let intent = router::classify(&prompt);

        // Вопрос о Telegram-каналах — это вопрос о постах, а не о вебе.
        // «Какие последние новости из Telegram-каналов» уходил в поиск и
        // приносил каталоги каналов (tgstat, list.tg): ответ получался на
        // другой вопрос — «какие каналы вообще бывают». Теперь ответ — посты
        // каналов, которые бот видит, а если их нет — честное «не знаю».
        if intent == router::Intent::Chat
            && crate::telegram_channels::wants_channel_posts(&prompt)
        {
            // Вопрос уходит в модель как есть — со знаками: «Какие
            // новости?» и «какие новости» — разные реплики.
            let question = llm_prompt.clone();
            let audio_tx = h.audio_tx.clone();
            let events = h.events.clone();
            let llm = Arc::clone(&h.llm);
            let (voice, from) = voice_branch(h);
            let shared = Arc::clone(&h.llm_history);
            let cancel = Arc::clone(&h.llm_cancel);

            std::thread::spawn(move || {
                match crate::telegram_channels::gather(&question) {
                    Some(ctx) => {
                        println!(
                            "📰 Каналов: {}, постов: {}",
                            ctx.channels.len(),
                            ctx.post_count()
                        );
                        let channel_prompt =
                            crate::telegram_channels::build_prompt(&question, &ctx);
                        crate::agent_loop::ask(
                            llm,
                            llm::CHANNEL_SYSTEM_PROMPT,
                            channel_prompt,
                            Arc::clone(&voice),
                            audio_tx,
                            events,
                            cancel,
                        );
                    }
                    None => {
                        println!("📰 Каналы не нашлись — честный ответ");
                        llm::speak(
                            &audio_tx,
                            &events,
                            "Не вижу постов из ваших Telegram-каналов: добавьте бота в канал или назовите его.",
                        );
                    }
                }
                // Ответ voice-ветки показываем в общем буфере: интерфейс
                // должен видеть диалог, даже если голосовая ветка будет
                // очищена при следующем пробуждении.
                mirror_voice_turns(&voice, &shared, from);
            });

            return Outcome::Followup;
        }

        // Авто-поиск только для обычных вопросов. Команды действия («открой
        // сейчас дипсик») не должны перехватываться, даже если в тексте есть
        // «сейчас», «цена» и т.п.
        // Явная просьба «посмотри в интернете» — прямая команда.
        let explicit_web = intent == router::Intent::Chat && router::explicit_web_request(&prompt);
        let fresh_info = intent == router::Intent::Chat
            && crate::web::looks_like_fresh_info(&prompt)
            // «Какой сегодня день недели» вычисляется из даты в промпте —
            // поиск был бы тратой пары секунд.
            && !router::calendar_question(&prompt);
        // Универсальный факт-вопрос («почему море солёное», «чем отличается…»):
        // не про свежесть — про точность. Маленькая модель выдумывает, поиск
        // отвечает верно. Календарь по-прежнему считаем сами.
        let factual = intent == router::Intent::Chat
            && !fresh_info
            && crate::web::looks_like_factual_question(&prompt)
            && !router::calendar_question(&prompt);
        let web_auto = fresh_info || factual || explicit_web;

        // «Читай дальше» / «дальше» — следующий кусок статьи. Работает только
        // когда статья открыта, поэтому «дальше» в других смыслах не задеваем.
        let wants_more = {
            let t = prompt.to_lowercase().replace('ё', "е");
            (t.contains("читай дальше")
                || t.contains("продолжай читат")
                || t.contains("читай еще")
                || t.split_whitespace()
                    .all(|w| w == "дальше" || w == "пожалуйста")
                    && !t.is_empty())
                && crate::web::last_article_title().is_some()
        };
        if wants_more {
            match crate::web::next_article_chunk() {
                Some(chunk) => {
                    println!(
                        "📖 Читаю дальше ({}, символов осталось: {})",
                        chunk.chars().count(),
                        crate::web::article_remaining()
                    );
                    llm::speak(&h.audio_tx, &h.events, &chunk);
                }
                None => {
                    llm::speak(&h.audio_tx, &h.events, "Статья дочитана до конца.");
                }
            }
            return Outcome::Followup;
        }

        // «Прочитай вслух: …» — озвучиваем указанный текст: искать и
        // открывать тут нечего, а быстрый обработчик статьи озвучивал бы
        // искажённую фразу пользователя.
        if intent == router::Intent::Chat
            && let Some(aloud) = crate::web::read_aloud_target(&prompt)
        {
            println!("🗣 Озвучиваю текст по просьбе");
            llm::speak(&h.audio_tx, &h.events, &aloud);
            return Outcome::Followup;
        }

        // «Почитай статью про X» / «прочитай по ссылке» — явное чтение вслух.
        // Страница качается секундами, поэтому всё в фоне: поиск топ-статьи,
        // извлечение текста, первый кусок в озвучку; «дальше» продолжает.
        // «Прочитай на странице, что такое …» — не сюда: там нужен текст
        // страницы и ответ модели, а не озвучка фразы пользователя.
        if intent == router::Intent::Chat
            && !crate::web::is_page_read_request(&prompt)
            && let Some(target) = crate::web::read_article_target(&prompt)
        {
            let audio_tx = h.audio_tx.clone();
            let events = h.events.clone();
            let cancel = Arc::clone(&h.llm_cancel);
            println!("📖 Читаю: {target}");
            std::thread::spawn(move || {
                if !llm::is_current_request(req_id) || cancel.load(Ordering::SeqCst) {
                    return;
                }
                let url = if target.starts_with("http") {
                    Some(target.clone())
                } else {
                    crate::web::search(&target, 1)
                        .ok()
                        .and_then(|hits| hits.into_iter().next().map(|hit| hit.url))
                };
                let Some(url) = url else {
                    llm::speak(&audio_tx, &events, "Не нашёл подходящей статьи.");
                    return;
                };
                match crate::web::fetch_article(&url) {
                    Ok((title, text)) => {
                        let first = crate::web::start_reading(&title, &text);
                        let lead = if title.is_empty() {
                            "Читаю.".to_string()
                        } else {
                            format!("Читаю: {title}.")
                        };
                        llm::speak(&audio_tx, &events, &format!("{lead} {first}"));
                    }
                    Err(e) => {
                        println!("⚠️ Страница не читается: {e:#}");
                        llm::speak(
                            &audio_tx,
                            &events,
                            "Страница не открылась или без текста — не смог прочитать.",
                        );
                    }
                }
            });
            return Outcome::Followup;
        }

        if web_auto && crate::weather::is_weather_question(&prompt) {
            // Погода — данные, а не рассуждение: детерминированный ответ из
            // API погоды, без поиска (DuckDuckGo отдаёт заглушку, после неё
            // модель отвечала отсебятиной) и без нейросети.
            let city = crate::weather::extract_city(&prompt);
            let default_city = {
                let st = h.settings.read().unwrap_or_else(|e| e.into_inner());
                st.weather_city.clone()
            };
            println!(
                "🌤 Погода: город «{}»",
                city.as_deref().unwrap_or(&default_city)
            );
            let audio_tx = h.audio_tx.clone();
            let events = h.events.clone();
            let llm_cancel = Arc::clone(&h.llm_cancel);
            let req = req_id;
            std::thread::spawn(move || {
                let target = city.unwrap_or(default_city);
                let answer = match crate::weather::fetch(&target) {
                    Ok(w) => crate::weather::speak_answer(&w),
                    Err(e) => {
                        println!("⚠️ Погода: {e:#}");
                        "Не смог узнать погоду: сервис погоды недоступен.".into()
                    }
                };
                if llm::is_current_request(req) && !llm_cancel.load(Ordering::SeqCst) {
                    llm::speak(&audio_tx, &events, &answer);
                }
            });
            return Outcome::Followup;
        }

        if web_auto {
            // «Да посмотри в интернете» без предмета — ищем то, о чём
            // только что говорили (память тем не чистится wake word'ом).
            let query = router::web_query_from(&prompt)
                .or_else(crate::topic::last_question)
                .unwrap_or_else(|| prompt.clone());
            println!("🌐 Ищу в интернете: \"{query}\"");

            let audio_tx = h.audio_tx.clone();
            let events = h.events.clone();
            let llm = Arc::clone(&h.llm);
            let (voice, from) = voice_branch(h);
            let shared = Arc::clone(&h.llm_history);
            let cancel = Arc::clone(&h.llm_cancel);
            // Исходный вопрос уходит в промпт отдельно от поискового
            // запроса: запрос — ключевые слова, вопрос — то, на что надо
            // ответить. Раньше модель видела только запрос и отвечала на
            // «соседний» вопрос.
            let question = llm_prompt.clone();

            std::thread::spawn(move || {
                let _ = match crate::web::search(&query, 5) {
                    Ok(hits) => {
                        // Пока искали, пользователь мог сказать новое слово
                        // или «стоп»: вчерашний курс доллара вслух посреди
                        // нового разговора звучит как бред.
                        if !llm::is_current_request(req_id) || cancel.load(Ordering::SeqCst) {
                            println!("🚫 Поиск устарел — отвечаю молча");
                            return;
                        }
                        match crate::web::build_summary_prompt_with_question(
                            &query, &question, &hits,
                        ) {
                            Some(web_prompt) => {
                                crate::agent_loop::ask(
                                    llm,
                                    llm::WEB_SYSTEM_PROMPT,
                                    web_prompt,
                                    Arc::clone(&voice),
                                    audio_tx,
                                    events,
                                    cancel,
                                );
                            }
                            None => {
                                // Пустая выдача (анти-бот заглушка, блокировка).
                                // Явная просьба «посмотри в интернете» —
                                // честный отказ; для авто-фактов честнее
                                // ответить своими знаниями, чем отказываться
                                // на ровном месте.
                                if explicit_web {
                                    println!("🌐 Выдача пуста — честный отказ");
                                    let _ = events.send(JarvisEvent::Log {
                                        message: "Поиск не дал результатов — честный отказ".into(),
                                    });
                                    llm::speak(&audio_tx, &events, "Не нашёл ответа в интернете.");
                                } else {
                                    println!("🌐 Выдача пуста — отвечаю из своих знаний");
                                    crate::agent_loop::ask(
                                        llm,
                                        llm::CHAT_SYSTEM_PROMPT,
                                        question,
                                        Arc::clone(&voice),
                                        audio_tx,
                                        events,
                                        cancel,
                                    );
                                }
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!("⚠️ Веб-поиск не удался: {e}");
                        if llm::is_current_request(req_id) && !cancel.load(Ordering::SeqCst) {
                            if explicit_web {
                                llm::speak(
                                    &audio_tx,
                                    &events,
                                    "Интернет не отвечает, не смог найти.",
                                );
                            } else {
                                println!("🌐 Поиск не удался — отвечаю из своих знаний");
                                crate::agent_loop::ask(
                                    llm,
                                    llm::CHAT_SYSTEM_PROMPT,
                                    question,
                                    Arc::clone(&voice),
                                    audio_tx,
                                    events,
                                    cancel,
                                );
                            }
                        }
                    }
                };
                // Ответ voice-ветки показываем в общем буфере: интерфейс
                // должен видеть диалог, даже если голосовая ветка будет
                // очищена при следующем пробуждении.
                mirror_voice_turns(&voice, &shared, from);
            });

            return Outcome::Followup;
        }

        // Лог «Вопрос к LLM» печатается в llm::ask — там, где модель
        // действительно понадобилась. Детерминированный план («отправь
        // сообщение») до модели не доходит, и лог должен говорить правду.

        if h.settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .ack_before_llm
        {
            let sound_num = rng.gen_range(1..=4);
            let sound_path = paths::resolve_data_path(
                &global_cfg
                    .reply_success
                    .replace("{}", &sound_num.to_string()),
            );
            let _ = h.audio_tx.send(AudioMessage::PlayWav(
                sound_path.to_string_lossy().to_string(),
            ));
        }

        // Голос работает со своей веткой истории: её очистка при
        // пробуждении не задевает транскрипт интерфейса.
        let (voice, from) = voice_branch(h);
        crate::agent_loop::ask(
            Arc::clone(&h.llm),
            llm::CHAT_SYSTEM_PROMPT,
            llm_prompt,
            Arc::clone(&voice),
            h.audio_tx.clone(),
            h.events.clone(),
            Arc::clone(&h.llm_cancel),
        );
        mirror_voice_turns(&voice, &h.llm_history, from);
    } else {
        println!("❓ Команда не найдена: \"{}\"", text);
        let _ = h.events.send(JarvisEvent::CommandNotFound {
            text: text.to_string(),
        });
        let unknown = paths::resolve_data_path(&global_cfg.reply_unknown);
        let _ = h
            .audio_tx
            .send(AudioMessage::PlayWav(unknown.to_string_lossy().to_string()));
    }

    Outcome::Followup
}

#[cfg(test)]
mod command_start_tests {
    use super::*;

    #[test]
    fn command_start_window_length() {
        assert_eq!(
            command_start_window(3.0),
            Some(Duration::from_secs(3)),
            "окно начала команды"
        );
        // Ноль, отрицательное и мусор означают «окно выключено».
        assert_eq!(command_start_window(0.0), None);
        assert_eq!(command_start_window(-1.0), None);
        assert_eq!(command_start_window(f32::NAN), None);
    }

    #[test]
    fn command_start_expires_only_without_speech() {
        let now = Instant::now();
        let past = Some(now - Duration::from_secs(1));
        let future = Some(now + Duration::from_secs(1));

        // Окно выключено — истекать нечему.
        assert!(!command_start_expired(None, now, false));
        // Пользователь не начал говорить — возвращаемся в режим активации.
        assert!(command_start_expired(past, now, false));
        // Пользователь заговорил — окно больше не мешает.
        assert!(!command_start_expired(past, now, true));
        // Окно ещё не истекло.
        assert!(!command_start_expired(future, now, false));
    }
}
#[cfg(test)]
mod vad_tests {
    use super::*;

    #[test]
    fn barge_does_not_trigger_on_echo_alone() {
        // Колонки играют ответ: эхо стабильно, базлайн калибруется по нему —
        // триггера нет.
        let mut barge = BargeTracker::new(true);
        let now = Instant::now();
        let chunk = vec![0.05f32; 1600]; // 0.1 с эха
        for i in 0..40 {
            assert!(
                !barge.on_playback_chunk(&chunk, now + Duration::from_millis(i * 100), 0.018),
                "эхо не должно перебивать самого Джарвиса"
            );
        }
        assert!(!barge.triggered);
    }

    #[test]
    fn barge_triggers_when_user_is_louder_than_echo() {
        // Эхо ~0.05, пользователь говорит втрое громче: после разогрева
        // (1.2 с — отклик/короткие звуки не вооружают) и накопления
        // BARGE_CONFIRM_SECS — перебивание.
        let mut barge = BargeTracker::new(true);
        let now = Instant::now();
        let echo = vec![0.05f32; 1600];
        for i in 0..15 {
            barge.on_playback_chunk(&echo, now + Duration::from_millis(i * 100), 0.018);
        }
        let voice = vec![0.15f32; 1600]; // 0.1 с голоса
        let mut triggered = false;
        for i in 0..10 {
            if barge.on_playback_chunk(&voice, now + Duration::from_millis(1500 + i * 100), 0.018) {
                triggered = true;
                break;
            }
        }
        assert!(triggered, "громкий пользователь должен перебить эхо 0.05");
        // Хвост кольца стал пре-роллом фразы.
        let preroll = barge.take_preroll();
        assert!(!preroll.is_empty());
        assert!(preroll.len() <= (BARGE_PREROLL_SECS * wake::SAMPLE_RATE as f32) as usize);
    }

    #[test]
    fn barge_does_not_arm_during_short_ack() {
        // Отклик на «Джарвис» ~0.6 с эха: разогрев 1.2 с не пройден —
        // даже громкая речь владельца сразу после отклика не триггерит.
        let mut barge = BargeTracker::new(true);
        let now = Instant::now();
        let ack_echo = vec![0.05f32; 1600];
        for i in 0..6 {
            assert!(!barge.on_playback_chunk(
                &ack_echo,
                now + Duration::from_millis(i * 100),
                0.018
            ));
        }
        let voice = vec![0.3f32; 1600];
        for i in 0..6 {
            assert!(
                !barge.on_playback_chunk(&voice, now + Duration::from_millis(600 + i * 100), 0.018),
                "перебивание не должно срабатывать на отклике"
            );
        }
        assert!(!barge.triggered);
    }

    #[test]
    fn barge_respects_floor_and_cooldown() {
        // Ниже порога речи (в наушниках эха нет) триггера нет.
        let mut barge = BargeTracker::new(true);
        let now = Instant::now();
        let quiet = vec![0.01f32; 1600];
        for i in 0..30 {
            assert!(!barge.on_playback_chunk(&quiet, now + Duration::from_millis(i * 100), 0.018));
        }
        // После срабатывания повторный триггер в cooldown невозможен.
        barge.cooldown_until = Some(now + Duration::from_secs(5));
        barge.triggered = false;
        let loud = vec![0.3f32; 1600];
        assert!(!barge.on_playback_chunk(&loud, now + Duration::from_millis(100), 0.018));
    }

    #[test]
    fn barge_disabled_is_always_silent() {
        let mut barge = BargeTracker::new(false);
        let now = Instant::now();
        let loud = vec![0.3f32; 1600];
        for i in 0..30 {
            assert!(!barge.on_playback_chunk(&loud, now + Duration::from_millis(i * 100), 0.018));
        }
        assert!(!barge.triggered);
    }

    #[test]
    fn verify_slice_cuts_barge_preroll_with_echo() {
        const RATE: usize = 16_000;
        let pad = 3200; // 0.2 с
        let preroll = 5600; // 0.35 с пре-ролла перебивания
        let speech = vec![1.0f32; RATE * 3]; // 3 с чистой речи после эха
        let mut padded = vec![0.0f32; pad];
        padded.extend(vec![2.0f32; preroll]); // «эхо»
        padded.extend_from_slice(&speech);
        padded.extend(vec![0.0f32; pad]);

        let clean = verify_slice(&padded, pad, preroll, RATE);
        // Срез начинается после эха: внутри нет «эха» (2.0), начинается
        // сразу с чистой речи; хвостовой паддинг допустим — trim_silence
        // внутри верификации его снимет.
        assert_eq!(clean.len(), RATE * 3 + pad);
        assert_eq!(clean[0], 1.0);
        assert!(!clean.iter().any(|&s| s == 2.0), "эхо попало в срез");

        // Хвоста после пре-ролла меньше минимума — отдаём всю фразу
        // (решение примет фильтр, а не молчаливый пропуск).
        let short_speech = vec![1.0f32; RATE / 2];
        let mut short_padded = vec![0.0f32; pad];
        short_padded.extend(vec![2.0f32; preroll]);
        short_padded.extend_from_slice(&short_speech);
        short_padded.extend(vec![0.0f32; pad]);
        assert_eq!(
            verify_slice(&short_padded, pad, preroll, RATE).len(),
            short_padded.len()
        );

        // Без перебивания срез = фраза с хвостовым паддингом (без ведущего).
        assert_eq!(
            verify_slice(&padded, pad, 0, RATE).len(),
            padded.len() - pad
        );
    }

    #[test]
    fn quiet_start_floor_is_between_noise_and_speech() {
        // Тихая комната (фон 0.005): жёсткий порог 0.018, мягкий — заметно
        // ниже него и выше фона: тихая речь 0.012 начинает фразу.
        let floor = quiet_start_floor(0.018, 0.005, 0.018);
        assert!(floor < 0.018, "мягкий порог ниже жёсткого: {floor}");
        assert!(floor > 0.005, "мягкий порог выше фона: {floor}");

        // Шумная комната (фон 0.012): мягкий порог не даёт шуму стартовать.
        let floor = quiet_start_floor(0.0216, 0.012, 0.018);
        assert!(floor > 0.012 * 1.05, "порог выше фона с запасом: {floor}");
    }

    #[test]
    fn agc_amplifies_quiet_and_leaves_loud() {
        // Тихая фраза (RMS ~0.01) усиливается к целевому уровню.
        let quiet = vec![0.01f32; 16_000];
        let boosted = normalize_gain(&quiet);
        let new_rms = calculate_rms(&boosted);
        assert!(
            (new_rms - AGC_TARGET_RMS).abs() < AGC_TARGET_RMS * 0.2,
            "RMS после усиления ≈ целевому: {new_rms}"
        );

        // Громкая речь не ослабляется и не клиппуется принудительно.
        let loud = vec![0.5f32; 16_000];
        assert_eq!(normalize_gain(&loud), loud);

        // Цифровая тишина возвращается как есть (усилить тишину = усилить шум).
        let silence = vec![0.0f32; 16_000];
        assert!(normalize_gain(&silence).iter().all(|s| *s == 0.0));
    }

    #[test]
    fn steady_noise_does_not_trigger_speech() {
        let threshold = 0.018f32;
        let ceiling = threshold * 4.0;
        // Комната «шумит» ровно на уровне порога — типичный случай из лога,
        // когда ассистент бесконечно распознавал пустоту.
        let mut floor = 0.0f32;
        for _ in 0..200 {
            floor = update_noise_floor(floor, 0.020, ceiling);
        }
        assert!(
            speech_floor(threshold, floor) > 0.020,
            "порог {} должен подняться выше шума 0.020",
            speech_floor(threshold, floor)
        );
    }

    #[test]
    fn quiet_room_keeps_user_threshold() {
        let threshold = 0.018f32;
        let ceiling = threshold * 4.0;
        let mut floor = 0.0f32;
        for _ in 0..200 {
            floor = update_noise_floor(floor, 0.002, ceiling);
        }
        assert_eq!(speech_floor(threshold, floor), threshold);
        // Обычная речь проходит с большим запасом.
        assert!(0.15 > speech_floor(threshold, floor));
    }

    #[test]
    fn verdict_skips_stale_barge_replies_by_id() {
        // Ответ фоновой проверки перебивания (id 3) не принимается за
        // вердикт фразы (id 9): иначе перебивание прошлого ответа «признавало»
        // чужую фразу владельцем.
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(SpeakerReply::Verified {
            id: 3,
            verdict: Verdict::Owner,
        })
        .unwrap();
        tx.send(SpeakerReply::Verified {
            id: 9,
            verdict: Verdict::Stranger,
        })
        .unwrap();
        assert_eq!(
            wait_for_verdict(&rx, 9, Duration::from_millis(100)),
            Verdict::Stranger
        );
        // Ожидаемого id нет — fail-closed, а не чужой устаревший вердикт.
        let (tx2, rx2) = std::sync::mpsc::channel();
        tx2.send(SpeakerReply::Verified {
            id: 3,
            verdict: Verdict::Owner,
        })
        .unwrap();
        assert_eq!(
            wait_for_verdict(&rx2, 9, Duration::from_millis(50)),
            Verdict::Unverified("фильтр не ответил вовремя")
        );
    }

    #[test]
    fn verdict_timeout_is_fail_closed() {
        let (_tx, rx) = std::sync::mpsc::channel::<SpeakerReply>();
        // Воркер молчит — фраза не проходит, а не «пропущена фильтром».
        assert_eq!(
            wait_for_verdict(&rx, 1, Duration::from_millis(30)),
            Verdict::Unverified("фильтр не ответил вовремя")
        );
    }

    #[test]
    fn noise_floor_is_capped() {
        let ceiling = 0.072f32;
        let mut floor = 0.0f32;
        for _ in 0..500 {
            floor = update_noise_floor(floor, 0.5, ceiling);
        }
        assert!(floor <= ceiling);
    }

    #[test]
    fn screen_question_patterns_match_real_phrases() {
        assert!(is_screen_question("что ты видишь на экране?"));
        assert!(is_screen_question("джарвис что на экране"));
        assert!(is_screen_question("посмотри на экран"));
        assert!(is_screen_question("Что открыто у меня сейчас?"));
        // Не вопросы про экран — не перехватываем.
        assert!(!is_screen_question("какая погода в москве"));
        assert!(!is_screen_question("поставь таймер на пять минут"));
        assert!(!is_screen_question("открой ютуб"));
    }
}
