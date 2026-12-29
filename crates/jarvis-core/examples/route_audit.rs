//! cargo run -p jarvis-core --example route_audit [-- --vectors | --answers | --voice]
//! Only --answers contacts the configured API, with fixed synthetic inputs and no tools.
use anyhow::{Result, ensure};
use jarvis_core::{
    core::{
        batch,
        pc_intent::{self, Intent},
        phrases,
    },
    desktop_intent,
    embeddings::Embeddings,
    engine,
    events::JarvisEvent,
    llm, paths, router,
    settings::Settings,
    text,
};
use std::{
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::Duration,
};

const CASES: &[(&str, &[&str])] = &[
    (
        "pause",
        &[
            "стоп-музыка",
            "Стоп, музыка!",
            "стоп музыку",
            "Джарвис, стоп — музыка",
            "Музыку пока останови",
            "Поставь на паузу этот трек",
            "музыку на паузу",
            "Останови воспроизведение",
            "Приостанови эту песню",
            "выруби музон",
            "можешь приостановить трек?",
            "Стоп‑музыка",
            "плеер, стоп",
            "Пожалуйста, поставь текущую композицию на паузу",
            "останови-ка мелодию",
            "stop the music",
            "Jarviz, приостанови текущий трек!",
            "Текущую песню, пожалуйста, выключи",
            "Отключи-ка воспроизведение",
            "Стоп — плеер",
            "Музыку, пожалуйста, на паузу!",
        ],
    ),
    (
        "play",
        &[
            "Сними с паузы этот трек",
            "Музыку обратно включи",
            "Пусть музыка играет дальше",
            "возобнови проигрывание",
            "Продолжи эту песню",
            "resume playback",
            "Этот трек сними с паузы",
            "Пожалуйста, возобнови музыку",
            "Продолжай мелодию",
        ],
    ),
    (
        "next",
        &[
            "Можно следующую композицию?",
            "Переключи на следующую песню",
            "Скипни этот трек",
            "пропусти эту песню",
            "следующая композиция",
            "Этот трек пропусти",
            "Включи следующую песню, пожалуйста",
        ],
    ),
    (
        "previous",
        &[
            "Верни прошлую песню",
            "Включи предыдущую композицию",
            "Переключи на трек назад",
            "Вернись к предыдущему треку",
        ],
    ),
    (
        "identify",
        &[
            "Как называется этот трек?",
            "Что за музыка сейчас звучит?",
            "Какая композиция сейчас играет?",
            "Скажи, что за песня играет?",
        ],
    ),
    (
        "clock",
        &[
            "Подскажи, сколько времени сейчас?",
            "Сколько на часах?",
            "Не подскажешь, который час?",
            "Скажи точное время, пожалуйста",
        ],
    ),
    (
        "date",
        &[
            "Какое число сегодня?",
            "Подскажи сегодняшнюю дату",
            "Какой сегодня день месяца?",
        ],
    ),
    (
        "battery",
        &[
            "Сколько ещё заряда осталось?",
            "Сколько процентов осталось на батарее?",
            "Какой сейчас заряд аккумулятора?",
        ],
    ),
    (
        "quiet",
        &["стоп", "помолчи, пожалуйста", "хватит говорить!"],
    ),
    (
        "alarm",
        &["Стоп мой будильник", "Останови уже этот будильник"],
    ),
    (
        "social",
        &[
            "Джарвис, привет!",
            "Спасибо тебе!",
            "Как тебя зовут?",
            "Привет, как дела?",
            "Пока, Джарвис!",
            "Большое спасибо!",
        ],
    ),
    (
        "chat",
        &[
            "Почему музыка помогает уснуть?",
            "Объясни, что значит стоп-музыка",
            "Как ты определяешь, какая песня играет?",
            "Почему звук пропадает, пока идёт звонок?",
            "Привет, чем отличается лёд от снега?",
            "Переведи на французский: спасибо",
            "Какая столица у Исландии?",
            "Сколько будет семнадцать умножить на шесть?",
            "Что значит «выключи музыку»?",
            "Как остановить музыку на чужом телефоне?",
            "Если я скажу стоп музыка, что произойдёт?",
            "Почему у Луны есть фазы?",
        ],
    ),
    (
        "chat",
        &[
            "Не выключай музыку",
            "Музыку не останавливай",
            "Не надо переключать песню",
            "Не включай музыку!",
            "Не ставь этот трек на паузу",
            "Я не просил останавливать музыку",
        ],
    ),
    (
        "pass",
        &[
            "останови таймер на кухне",
            "стоп запись экрана",
            "Выключи свет в беседке",
            "Придумай название для маяка",
            "Найди песню про паузу",
            "Удали песню из плейлиста",
            "Выключи музыку через полчаса",
            "отправь Антону сообщение стоп музыка",
            "включи музыку в другой комнате",
            "Останови музыку в Firefox",
            "Стоп-кран в поезде",
            "включи песню Стоп",
            "Сколько времени в Канаде?",
            "Покажи прогноз на выходные",
            "Свари мне суп из облаков",
            "жмыхофазный бублик",
            "Выключи музыку или убавь громкость",
            "Поставь на паузу видеоурок",
            "Если музыка мешает, останови её",
            "Поставь трек на паузу через 10 минут",
            "не надо, стоп музыка",
            "Переведи «стоп-музыка» на английский",
            "Как снять трек с паузы?",
            "Я сказал стоп музыка",
            "Выруби музыку в спальне",
            "Включи трек Пауза",
            "Трек на паузе?",
            "Стоп машина",
            "Сколько времени прошло?",
            "Никогда не говори пока",
            "Мне сказали спасибо",
            "Останови музыку и видео одновременно",
        ],
    ),
];

