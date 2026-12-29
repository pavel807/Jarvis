//! jarvis-core: движок голосового ассистента (wake word, STT, TTS, LLM, команды).
//!
//! Группы модулей:
//! - [`asr`], [`voice`], [`audio`] — голосовой контур: распознавание речи,
//!   wake-слово, синтез и воспроизведение звука;
//! - [`llm`], [`agent`] — модель и контракты агента;
//! - [`core`], [`store`], [`io`] — логика, данные и локальное состояние;
//! - [`tools`], [`platform`] — инструменты и платформенный слой;
//! - [`net`] — внешние интеграции;
//! - `workflow` — агентный цикл, пакетные команды и движок ассистента.
//!
//! Плоские реэкспорты ниже сохраняют исторические пути вида
//! `jarvis_core::commands`; новый код может обращаться к модулям по группам
//! (`jarvis_core::store::commands`).

// Группы модулей по фичам.
pub mod agent;
pub mod asr;
pub mod audio;
pub mod core;
mod foundation;
mod workflow;
pub use agent::desktop_intent;
pub mod dive;
pub mod embeddings;
pub(crate) use foundation::latency;
#[cfg(not(target_os = "ios"))]
pub use workflow::engine;
pub mod io;
pub mod llm;
pub mod net;
pub mod paths;
pub mod platform;
pub mod store;
pub mod tools;
pub use asr::voice;

// Плоский публичный фасад для совместимости с прежними путями.
pub use agent::{agent_loop, auto};
#[cfg(audiocpp_linked)]
pub use asr::audiocpp_ffi;
pub use asr::{audiocpp, audiocpp_log, gguf_convert, stream_worker, stt};
#[cfg(not(target_os = "ios"))]
pub use audio::speaker;
pub use audio::{resample, speech, tts, tts_engine, tts_gigaedge, tts_normalizer, tts_state};
pub use core::{
    channel, choice, contact_cache, contacts, facts, learned, memory, message_request, router, text,
};
pub use io::{
    prompt_budget, provision, request, request_types, schedule, settings, shell, site_cache, tasks,
    timers,
};
#[cfg(not(target_os = "ios"))]
pub use net::plugins;
pub use net::{
    applescript, logging, mcp, messaging, net_guard, observe, permissions, telegram, telegram_api,
    telegram_channels, weather, web,
};
pub use store::{calc, commands, db, events, jokes, open_actions, topic};
pub use tools::{tool_call, tool_guard};
#[cfg(target_os = "ios")]
pub use voice::mobile;
pub use voice::{mic_access, model_fetch, wake_train};
#[cfg(not(target_os = "ios"))]
pub use voice::{wake, wake_ctc, wake_worker};

/// Тюнинг рантайма до первой тензорной операции. burn на сотнях мелких
/// операций энкодера/фронтенда теряет до 20× на оверхеде rayon-пула из
/// многих потоков (замер: 12 потоков — 1956 мс на окно 1.2 с, 4 — 58 мс,
/// 1 — 99 мс). Cap задевает только элементные операции: matmul считает
/// через собственный трединг matrixmultiply и не меняется.
pub fn init_tuning() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let threads = cores.clamp(1, 4).to_string();
        // RAYON_NUM_THREADS читается rayon'ом при создании глобального пула —
        // до первого par_iter.
        // SAFETY: set_var небезопасен в edition 2024 (гонка с чтением
        // окружения из других потоков). Вызывается до старта рабочих
        // потоков, и других записей окружения в процессе нет — гонок нет.
        unsafe { std::env::set_var("RAYON_NUM_THREADS", threads) };
    });
}

/// Версия библиотеки audio.cpp: (ABI, версия сборки).
///
/// None — библиотека не подключена (сборка без TTS: AUDIOCPP_SKIP_LINK=1
/// или платформа без готового ассета). Используется в проверке совместимости
/// и в диагностике: какая библиотека реально лежит рядом с бинарником.
pub fn audiocpp_version() -> Option<(u32, String)> {
    #[cfg(audiocpp_linked)]
    {
        use std::ffi::CStr;
        // SAFETY: обе функции не принимают указателей и не имеют побочных
        // эффектов.
        let abi = unsafe { asr::audiocpp_ffi::audiocpp_abi_version() };
        // SAFETY: audiocpp_build_version возвращает статическую строку
        // сборки либо null — null проверяется ниже.
        let build = unsafe {
            let ptr = asr::audiocpp_ffi::audiocpp_build_version();
            if ptr.is_null() {
                String::new()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        };
        Some((abi, build))
    }
    #[cfg(not(audiocpp_linked))]
    None
}

/// Текущее время в RFC3339 без внешних зависимостей: дата из `date +%F`,
/// время посекундно из системного вызова — точности снимка достаточно.
fn time_now_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = secs / 86400;
    // Гражданская дата (алгоритм Ховарда Хиннанта): без chrono.
    let z = (days + 719_468) as i64;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    let rem = secs % 86400;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Стартовый прогрев «знания о системе»: сканирование установленных
/// приложений в базу (память + JSON на диске) и компиляция плагинов в
/// фоне. Вызывается один раз при запуске ассистента — модель получает
/// готовый каталог мгновенно, а не после первого обхода каталогов.
pub fn warm_startup() {
    std::thread::spawn(|| {
        // База приложений: список в памяти уже прогрет ленивым кэшем
        // платформенного слоя, на диск пишем снимок для наблюдаемости.
        let apps = platform::app_db_entries();
        let file = io::paths::app_data_dir().join("app_db.json");
        // Каталог может не существовать при первом запуске: модельные
        // загрузки создают его позже и параллельно — не полагаемся на них.
        if let Some(parent) = file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let db = serde_json::json!({
            "обновлено": time_now_rfc3339(),
            "приложений": apps.len(),
            "приложения": apps.iter().map(|(name, exec, id)| serde_json::json!({
                "имя": name, "бинарь": exec, "id": id,
            })).collect::<Vec<_>>(),
        });
        match serde_json::to_string_pretty(&db)
            .ok()
            .and_then(|s| std::fs::write(&file, s).ok())
        {
            Some(()) => println!(
                "📚 База приложений: {} записей — {}",
                apps.len(),
                file.display()
            ),
            None => eprintln!("⚠️ Не записал базу приложений в {}", file.display()),
        }
    });
    // Плагины на Spark: скан каталогов, компиляция с кэшем — в своём потоке.
    // iOS: плагинов нет (см. mod net::plugins).
    #[cfg(not(target_os = "ios"))]
    net::plugins::warm();
}

/// Тесты, которые мутируют глобальное окружение (`JARVIS_HOME`), обязаны
/// держать этот мьютекс: параллельный тест, читающий пути, иначе поймает
/// чужую временную папку (реальный случай — schedule против tasks).
#[cfg(test)]
pub(crate) mod test_support {
    pub(crate) static FS_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
}
