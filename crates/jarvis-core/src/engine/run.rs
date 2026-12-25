//! Исполнение цикла ассистента: разбор фразы, перебивание, пороги микрофона.
//!
//! Модуль — часть [`crate::engine`]; видимые только движку помощники и их
//! тесты.

use super::*;

pub const NOISE_MARGIN: f32 = 1.8;

// --- Перебивание (barge-in) ---

/// Сколько подряд идущих «громких» сэмплов микрофона подтверждают речь
/// пользователя (сек): короче — щелчок, длиннее — заметная задержка реакции.
pub const BARGE_CONFIRM_SECS: f32 = 0.22;
/// Речь пользователя должна быть во столько раз громче эха голоса Джарвиса
/// (при играющих колонках), чтобы считаться перебиванием.
pub const BARGE_BASELINE_MARGIN: f32 = 1.8;
/// Разогрев: сколько секунд непрерывной речи Джарвиса слушать, прежде чем
/// разрешить перебивание. За это время базлайн эха выходит на рабочий
/// уровень И короткие системные звуки (отклик на «Джарвис» ~0.6 с, таймеры)
/// не вооружают детектор — иначе ложное перебивание на собственную речь
/// владельца сразу после отклика вклеивало эхо в начало его команды и
/// проверка голоса отвергала чистую фразу.
pub const BARGE_WARMUP_SECS: f32 = 1.2;
/// Хвост кольца, который становится началом фразы пользователя, сек.
pub const BARGE_PREROLL_SECS: f32 = 0.35;
/// Глубина кольца микрофона во время речи Джарвиса, сек.
pub const BARGE_RING_SECS: f32 = 3.0;
/// Пауза между перебиваниями, мс.
pub const BARGE_COOLDOWN_MS: u64 = 2000;

// --- Подтверждение владельца для перебивания (speakrs) ---

/// Как часто во время ответа проверять окно микрофона на голос владельца, мс.
pub const BARGE_VERIFY_INTERVAL_MS: u64 = 350;
/// Окно микрофона для фоновой проверки, сек: короче — шумный эмбеддинг.
pub const BARGE_VERIFY_WINDOW_SECS: f32 = 2.0;
/// Порог для подтверждения владельца: мягче основного (окно содержит эхо
/// ответа вперемешку с голосом), но не ниже разумного пола.
pub const BARGE_VERIFY_DELTA: f32 = 0.1;
/// Сколько живёт вердикт «владелец» для триггера, мс.
pub const BARGE_OWNER_TTL_MS: u64 = 1000;