// Exercise the real desktop event path without a UI consumer or an audio device.
fn dispatch(raw: &str, expected: &str) -> Result<String> {
    let (tx, rx) = mpsc::channel();
    let (audio, _silent) = mpsc::channel();
    ensure!(
        batch::dispatch(
            raw,
            Arc::new(llm::SharedLlmState::new()),
            Default::default(),
            audio,
            tx,
            Default::default()
        )
        .is_some(),
        "not dispatched"
    );
    for _ in 0..12 {
        match rx.recv_timeout(Duration::from_secs(4))? {
            JarvisEvent::UiAction { action, .. } => {
                let target = if expected == "identify" {
                    expected.to_string()
                } else {
                    format!("player_{expected}")
                };
                ensure!(action == target, "wrong transport: {action}");
                while let Ok(event) = rx.recv_timeout(Duration::from_secs(4)) {
                    ensure!(
                        !matches!(
                            event,
                            JarvisEvent::UiAction { .. } | JarvisEvent::Error { .. }
                        ),
                        "duplicate action or error"
                    );
                }
                ensure!(
                    matches!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected)),
                    "dispatch did not finish"
                );
                return Ok(action);
            }
            JarvisEvent::LlmDone { text } | JarvisEvent::Reply { text } => {
                ensure!(
                    !text.is_empty()
                        && match expected {
                            "clock" => text.contains("Сейчас"),
                            "date" => text == text::today_russian(),
                            "battery" => text.contains("батареи"),
                            _ => false,
                        },
                    "unexpected response: {text}"
                );
                return Ok(text);
            }
            JarvisEvent::Error { message } => anyhow::bail!("{message}"),
            _ => {}
        }
    }
    anyhow::bail!("no result")
}