/// Детектор перебивания: во время речи Джарвиса следит за микрофоном поверх
/// эха его собственного голоса и решает, заговорил ли пользователь.
///
/// Эхо (речь Джарвиса из колонок) и голос пользователя неразличимы по
/// природе — только по уровню: пользователь у микрофона громче. Базлайн эха
/// — EMA по чанкам во время ответа; триггер — устойчивое превышение
/// `max(базлайн × поле, порог речи)` в течение [`BARGE_CONFIRM_SECS`].
pub struct BargeTracker {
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
    pub fn new(enabled: bool) -> Self {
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
    pub fn on_playback_chunk(&mut self, chunk: &[f32], now: Instant, speech_floor: f32) -> bool {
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
    pub fn take_preroll(&self) -> Vec<f32> {
        let take = ((BARGE_PREROLL_SECS * wake::SAMPLE_RATE as f32) as usize).min(self.ring.len());
        self.ring
            .iter()
            .skip(self.ring.len() - take)
            .copied()
            .collect()
    }

    /// Последние `secs` секунд кольца — окно для фоновой проверки владельца.
    pub fn recent_window(&self, secs: f32) -> Vec<f32> {
        let take = ((secs * wake::SAMPLE_RATE as f32) as usize).min(self.ring.len());
        self.ring
            .iter()
            .skip(self.ring.len() - take)
            .copied()
            .collect()
    }

    /// Глубина кольца в секундах.
    pub fn ring_secs(&self) -> f32 {
        self.ring.len() as f32 / wake::SAMPLE_RATE as f32
    }

    /// Разогрев пройден: перебивание разрешено решать.
    pub fn warmed_up(&self) -> bool {
        (self.playback_samples as f32 / wake::SAMPLE_RATE as f32) >= BARGE_WARMUP_SECS
    }

    /// Речь Джарвиса закончилась без перебивания — сброс калибровки.
    pub fn reset_playback(&mut self) {
        self.ring.clear();
        self.baseline = 0.0;
        self.speech_samples = 0;
        self.playback_samples = 0;
        self.triggered = false;
    }
}

/// Сброс состояния захвата фразы (после отклонённой/обработанной реплики).
pub fn reset_phrase_state(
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
pub fn verify_slice<'a>(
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
pub fn speech_floor(threshold: f32, noise_floor: f32) -> f32 {
    threshold.max(noise_floor * NOISE_MARGIN)
}

// --- Тихая речь ---

/// Сколько секунд речи выше мягкого порога начинают фразу: меньше — шорохи,
/// больше — первые слова тихой фразы теряются.
pub const QUIET_START_SECS: f32 = 0.35;

/// Мягкий порог старта для тихой речи: заметно выше фона комнаты, но ниже
/// жёсткого порога. Мусор, пролезший через него, отсекает VAD speakrs
/// (нейронный: тихую речь видит, шорохи — нет) и лимит минимальной фразы.
pub fn quiet_start_floor(speech_floor: f32, noise_floor: f32, threshold: f32) -> f32 {
    let by_noise = noise_floor * 1.2;
    let by_setting = threshold * 0.5;
    speech_floor
        .min(by_noise)
        .max(by_setting)
        .max(noise_floor * 1.05)
}

// --- Усиление тихой фразы (AGC) ---

/// Целевой уровень фразы (RMS) после усиления.
pub const AGC_TARGET_RMS: f32 = 0.09;
/// Потолок усиления: тише этого не поднимаем, чтобы не вытягивать шум.
pub const AGC_MAX_GAIN: f32 = 8.0;

/// Приведение громкости фразы к целевому уровню: ASR и эмбеддинги обучены
/// на речи нормальной громкости, тихий вход давал «шум» и слабое сходство.
/// Только усиление (громкая речь не ослабляется), приращение ограничено.
pub fn normalize_gain(samples: &[f32]) -> Vec<f32> {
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
pub fn update_noise_floor(current: f32, rms: f32, ceiling: f32) -> f32 {
    (current * 0.95 + rms * 0.05).min(ceiling)
}

pub fn followup_expired_or_none(deadline: Option<Instant>) -> bool {
    match deadline {
        Some(dl) => Instant::now() >= dl,
        None => true,
    }
}

/// Дедлайн прямого слушания: обычное окно из настроек, но не короче
/// ожидающего выбора. Вопрос «какое окно?» должен жить столько же, сколько
/// сам выбор, иначе ответ «второе» уже некому услышать.
pub fn followup_deadline_after(settings_secs: u64) -> Option<Instant> {
    let base = Duration::from_secs(settings_secs);
    let wait = match crate::core::choice::remaining() {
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
pub fn command_start_window(secs: f32) -> Option<Duration> {
    if !secs.is_finite() || secs <= 0.0 {
        return None;
    }
    Some(Duration::from_secs_f32(secs))
}

/// Истекло ли окно начала команды: пора вернуться в режим активации.
///
/// `now` передаётся снаружи — проверка обязана тестироваться без ожидания
/// реальных секунд.
pub fn command_start_expired(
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
pub const SCREEN_QUESTION_PATTERNS: &[&str] = &[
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
pub fn is_screen_question(text: &str) -> bool {
    let lowered = crate::core::text::clean_wakewords_and_prompt(text).to_lowercase();
    SCREEN_QUESTION_PATTERNS.iter().any(|p| lowered.contains(p))
}

pub fn try_screen_question(text: &str, h: &EngineHandles) -> Option<Outcome> {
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
pub fn handle_task_confirmation(
    expect: &crate::io::tasks::ExpectDone,
    answer: &str,
    h: &EngineHandles,
) -> Outcome {
    if crate::io::tasks::is_negative(answer) {
        println!("↩️ Задача {} остаётся открытой", expect.task_id);
        let _ = h.audio_tx.send(AudioMessage::SynthesizeAndPlay(
            "Хорошо, оставляю открытой.".into(),
        ));
        let _ = h.events.send(JarvisEvent::Log {
            message: format!("Задача {} осталась открытой", expect.task_id),
        });
        return Outcome::Followup;
    }

    if !crate::io::tasks::is_affirmative(answer) {
        println!("🤷 Не понял ответ на вопрос по задаче: {answer:?}");
        let _ = h.audio_tx.send(AudioMessage::SynthesizeAndPlay(
            "Не понял, задача открыта. Скажи да или нет.".into(),
        ));
        return Outcome::Followup;
    }

    match crate::io::tasks::set_done(expect.task_id, true) {
        Some(task) => {
            println!("✅ Задача {} закрыта: {}", task.id, task.text);
            let _ = h.events.send(JarvisEvent::Log {
                message: format!("✅ Задача {} закрыта: {}", task.id, task.text),
            });
            let next = crate::io::tasks::speak_next();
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
pub fn resume_topic(
    spoken: &str,
    h: &EngineHandles,
    turn: Arc<std::sync::atomic::AtomicBool>,
) -> Outcome {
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

    crate::agent::agent_loop::ask(
        Arc::clone(&h.llm),
        llm::CHAT_SYSTEM_PROMPT,
        prompt,
        Arc::clone(&h.llm_history),
        h.audio_tx.clone(),
        h.events.clone(),
        Arc::clone(&turn),
    );

    Outcome::Followup
}

/// Подготовить голосовую ветку истории: свой буфер, скопированный с общего
/// контекста, чтобы «а теперь закрой вкладку» продолжало разговор.
///
/// Возвращает буфер и индекс, с которого считаются новые ходы: их надо
/// перенести в общий буфер, иначе интерфейс не покажет диалог.
pub fn voice_branch(h: &EngineHandles) -> (Arc<Mutex<Vec<ChatTurn>>>, usize) {
    let voice = Arc::clone(&h.voice_history);
    let from = {
        let mut v = voice.lock().unwrap_or_else(|e| e.into_inner());
        if v.is_empty() {
            let shared = h.llm_history.lock().unwrap_or_else(|e| e.into_inner());
            let tail: Vec<ChatTurn> = shared.iter().rev().take(6).rev().cloned().collect();
            *v = tail;
        }
        let excess = v.len().saturating_sub(llm::MAX_HISTORY_ENTRIES - 1);
        v.drain(..excess);
        v.len()
    };
    (voice, from)
}

/// Перенести новые ходы голосовой ветки в общий буфер: диалог должен быть
/// виден в интерфейсе, но очистка голосовой ветки его не стирает.
pub fn mirror_voice_turns(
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

pub fn handle_transcript(text: &str, h: &EngineHandles, rng: &mut impl Rng) -> Outcome {
    llm::cancel_all();
    let turn = crate::core::batch::new_voice_token();
    h.llm_cancel.store(false, Ordering::SeqCst);
    // Номер обращения: фоновый веб-поиск проверит его перед озвучкой.
    let req_id = llm::new_request();
    crate::dive::cancel();

    // Ожидается ответ на выбор окна: «второе», «2» или название. Явная
    // отмена закрывает выбор; нераспознанная фраза снимает его и идёт
    // обычным путём, чтобы новая команда не потерялась.
    match crate::core::choice::resolve_text(text) {
        crate::core::choice::ChoiceResolution::Picked { .. }
        | crate::core::choice::ChoiceResolution::Cancelled { .. } => return Outcome::Followup,
        crate::core::choice::ChoiceResolution::Unrecognized
        | crate::core::choice::ChoiceResolution::NotPending => {}
    }

    if let Some(quiet) = crate::core::batch::dispatch(
        text,
        h.llm.clone(),
        h.llm_history.clone(),
        h.audio_tx.clone(),
        h.events.clone(),
        h.stop_audio_flag.clone(),
    ) {
        crate::net::messaging::clear();
        return if quiet {
            Outcome::Wake
        } else {
            Outcome::Followup
        };
    }
    // A fresh local navigation request cannot become the body of a pending message.
    if let Some(_worker) =
        crate::dive::start(text, h.audio_tx.clone(), h.events.clone(), h.llm.clone())
    {
        crate::net::messaging::clear();
        return Outcome::Followup;
    }

    // Отправка сообщения ждёт недостающих данных: «Кому писать?» → «Что
    // написать?» → отправлено. Диалог детерминированный: модель тут не
    // нужна, она бы потеряла шаг или выдумала имя.
    match crate::net::messaging::accept(text) {
        crate::net::messaging::Reply::Cancelled => {
            llm::speak(&h.audio_tx, &h.events, "Отменил отправку.");
            return Outcome::Followup;
        }
        crate::net::messaging::Reply::Need(missing) => {
            llm::speak(&h.audio_tx, &h.events, missing.question());
            return Outcome::Followup;
        }
        crate::net::messaging::Reply::Ready {
            channel,
            contact,
            text: body,
        } => {
            let outcome = match crate::net::messaging::send(channel, &contact, &body) {
                Ok(msg) => msg,
                Err(reason) => format!("Не отправил: {reason}"),
            };
            println!("💬 {outcome}");
            llm::speak(&h.audio_tx, &h.events, &outcome);
            return Outcome::Followup;
        }
        crate::net::messaging::Reply::Choose { candidates } => {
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
            let options: Vec<crate::core::choice::ChoiceOption> = candidates
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    crate::core::choice::ChoiceOption::new(format!("{} — {name}", index + 1))
                })
                .collect();
            let picked = candidates.clone();
            crate::core::choice::offer_unlimited(
                prompt.clone(),
                options,
                h.audio_tx.clone(),
                h.events.clone(),
                move |index| {
                    let Some(name) = picked.get(index) else {
                        return crate::core::choice::ChoiceActionResult::fail(
                            "Такого контакта уже нет",
                        );
                    };
                    if crate::net::messaging::set_contact(name) {
                        crate::core::choice::ChoiceActionResult::ok(
                            crate::net::messaging::Missing::Text.question(),
                        )
                    } else {
                        crate::core::choice::ChoiceActionResult::fail("Время вышло — начнём заново")
                    }
                },
            );
            println!("👥 Несколько контактов: {list}");
            llm::speak(&h.audio_tx, &h.events, &prompt);
            return Outcome::Followup;
        }
        crate::net::messaging::Reply::NotPending => {}
    }

    // Шутка берётся из локальной базы: не зависит от сети и модели.
    if crate::store::jokes::is_joke_request(text) {
        match crate::store::jokes::tell() {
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
    if crate::core::facts::is_fact_request(text) {
        match crate::core::facts::tell() {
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
    if let Some(answer) = crate::store::calc::math_answer(text) {
        println!("🧮 {}", answer.speech);
        llm::speak(&h.audio_tx, &h.events, &answer.speech);
        return Outcome::Followup;
    }

    // Джарвис только что спросил «задача выполнена?» — короткий ответ закрывает
    // галочку, не уходя в LLM.
    if crate::io::tasks::expecting_done()
        && let Some(expect) = crate::io::tasks::take_expect_done()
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
        return resume_topic(&spoken, h, turn);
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
            crate::agent::auto::request_cancel();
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
                Arc::clone(&turn),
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
        let llm_cancel = Arc::clone(&turn);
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
    if crate::store::commands::is_silence_request(text) {
        h.stop_audio_flag.store(true, Ordering::SeqCst);
        h.llm_cancel.store(true, Ordering::SeqCst);
        llm::cancel_all();
        // Останавливаем и автоматизацию экрана: цикл встаёт между действиями.
        crate::agent::auto::request_cancel();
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
        if crate::core::text::is_wake_only(&prompt) {
            return Outcome::Followup;
        }

        // Мусор STT («юч», обрывок слова) в LLM не гоняем: ответ по шуму
        // гарантированно бесполезен. Окно слушания остаётся открытым —
        // фразу можно повторить.
        if !prompt.chars().any(|c| c.is_alphanumeric()) {
            println!("🔇 Слишком короткий ввод, пропускаю: \"{prompt}\"");
            return Outcome::Followup;
        }

        // Огрызки речи из одних слов-связок («а после», «ну вот») — тоже не
        // вопрос: ответ LLM будет выдумкой ни о чём.
        if crate::core::text::is_filler_only(&prompt) {
            println!("🔇 Только слова-связки, пропускаю: \"{prompt}\"");
            return Outcome::Followup;
        }

        // Календарь считаем сами: маленькая модель не умеет прибавлять дни
        // («какой день будет послезавтра» → «не знаю»), а так ответ
        // мгновенный, без LLM и без веб-поиска.
        if let Some(answer) = crate::core::text::calendar_answer(&prompt) {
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
            && crate::net::telegram_channels::wants_channel_posts(&prompt)
        {
            // Вопрос уходит в модель как есть — со знаками: «Какие
            // новости?» и «какие новости» — разные реплики.
            let question = llm_prompt.clone();
            let audio_tx = h.audio_tx.clone();
            let events = h.events.clone();
            let llm = Arc::clone(&h.llm);
            let (voice, from) = voice_branch(h);
            let shared = Arc::clone(&h.llm_history);
            let cancel = Arc::clone(&turn);

            std::thread::spawn(move || {
                let found = crate::net::telegram_channels::gather(&question);
                if !llm::is_current_request(req_id) || cancel.load(Ordering::Acquire) {
                    return;
                }
                match found {
                    Some(ctx) => {
                        println!(
                            "📰 Каналов: {}, постов: {}",
                            ctx.channels.len(),
                            ctx.post_count()
                        );
                        let channel_prompt =
                            crate::net::telegram_channels::build_prompt(&question, &ctx);
                        if let Some(job) = crate::agent::agent_loop::ask(
                            llm,
                            llm::CHANNEL_SYSTEM_PROMPT,
                            channel_prompt,
                            Arc::clone(&voice),
                            audio_tx,
                            events,
                            cancel,
                        ) {
                            let _ = job.join();
                        }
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
                if llm::is_current_request(req_id) {
                    mirror_voice_turns(&voice, &shared, from);
                }
            });

            return Outcome::Followup;
        }

        // Авто-поиск только для обычных вопросов. Команды действия («открой
        // сейчас дипсик») не должны перехватываться, даже если в тексте есть
        // «сейчас», «цена» и т.п.
        // Явная просьба «посмотри в интернете» — прямая команда.
        let explicit_web = intent == router::Intent::Chat && router::explicit_web_request(&prompt);
        let fresh_info = intent == router::Intent::Chat
            && crate::net::web::looks_like_fresh_info(&prompt)
            // «Какой сегодня день недели» вычисляется из даты в промпте —
            // поиск был бы тратой пары секунд.
            && !router::calendar_question(&prompt);
        // Универсальный факт-вопрос («почему море солёное», «чем отличается…»):
        // не про свежесть — про точность. Маленькая модель выдумывает, поиск
        // отвечает верно. Календарь по-прежнему считаем сами.
        let factual = intent == router::Intent::Chat
            && !fresh_info
            && crate::net::web::looks_like_factual_question(&prompt)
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
                && crate::net::web::last_article_title().is_some()
        };
        if wants_more {
            match crate::net::web::next_article_chunk() {
                Some(chunk) => {
                    println!(
                        "📖 Читаю дальше ({}, символов осталось: {})",
                        chunk.chars().count(),
                        crate::net::web::article_remaining()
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
            && let Some(aloud) = crate::net::web::read_aloud_target(&prompt)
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
            && !crate::net::web::is_page_read_request(&prompt)
            && let Some(target) = crate::net::web::read_article_target(&prompt)
        {
            let audio_tx = h.audio_tx.clone();
            let events = h.events.clone();
            let cancel = Arc::clone(&turn);
            println!("📖 Читаю: {target}");
            std::thread::spawn(move || {
                if !llm::is_current_request(req_id) || cancel.load(Ordering::SeqCst) {
                    return;
                }
                let url = if target.starts_with("http") {
                    Some(target.clone())
                } else {
                    crate::net::web::search(&target, 1)
                        .ok()
                        .and_then(|hits| hits.into_iter().next().map(|hit| hit.url))
                };
                let Some(url) = url else {
                    llm::speak(&audio_tx, &events, "Не нашёл подходящей статьи.");
                    return;
                };
                match crate::net::web::fetch_article(&url) {
                    Ok((title, text)) => {
                        let first = crate::net::web::start_reading(&title, &text);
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

        if web_auto && crate::net::weather::is_weather_question(&prompt) {
            // Погода — данные, а не рассуждение: детерминированный ответ из
            // API погоды, без поиска (DuckDuckGo отдаёт заглушку, после неё
            // модель отвечала отсебятиной) и без нейросети.
            let city = crate::net::weather::extract_city(&prompt);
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
            let llm_cancel = Arc::clone(&turn);
            let req = req_id;
            std::thread::spawn(move || {
                let target = city.unwrap_or(default_city);
                let answer = match crate::net::weather::fetch(&target) {
                    Ok(w) => crate::net::weather::speak_answer(&w),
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
                .or_else(crate::store::topic::last_question)
                .unwrap_or_else(|| prompt.clone());
            println!("🌐 Ищу в интернете: \"{query}\"");

            let audio_tx = h.audio_tx.clone();
            let events = h.events.clone();
            let llm = Arc::clone(&h.llm);
            let (voice, from) = voice_branch(h);
            let shared = Arc::clone(&h.llm_history);
            let cancel = Arc::clone(&turn);
            // Исходный вопрос уходит в промпт отдельно от поискового
            // запроса: запрос — ключевые слова, вопрос — то, на что надо
            // ответить. Раньше модель видела только запрос и отвечала на
            // «соседний» вопрос.
            let question = llm_prompt.clone();

            std::thread::spawn(move || {
                let _ = match crate::net::web::search(&query, 5) {
                    Ok(hits) => {
                        // Пока искали, пользователь мог сказать новое слово
                        // или «стоп»: вчерашний курс доллара вслух посреди
                        // нового разговора звучит как бред.
                        if !llm::is_current_request(req_id) || cancel.load(Ordering::SeqCst) {
                            println!("🚫 Поиск устарел — отвечаю молча");
                            return;
                        }
                        match crate::net::web::build_summary_prompt_with_question(
                            &query, &question, &hits,
                        ) {
                            Some(web_prompt) => {
                                if let Some(job) = crate::agent::agent_loop::ask(
                                    llm,
                                    llm::WEB_SYSTEM_PROMPT,
                                    web_prompt,
                                    Arc::clone(&voice),
                                    audio_tx,
                                    events,
                                    cancel,
                                ) {
                                    let _ = job.join();
                                }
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
                                    if let Some(job) = crate::agent::agent_loop::ask(
                                        llm,
                                        llm::CHAT_SYSTEM_PROMPT,
                                        question,
                                        Arc::clone(&voice),
                                        audio_tx,
                                        events,
                                        cancel,
                                    ) {
                                        let _ = job.join();
                                    }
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
                                if let Some(job) = crate::agent::agent_loop::ask(
                                    llm,
                                    llm::CHAT_SYSTEM_PROMPT,
                                    question,
                                    Arc::clone(&voice),
                                    audio_tx,
                                    events,
                                    cancel,
                                ) {
                                    let _ = job.join();
                                }
                            }
                        }
                    }
                };
                // Ответ voice-ветки показываем в общем буфере: интерфейс
                // должен видеть диалог, даже если голосовая ветка будет
                // очищена при следующем пробуждении.
                if llm::is_current_request(req_id) {
                    mirror_voice_turns(&voice, &shared, from);
                }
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
        let job = crate::agent::agent_loop::ask(
            Arc::clone(&h.llm),
            llm::CHAT_SYSTEM_PROMPT,
            llm_prompt,
            Arc::clone(&voice),
            h.audio_tx.clone(),
            h.events.clone(),
            Arc::clone(&turn),
        );
        let shared = h.llm_history.clone();
        std::thread::spawn(move || {
            if let Some(job) = job {
                let _ = job.join();
            }
            if llm::is_current_request(req_id) && !turn.load(Ordering::Acquire) {
                mirror_voice_turns(&voice, &shared, from);
            }
        });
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
    pub fn command_start_window_length() {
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
    pub fn command_start_expires_only_without_speech() {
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
    pub fn barge_does_not_trigger_on_echo_alone() {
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
    pub fn barge_triggers_when_user_is_louder_than_echo() {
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
    pub fn barge_does_not_arm_during_short_ack() {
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
    pub fn barge_respects_floor_and_cooldown() {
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
    pub fn barge_disabled_is_always_silent() {
        let mut barge = BargeTracker::new(false);
        let now = Instant::now();
        let loud = vec![0.3f32; 1600];
        for i in 0..30 {
            assert!(!barge.on_playback_chunk(&loud, now + Duration::from_millis(i * 100), 0.018));
        }
        assert!(!barge.triggered);
    }

    #[test]
    pub fn verify_slice_cuts_barge_preroll_with_echo() {
        pub const RATE: usize = 16_000;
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
    pub fn quiet_start_floor_is_between_noise_and_speech() {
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
    pub fn agc_amplifies_quiet_and_leaves_loud() {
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
    pub fn steady_noise_does_not_trigger_speech() {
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
    pub fn quiet_room_keeps_user_threshold() {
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
    pub fn verdict_skips_stale_barge_replies_by_id() {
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
    pub fn verdict_timeout_is_fail_closed() {
        let (_tx, rx) = std::sync::mpsc::channel::<SpeakerReply>();
        // Воркер молчит — фраза не проходит, а не «пропущена фильтром».
        assert_eq!(
            wait_for_verdict(&rx, 1, Duration::from_millis(30)),
            Verdict::Unverified("фильтр не ответил вовремя")
        );
    }

    #[test]
    pub fn noise_floor_is_capped() {
        let ceiling = 0.072f32;
        let mut floor = 0.0f32;
        for _ in 0..500 {
            floor = update_noise_floor(floor, 0.5, ceiling);
        }
        assert!(floor <= ceiling);
    }

    #[test]
    pub fn screen_question_patterns_match_real_phrases() {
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