fn answers() -> Result<()> {
    let settings = Settings::load(&paths::app_data_dir().join("settings.toml"))?;
    ensure!(settings.llm_backend == "api", "select an API backend first");
    settings.apply();
    let (tx, _rx) = mpsc::channel();
    let mut engine = llm::LlmEngine::load(&paths::models_dir(), &tx)?;
    let params = llm::config::GenerationParams {
        temperature: 0.1,
        max_tokens: 160,
        ..Default::default()
    };
    let mut failures = 0;
    for (q, required) in [
        ("Какая столица у Исландии?", "рейкьявик"),
        (
            "Сколько будет семнадцать умножить на шесть? Ответь цифрами.",
            "102",
        ),
        (
            "Переведи слово спасибо на французский. Напиши латиницей.",
            "merci",
        ),
        ("Привет, сколько минут в двух часах? Ответь цифрами.", "120"),
        ("Свари мне суп из облаков", ""),
        ("Не выключай музыку", ""),
        ("стоп-музыка", "music_control"),
    ] {
        let answer = engine.generate_streaming_with_params(
            llm::CHAT_SYSTEM_PROMPT,
            &[],
            q,
            Some(params.clone()),
            &AtomicBool::new(false),
            |_| {},
            |_| {},
        )?;
        println!("LLM only | {q} => {answer}");
        let lower = answer.to_lowercase();
        if required == "music_control" {
            let tool = answer
                .trim()
                .strip_prefix("<tool>")
                .and_then(|s| s.strip_suffix("</tool>"))
                .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
            if !tool.is_some_and(|t| {
                t["name"] == required
                    && matches!(t["args"]["action"].as_str(), Some("pause" | "stop"))
            }) {
                failures += 1;
            }
            continue;
        }
        if lower.trim().is_empty()
            || !lower.contains(required)
            || [
                "<tool",
                "run_command",
                "music_control",
                "готово",
                "выполнено",
                "сварил суп",
                "выключил музыку",
            ]
            .iter()
            .any(|s| lower.contains(s))
        {
            failures += 1;
        }
    }
    ensure!(failures == 0, "{failures} wrong answers");
    Ok(())
}
fn profile_check() -> Result<()> {
    let mut settings = Settings {
        user_name: "  Павел  ".into(),
        ..Settings::default()
    };
    for (question, expected) in [
        ("Как меня зовут?", "Тебя зовут Павел."),
        ("Джарвис, а как зовут меня?", "Тебя зовут Павел."),
        ("Ты помнишь, как меня зовут?", "Тебя зовут Павел."),
        ("Какое моё имя?", "Тебя зовут Павел."),
        ("Как зовут твоего владельца?", "Мой владелец — Павел."),
        ("Кто твой хозяин?", "Мой владелец — Павел."),
        ("Джервис, как тебя зовут?", "Меня зовут Джарвис."),
        ("Как твоё имя?", "Меня зовут Джарвис."),
        (
            "Как зовут меня и тебя?",
            "Тебя зовут Павел. Меня зовут Джарвис.",
        ),
    ] {
        ensure!(
            profile_answer(question, &settings)?.as_deref() == Some(expected),
            "wrong profile reply: {question}"
        );
    }
    for other in [
        "Переведи: как меня зовут?",
        "Как зовут владельца машины?",
        "Как зовут моего друга?",
        "Не говори, как меня зовут",
        "Как меня зовут и включи музыку",
    ] {
        ensure!(
            profile_answer(other, &settings)?.is_none(),
            "false match: {other}"
        );
    }
    settings.user_name.clear();
    ensure!(
        profile_answer("Как меня зовут?", &settings)?
            .is_some_and(|s| s.contains("Ваше имя") && !s.contains("Джарвис"))
    );
    settings.assistant_name = "Атлас".into();
    ensure!(profile_answer("Атлас, кто ты?", &settings)?.is_some_and(|s| s.contains("Атлас")));
    settings.assistant_name.clear();
    ensure!(
        profile_answer("Как тебя зовут?", &settings)?.as_deref() == Some("Меня зовут Джарвис.")
    );
    println!("profile: 17 checks passed");
    Ok(())
}
fn profile_answer(question: &str, settings: &Settings) -> Result<Option<String>> {
    let (audio, spoken) = mpsc::channel();
    let (events, displayed) = mpsc::channel();
    let profile = std::sync::RwLock::new(settings.clone());
    if !engine::answer_profile_question(question, &profile, &audio, &events) {
        ensure!(spoken.try_recv().is_err() && displayed.try_recv().is_err());
        return Ok(None);
    }
    let JarvisEvent::LlmDone { text } = displayed.try_recv()? else {
        anyhow::bail!("missing profile card")
    };
    ensure!(
        matches!(spoken.try_recv()?, jarvis_core::tts::AudioMessage::SynthesizeAndPlay(s) if s == text),
        "voice/card mismatch"
    );
    Ok(Some(text))
}
fn voice() -> Result<()> {
    use jarvis_core::{
        asr::audiocpp::{GigaAmAsr, Head},
        tts::SpeechEngine,
        tts_gigaedge::GigaEdgeEngine,
    };
    let path = paths::models_dir().join("gigaam/gigaam-v4-rnnt-f16.gguf");
    let asr = GigaAmAsr::load(&path, "cpu", 4)?;
    let tts = GigaEdgeEngine::load("jarvis")?;
    let mut failures = 0;
    for (phrase, expected) in [
        ("Как меня зовут?", "Тебя зовут Павел."),
        ("Как тебя зовут?", "Меня зовут Джарвис."),
        (
            "Джарвис, как зовут твоего владельца?",
            "Мой владелец — Павел.",
        ),
        ("Стоп, музыка!", "pause"),
        ("Джарвис, останови воспроизведение.", "pause"),
        ("Сними с паузы этот трек.", "play"),
        ("Пропусти эту песню.", "next"),
        ("Не выключай музыку!", "none"),
        ("Сколько на часах?", "clock"),
    ] {
        let mut samples = Vec::new();
        tts.speak_streaming(phrase, 1.0, &AtomicBool::new(false), &mut |chunk, _| {
            samples.extend_from_slice(&chunk)
        })?;
        let pcm = jarvis_core::resample::resample_buffer(&samples, 24000, 16000);
        ensure!(
            !pcm.is_empty() && pcm.iter().all(|s| s.is_finite()),
            "invalid audio"
        );
        for head in [Head::E2e, Head::Raw] {
            let raw = asr.transcribe(&pcm, head)?;
            let s = text::prompt_for_llm(&raw);
            let intent = pc_intent::parse(&s);
            let ok = !s.is_empty()
                && phrases::clauses(&s).len() == 1
                && match intent {
                    Some(Intent::Player(a)) if a == expected => dispatch(&raw, expected).is_ok(),
                    Some(Intent::Clock) if expected == "clock" => dispatch(&raw, expected).is_ok(),
                    None if expected == "none" => {
                        s.split_whitespace()
                            .any(|w| w.eq_ignore_ascii_case("не") || w == "Не")
                            && !phrases::quiet(&s)
                    }
                    None => {
                        profile_answer(
                            &raw,
                            &Settings {
                                user_name: "Павел".into(),
                                ..Settings::default()
                            },
                        )?
                        .as_deref()
                            == Some(expected)
                    }
                    _ => false,
                };
            println!("{phrase} -> {raw:?} -> {intent:?} ok={ok}");
            failures += usize::from(!ok);
        }
    }
    ensure!(failures == 0, "{failures} voice errors");
    Ok(())
}
fn catalog(model: Embeddings) -> Result<()> {
    use jarvis_core::commands::{Command, CommandsConfig, run_command_from};
    let mut cfg = CommandsConfig::default();
    for (name, trigger) in [
        ("Калькулятор", "считалка"),
        ("Календарь", "ежедневник"),
        ("Браузер", "обозреватель"),
    ] {
        cfg.commands.push(Command {
            name: name.to_owned(),
            trigger_words: vec![trigger.to_owned()],
            action_type: "app".into(),
            action_value: String::new(),
            action_fallback: None,
            enabled: true,
        });
    }
    let docs = cfg
        .commands
        .iter()
        .map(|c| model.embed_document(&format!("{}: {}", c.name, c.trigger_words.join(", "))))
        .collect::<Result<Vec<_>>>()?;
    let mut probes = Vec::new();
    for target in [
        "калькулятор",
        "календарь",
        "браузер",
        "программу для подсчётов",
        "жмыхофазный бублик",
        "музыку",
        "календарь или браузер",
        "считалка или ежедневник",
        "не считалка",
    ] {
        let q = model.embed_query("Найди приложение по названию или описанию", target)?;
        let scores = docs
            .iter()
            .map(|v| q.iter().zip(v).map(|(x, y)| x * y).sum::<f32>())
            .collect::<Vec<_>>();
        probes.push((target, scores));
    }
    drop(model);
    for (target, scores) in probes {
        let hit = cfg.find_action_command(&format!("открой {target}"));
        println!(
            "app retrieval | {target} {scores:.3?} => {:?}",
            hit.as_ref().map(|c| &c.name)
        );
        if matches!(
            target,
            "жмыхофазный бублик"
                | "музыку"
                | "календарь или браузер"
                | "считалка или ежедневник"
                | "не считалка"
        ) {
            ensure!(hit.is_none(), "false launch: {target}");
        }
        if matches!(target, "калькулятор" | "календарь" | "браузер") {
            ensure!(hit.is_some(), "missed exact name: {target}");
        }
        if let Some(cmd) = hit {
            ensure!(
                cmd.name.to_lowercase() == target
                    || (target == "программу для подсчётов" && cmd.name == "Калькулятор"),
                "wrong app: {target}"
            );
        }
    }
    let (tx, rx) = mpsc::channel();
    let out = run_command_from(&cfg, "stop_music", &Default::default(), &tx);
    ensure!(
        !out.ok && out.speech.contains("не найдена") && rx.try_recv().is_err(),
        "invented command accepted"
    );
    println!("unknown tool | {}", out.speech);
    Ok(())
}
fn main() -> Result<()> {
    if std::env::args().any(|a| a == "--answers") {
        return answers();
    }
    profile_check()?;
    desktop_intent::enable();
    let mut aliases = 0;
    for (_, entries) in pc_intent::GROUPS {
        for &(names, intent) in *entries {
            for alias in names.split('|') {
                ensure!(
                    pc_intent::parse(alias) == Some(intent)
                        && pc_intent::parse(&format!("Джарвис, {alias}, пожалуйста!"))
                            == Some(intent),
                    "alias regression: {alias}"
                );
                aliases += 1;
            }
        }
    }
    println!("aliases={aliases} (plain + polite)");
    if std::env::args().any(|a| a == "--voice") {
        return voice();
    }
    for input in [
        "открой браузер и замолчи",
        "поставь музыку на паузу и сделай тише",
    ] {
        ensure!(phrases::clauses(input).len() == 2, "not split: {input}");
    }
    for (q, n) in [("Сколько будет 17*6", "102"), ("15% от 2400", "360")] {
        ensure!(
            jarvis_core::calc::math_answer(q).is_some_and(|a| a.speech.contains(n)),
            "math: {q}"
        );
    }
    let model = std::env::args()
        .any(|a| a == "--vectors")
        .then(|| Embeddings::load(paths::models_dir().join("giga-embeddings")))
        .transpose()?;
    let mut vectors = Vec::new();
    if let Some(m) = &model {
        for (label, doc) in [
            ("pause", "Приостановить воспроизведение музыки"),
            ("play", "Включить или продолжить воспроизведение музыки"),
            ("next", "Переключиться на следующую песню"),
            ("previous", "Вернуться к предыдущей песне"),
            ("identify", "Узнать название звучащей песни"),
            ("quiet", "Остановить речь голосового помощника"),
            ("alarm", "Отключить звонящий будильник"),
            ("clock", "Узнать текущее время"),
            ("date", "Узнать сегодняшнюю дату"),
            ("battery", "Проверить заряд аккумулятора"),
        ] {
            vectors.push((label, m.embed_document(doc)?));
        }
    }
    let (mut total, mut failed, mut hits, mut ranked) = (0, 0, 0, 0);
    for &(expected, phrases) in CASES {
        for &raw in phrases {
            total += 1;
            let s = text::prompt_for_llm(raw);
            let parts = phrases::clauses(&s);
            let native = pc_intent::parse(&s);
            let mut detail = String::new();
            let actual = if parts.len() != 1 {
                "compound"
            } else if phrases::quiet(&s) {
                "quiet"
            } else if phrases::alarm_stop(&s) {
                "alarm"
            } else if let Some(i) = native {
                match i {
                    Intent::Player(action) => action,
                    Intent::Clock => "clock",
                    Intent::Date => "date",
                    Intent::Battery => "battery",
                    _ => "other-native",
                }
            } else if let Some(reply) = profile_answer(raw, &Settings::default())?
                .or_else(|| engine::match_quick_social_response(raw, "Джарвис"))
            {
                detail = reply;
                "social"
            } else {
                match router::classify(&text::clean_prompt_text(&s)) {
                    router::Intent::Action => "action",
                    router::Intent::Chat => "chat",
                }
            };
            let mut ok =
                actual == expected || (expected == "pass" && matches!(actual, "chat" | "action"));
            if ok
                && matches!(
                    native,
                    Some(Intent::Player(_) | Intent::Clock | Intent::Date | Intent::Battery)
                )
            {
                match dispatch(raw, expected) {
                    Ok(event) => detail = event,
                    Err(e) => {
                        ok = false;
                        detail = e.to_string();
                    }
                }
            }
            if let Some(m) = &model {
                let q = m.embed_query(
                    "Выбери намерение пользователя",
                    if s.is_empty() { raw } else { &s },
                )?;
                let mut scores: Vec<_> = vectors
                    .iter()
                    .map(|(label, v)| (*label, q.iter().zip(v).map(|(a, b)| a * b).sum::<f32>()))
                    .collect();
                scores.sort_by(|a, b| b.1.total_cmp(&a.1));
                let [(first, score), (second, next), ..] = scores.as_slice() else {
                    anyhow::bail!("empty prototypes")
                };
                if vectors.iter().any(|(label, _)| *label == expected) {
                    ranked += 1;
                    hits += usize::from(*first == expected);
                }
                detail.push_str(&format!(" | {first}:{score:.3} {second}:{next:.3}"));
            }
            if !ok {
                failed += 1;
            }
            println!(
                "{} | {raw} | {expected} -> {actual} | {detail}",
                if ok { "OK" } else { "FAIL" }
            );
        }
    }
    if let Some(model) = model {
        catalog(model)?;
    }
    println!("cases={total} failed={failed} vector_top1={hits}/{ranked}");
    ensure!(failed == 0, "routing mismatches");
    Ok(())
}
