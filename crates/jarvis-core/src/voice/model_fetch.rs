//! Загрузка моделей, у которых нет внешнего источника (HF/Mirai).
//!
//! Qwen3.5-0.8B (бэкенд burn) и GigaAM-v4 (распознавание) лежат
//! в отдельном релизе GitHub — по умолчанию `pavel807/jarvis-models`, тег
//! `models-v1`. Базовый URL можно переопределить переменной окружения
//! `JARVIS_MODELS_BASE_URL`.
//!
//! Архивы — обычные `tar.gz`, распаковываются в каталог `models/`, поэтому
//! внутри должны лежать пути относительно него (`qwen3.5-0.8b/…`).
//! ZONOS3 качается напрямую из Hugging Face (см. `zonos3.rs`/`model_fetch`
//! ниже по файлу).

use anyhow::{Context, Result, bail};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Запрос пользователя отменить текущую загрузку моделей.
///
/// Флаг проверяется потоковым загрузчиком по мере роста файла — отмена
/// срабатывает внутри одного файла (архивы/веса по 460+ МБ), а не только
/// между файлами. Сбрасывается при старте новой загрузки.
pub static DOWNLOAD_CANCEL: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Отменить текущую загрузку моделей: частичные файлы удаляются.
pub fn cancel_downloads() {
    DOWNLOAD_CANCEL.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Идёт ли отмена (для вызывающих потоков — чтобы отличить отмену от ошибки).
pub fn downloads_cancelled() -> bool {
    DOWNLOAD_CANCEL.load(std::sync::atomic::Ordering::SeqCst)
}

fn ensure_not_cancelled() -> Result<()> {
    if downloads_cancelled() {
        bail!("Загрузка отменена");
    }
    Ok(())
}

const DEFAULT_BASE_URL: &str =
    "https://github.com/pavel807/jarvis-models/releases/download/models-v1";

/// Базовый URL релиза с моделями (без имени ассета).
pub fn base_url() -> String {
    std::env::var("JARVIS_MODELS_BASE_URL").unwrap_or_else(|_| DEFAULT_BASE_URL.to_string())
}

/// Гарантирует наличие файлов Qwen3.5-0.8B в `dir` (config, tokenizer, веса),
/// иначе качает `qwen3.5-0.8b.tar.gz` из релиза.
pub fn ensure_qwen35(dir: &Path) -> Result<()> {
    let mut noop = |_pct: u8| {};
    ensure_qwen35_with_progress(dir, &mut noop)
}

/// То же, что [`ensure_qwen35`], но с отчётом о прогрессе (0..100).
pub fn ensure_qwen35_with_progress(dir: &Path, progress: &mut dyn FnMut(u8)) -> Result<()> {
    if qwen35_ready(dir) {
        progress(100);
        return Ok(());
    }
    ensure_archive("qwen3.5-0.8b.tar.gz", progress)?;
    if qwen35_ready(dir) {
        Ok(())
    } else {
        bail!(
            "После загрузки Qwen3.5 в {:?} не хватает файлов модели",
            dir
        )
    }
}

/// Имя архива модели в релизе jarvis-models: `qwen3.5-0.8b.tar.gz`.
///
/// У каждой модели каталога свой архив; в релизе выложен не весь набор —
/// и приложение говорит об этом прямо, вместо тихой ошибки загрузки.
pub fn burn_archive(name: &str) -> String {
    format!("{name}.tar.gz")
}

/// Гарантирует наличие модели в `dir` (каталог модели в models/).
pub fn ensure_burn_model_with_progress(
    dir: &Path,
    name: &str,
    progress: &mut dyn FnMut(u8),
) -> Result<()> {
    if qwen35_ready(dir) {
        progress(100);
        return Ok(());
    }
    let asset = burn_archive(name);
    ensure_archive(&asset, progress)?;
    if qwen35_ready(dir) {
        Ok(())
    } else {
        bail!("После загрузки {name} в {:?} не хватает файлов модели", dir)
    }
}

/// Репозиторий GigaAM-v4 RNN-T на HuggingFace (MIT).
const GIGAAM_OWNER: &str = "ai-sage";
const GIGAAM_REPO: &str = "GigaAM-v4";

/// Готовый пакет GigaAM-v4 для audio.cpp на HuggingFace: собран
/// официальным конвертером audio.cpp (та же схема: энкодер F16, головы F32,
/// обе головы и токенизаторы внутри одного GGUF).
const GIGAAM_GGUF_OWNER: &str = "amx-community";
const GIGAAM_GGUF_REPO: &str = "GigaAM-v4-GGUF";
const GIGAAM_GGUF_FILE: &str = "gigaam-v4-rnnt-f16.gguf";

/// Файлы модели GigaAM-v4: веса, конфиг и два SentencePiece-токенизатора.
const GIGAAM_FILES: [&str; 4] = [
    "model.safetensors",
    "config.json",
    "raw_tokenizer.model",
    "e2e_tokenizer.model",
];

/// Готовый пакет GigaAM-v4 для audio.cpp: GGUF с двумя RNN-T-головыми.
///
/// Спека модели gigaam_asr (из сборки audio.cpp) — нужна конвертеру,
/// который собирает GGUF.
const CONVERTER_SPEC: &str = include_str!("../../assets/gigaam_asr_spec.json");

/// Гарантирует наличие модели GigaAM-v4 в models/gigaam/.
///
/// Нужна готовая модель: пакет GGUF (его ест audio.cpp) — если его нет,
/// скачивается снапшот с HuggingFace (ai-sage/GigaAM-v4, MIT) и
/// конвертируется официальным конвертером audio.cpp в GGUF.
pub fn ensure_gigaam() -> Result<()> {
    let mut noop = |_pct: u8| {};
    ensure_gigaam_with_progress(&mut noop)
}

/// Как ensure_gigaam, но с отчётом о прогрессе (0..=100).
pub fn ensure_gigaam_with_progress(progress: &mut dyn FnMut(u8)) -> Result<()> {
    let dir = crate::io::paths::models_dir().join("gigaam");
    std::fs::create_dir_all(&dir).with_context(|| format!("не создать {}", dir.display()))?;
    let gguf = dir.join(crate::asr::audiocpp::GGUF_NAME);
    if gguf_looks_like_model(&gguf) {
        progress(100);
        return Ok(());
    }
    DOWNLOAD_CANCEL.store(false, std::sync::atomic::Ordering::SeqCst);
    progress(0);
    // Хвосты прерванной загрузки: место занимают и путают проверку.
    cleanup_partials(&dir);
    // 1. Готовый GGUF из нашего релиза моделей: один файл, одинаково
    //    работает на всех платформах. На Windows конвертера audio.cpp нет,
    //    поэтому без этого шага модель там не появлялась.
    if download_release_gigaam(&gguf, progress) {
        return Ok(());
    }
    // 2. Готовый пакет с HuggingFace: качать нечего конвертировать, движок
    //    ест его как есть.
    let mut gguf_progress = |pct: u8| {
        progress((5 + (pct.min(99) as usize) * 65 / 100) as u8);
    };
    match hf_file(
        GIGAAM_GGUF_OWNER,
        GIGAAM_GGUF_REPO,
        GIGAAM_GGUF_FILE,
        &gguf,
        &mut gguf_progress,
    ) {
        Ok(()) => {
            progress(100);
            return Ok(());
        }
        Err(e) => {
            // Сеть или репозиторий недоступны — падаем на локальную сборку
            // из снапшота (медленнее, но работает без сети после загрузки).
            crate::net::logging::warn(format!(
                "Готовый пакет GigaAM-v4 с HuggingFace не скачался ({e:#}) — собираю локально"
            ));
            let _ = std::fs::remove_file(&gguf);
        }
    }
    // 2. Снапшот с HuggingFace — источник для локальной конвертации.
    let total = GIGAAM_FILES.len();
    for (i, filename) in GIGAAM_FILES.iter().enumerate() {
        ensure_not_cancelled()?;
        let dest = dir.join(filename);
        let base = i * 70 / total;
        let share = 70 / total;
        let mut file_progress = |pct: u8| {
            progress((base + (pct.min(99) as usize) * share / 100) as u8);
        };
        if !dest.exists() {
            hf_file(
                GIGAAM_OWNER,
                GIGAAM_REPO,
                filename,
                &dest,
                &mut file_progress,
            )
            .with_context(|| format!("не удалось скачать {filename} с HuggingFace"))?;
        }
        progress(((i + 1) * 70 / total) as u8);
    }
    // 3. Конвертация в GGUF: audio.cpp ест только его.
    progress(75);
    convert_gigaam_to_gguf(&dir, &gguf)?;
    if gigaam_ready() {
        progress(100);
        Ok(())
    } else {
        bail!("После конвертации GigaAM в {:?} нет файла модели", dir)
    }
}

/// Готовый GGUF GigaAM-v4 в нашем релизе моделей.
///
/// Файл один и одинаковый для всех платформ: на Windows конвертера
/// audio.cpp (audiocpp_gguf) нет, и без готового пакета модель там
/// не появлялась вовсе.
const GIGAAM_GGUF_ASSET: &str = "gigaam-v4-rnnt-f16.gguf";

/// Похож ли файл на модель: GGUF GigaAM-v4 — около 490 МБ.
fn gguf_looks_like_model(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.len() > 100 * 1_048_576)
        .unwrap_or(false)
}

/// Скачать готовый GGUF из нашего релиза моделей. true — файл на месте.
fn download_release_gigaam(gguf: &Path, progress: &mut dyn FnMut(u8)) -> bool {
    let url = format!("{}/{}", base_url(), GIGAAM_GGUF_ASSET);
    let mut pct = |p: u8| progress(((p.min(99) as usize) * 60 / 100) as u8);
    match download(&url, gguf, 0, &mut pct) {
        Ok(()) if gguf_looks_like_model(gguf) => {
            progress(100);
            true
        }
        Ok(()) => {
            let _ = std::fs::remove_file(gguf);
            false
        }
        Err(e) => {
            crate::net::logging::warn(format!(
                "GigaAM-v4 из релиза моделей не скачался ({e:#}) — пробую другие источники"
            ));
            let _ = std::fs::remove_file(gguf);
            false
        }
    }
}

/// Убрать хвосты прерванных загрузки (.part-файлы).
fn cleanup_partials(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if name.contains(".part") {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Готова ли модель GigaAM-v4: пакет GGUF на месте.
pub fn gigaam_ready() -> bool {
    gguf_looks_like_model(&crate::asr::audiocpp::gguf_path(
        &crate::io::paths::models_dir(),
    ))
}

/// Размер файлов GigaAM, если модель на месте; иначе None.
pub fn gigaam_status() -> Option<u64> {
    let dir = crate::io::paths::models_dir().join("gigaam");
    gigaam_ready().then(|| dir_size(&dir))
}

/// Конвертировать снапшот GigaAM-v4 в GGUF: перекладка тензоров делается
/// на Rust (без python), сборку пакета — бинарник audiocpp_gguf.
fn convert_gigaam_to_gguf(dir: &Path, gguf: &Path) -> Result<()> {
    let converter = find_gguf_converter()?;
    crate::asr::gguf_convert::convert_v4_to_gguf(dir, gguf, &converter, CONVERTER_SPEC)
        .context("Не сконвертировать GigaAM-v4 в GGUF")
}

/// Спека модели GigaAM для конвертера: она меняется вместе с версией
/// audio.cpp, поэтому GGUF, собранный под старую спеку, новый движок
/// не принимает.
pub fn gigaam_converter_spec() -> &'static str {
    CONVERTER_SPEC
}

/// Найти бинарник audiocpp_gguf: он умеет собирать GGUF из safetensors.
pub fn find_gguf_converter() -> Result<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    candidates.push(crate::io::paths::models_dir().join("audiocpp/audiocpp_gguf"));
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("audiocpp_gguf"));
        candidates.push(dir.join("../audiocpp/audiocpp_gguf"));
    }
    // Каталог репозитория (dev-сборка): models/audiocpp/audiocpp_gguf.
    candidates
        .push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/audiocpp/audiocpp_gguf"));
    for cand in candidates {
        if cand.exists() {
            return Ok(cand);
        }
    }
    bail!(
        "Найти audiocpp_gguf не удалось: положите бинарник в models/audiocpp/ (он входит в сборку audio.cpp)"
    )
}

/// Размер файлов Qwen3.5 в `dir`, если модель на месте; иначе `None`.
pub fn qwen35_status(dir: &Path) -> Option<u64> {
    qwen35_ready(dir).then(|| dir_size(dir))
}

/// Удаляет каталог модели (для повторной загрузки).
pub fn qwen35_remove(dir: &Path) -> Result<()> {
    if dir.exists() {
        std::fs::remove_dir_all(dir)
            .with_context(|| format!("Не удалось удалить {}", dir.display()))?;
    }
    Ok(())
}

pub fn qwen35_ready(dir: &Path) -> bool {
    if ["config.json", "tokenizer.json"].iter().any(|f| {
        !dir.join(f)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
    }) {
        return false;
    }
    has_safetensors(dir)
}

fn has_safetensors(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        let name = e.file_name();
        let name = name.to_string_lossy();
        name == "model.safetensors" && e.metadata().is_ok_and(|m| m.is_file() && m.len() > 8)
    })
}

/// Скачивает `asset` из релиза и распаковывает его в `models/`.
fn ensure_archive(asset: &str, progress: &mut dyn FnMut(u8)) -> Result<()> {
    DOWNLOAD_CANCEL.store(false, std::sync::atomic::Ordering::SeqCst);
    let models = crate::io::paths::models_dir();
    std::fs::create_dir_all(&models)
        .with_context(|| format!("Не удалось создать {}", models.display()))?;

    let url = format!("{}/{}", base_url(), asset);
    let started = Instant::now();
    // A GET is sufficient even when HEAD is blocked. Stage on the same
    // volume so an interrupted download does not look like a model.
    let staging = tempfile::Builder::new()
        .prefix(".jarvis-fetch-")
        .tempdir_in(&models)?;
    let tmp = staging.path().join("model.tar.gz");
    download(&url, &tmp, 0, &mut |p| progress(p.min(99)))?;
    ensure_not_cancelled()?;
    let unpacked = staging.path().join("unpacked");
    std::fs::create_dir(&unpacked)?;
    extract(&tmp, &unpacked)?;
    let name = asset
        .strip_suffix(".tar.gz")
        .context("Некорректное имя архива")?;
    let data = unpacked.join(name);
    if !qwen35_ready(&data) {
        bail!("Неполный архив {asset}. Нужны конфигурация, токенизатор и веса.");
    }
    ensure_not_cancelled()?;
    let dest = models.join(name);
    if !dest.exists() {
        std::fs::rename(data, &dest)?;
    } else {
        // Preserve extra files in an existing, incomplete model directory.
        extract(&tmp, &models)?;
    }
    if !qwen35_ready(&dest) {
        bail!("Не удалось проверить файлы модели {name}");
    }
    progress(100);
    println!("✅ Модель получена за {:.1?}", started.elapsed());
    Ok(())
}

/// Агент загрузок: таймауты на соединение, но без глобального — файлы по
/// 460 МБ на медленном канале живут дольше любого разумного лимита.
fn agent_download() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        // Use the OS certificate store, including user-configured trusted
        // network roots. Keep both hostname and chain verification enabled.
        let tls = ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        ureq::Agent::config_builder()
            .tls_config(tls)
            .timeout_per_read(Some(Duration::from_secs(90)))
            .timeout_resolve(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_connect(Some(Duration::from_secs(20)))
            .max_idle_connections_per_host(2)
            .build()
            .new_agent()
    })
}

/// Последний Content-Length из заголовков ответа (после редиректов — итог).
fn content_length(response: &ureq::http::Response<ureq::Body>) -> Option<u64> {
    let mut length = None;
    for (name, value) in response.headers() {
        if name.as_str().eq_ignore_ascii_case("content-length")
            && let Ok(text) = value.to_str()
            && let Ok(parsed) = text.trim().parse::<u64>()
        {
            length = Some(parsed);
        }
    }
    length
}

/// Каталог с моделью OmniVoice (нативный GGUF audio.cpp с зашитым спеком
/// или пакет k2-fsa — см. omnivoice_model_path).
pub fn omnivoice_dir() -> PathBuf {
    crate::io::paths::models_dir().join("omnivoice")
}

/// Каталог voice-ref WAV (голоса = образцы речи, см. tts_omnivoice).
pub fn omnivoice_voices_dir() -> PathBuf {
    omnivoice_dir().join("voices")
}

/// Каталог кеша библиотеки audio.cpp (сюда её кладёт build.rs при сборке).
pub fn audiocpp_dir() -> PathBuf {
    crate::io::paths::models_dir().join("audiocpp")
}

/// GGUF-модель OmniVoice: единый файл Q8_0 (~1.3 ГБ) с зашитым пакетным
/// спеком. Конвертируется один раз из весов k2-fsa утилитой `audiocpp_gguf`
/// (см. tools/omnivoice/make_omnivoice_gguf.sh) и раздаётся из релиза jarvis-models.
pub const OMNIVOICE_GGUF: &str = "omnivoice-Q8_0.gguf";

/// Пакет-фолбэк: оригинальные веса OmniVoice (k2-fsa) — та раскладка,
/// которую audio.cpp ждёт от «настоящего» пакета (config.json + веса +
/// audio_tokenizer). Тяжелее GGUF (~3.2 ГБ), но качается всегда, пока
/// релиз с конвертированным GGUF не выложен.
const K2FSA_PACKAGE_FILES: &[&str] = &[
    "config.json",
    "model.safetensors",
    "tokenizer.json",
    "tokenizer_config.json",
    "chat_template.jinja",
    "audio_tokenizer/config.json",
    "audio_tokenizer/model.safetensors",
    "audio_tokenizer/preprocessor_config.json",
];

/// Путь к модели OmniVoice для audio.cpp: GGUF, если скачан, иначе пакет
/// k2-fsa. `None` — ничего ещё нет, нужен ensure_omnivoice.
pub fn omnivoice_model_path() -> Option<PathBuf> {
    let dir = omnivoice_dir();
    let gguf = dir.join(OMNIVOICE_GGUF);
    if gguf_looks_like_model(&gguf) {
        return Some(gguf);
    }
    // Пакет k2-fsa готов, только когда ВСЕ его файлы на месте: половина
    // пакета (config.json без весов) — не модель, а повод для криптичной
    // ошибки audiocpp_model_load.
    let package = dir.join("k2fsa");
    if K2FSA_PACKAGE_FILES.iter().all(|f| package.join(f).exists()) {
        return Some(package);
    }
    None
}

/// Гарантирует, что модель OmniVoice на месте. Порядок:
/// 1. `JARVIS_OMNIVOICE_GGUF_URL` — прямой URL на GGUF;
/// 2. релиз jarvis-models (`omnivoice-Q8_0.gguf`, ~1.3 ГБ) — основной путь,
///    как только релиз выложен;
/// 3. фолбэк — оригинальный пакет k2-fsa с HuggingFace (~3.2 ГБ), он есть
///    всегда, поэтому первый запуск работает до выкладки релиза.
pub fn ensure_omnivoice_with_progress(progress: &mut dyn FnMut(u8)) -> Result<()> {
    let dir = omnivoice_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("не создать {}", dir.display()))?;
    DOWNLOAD_CANCEL.store(false, std::sync::atomic::Ordering::SeqCst);
    progress(0);

    // Уже есть что-то из этого — качать не надо.
    if omnivoice_model_path().is_some() {
        progress(100);
        return Ok(());
    }

    let gguf = dir.join(OMNIVOICE_GGUF);
    let direct_url = std::env::var("JARVIS_OMNIVOICE_GGUF_URL")
        .unwrap_or_else(|_| format!("{}/{}", base_url(), OMNIVOICE_GGUF));
    let download_gguf = download(&direct_url, &gguf, 0, progress).and_then(|_| {
        if !gguf_looks_like_model(&gguf) {
            bail!("Файл OmniVoice неполон");
        }
        Ok(())
    });
    if download_gguf.is_ok() {
        progress(100);
        return Ok(());
    }
    // Частичный файл не оставляем.
    let _ = std::fs::remove_file(&gguf);
    let gguf_err = download_gguf.unwrap_err();
    crate::net::logging::warn(format!(
        "⚠️ {OMNIVOICE_GGUF} из релиза недоступен ({gguf_err:#}) — качаю пакет k2-fsa с HuggingFace"
    ));

    // Фолбэк: пакет k2-fsa (config.json + веса + audio_tokenizer).
    let package = dir.join("k2fsa");
    std::fs::create_dir_all(&package)
        .with_context(|| format!("не создать {}", package.display()))?;
    let total = K2FSA_PACKAGE_FILES.len();
    for (i, filename) in K2FSA_PACKAGE_FILES.iter().enumerate() {
        ensure_not_cancelled()?;
        let dest = package.join(filename);
        if dest.exists() {
            progress(((i + 1) * 100 / total) as u8);
            continue;
        }
        println!("📥 Загрузка OmniVoice (k2-fsa): {filename}...");
        let base = i * 100 / total;
        let share = 100 / total;
        let mut file_progress = |pct: u8| {
            progress((base + (pct.min(99) as usize) * share / 100) as u8);
        };
        hf_file("k2-fsa", "OmniVoice", filename, &dest, &mut file_progress)
            .with_context(|| format!("не удалось скачать {filename} с HuggingFace"))?;
        progress(((i + 1) * 100 / total) as u8);
    }
    progress(100);
    Ok(())
}

/// Гарантирует, что OmniVoice готов.
pub fn ensure_omnivoice() -> Result<()> {
    ensure_omnivoice_with_progress(&mut |_| {})
}

/// Готов ли OmniVoice: модель (GGUF или пакет k2-fsa) на месте.
pub fn omnivoice_ready() -> bool {
    omnivoice_model_path().is_some()
}

/// Файл `filename` из репозитория HuggingFace `owner/name` в `dest`.
///
/// Прямые resolve-URL через собственный потоковый загрузчик: он даёт
/// отмену по флагу [`DOWNLOAD_CANCEL`] и плавный прогресс внутри одного
/// файла (веса ZONOS3 — до 663 МБ), чего у блокирующего hf-hub нет.
pub(crate) fn hf_file(
    owner: &str,
    name: &str,
    filename: &str,
    dest: &Path,
    progress: &mut dyn FnMut(u8),
) -> Result<()> {
    if dest.exists() {
        return Ok(());
    }
    println!("📥 Загрузка {filename}...");
    let url = format!("https://huggingface.co/{owner}/{name}/resolve/main/{filename}");
    download(&url, dest, 0, progress).with_context(|| format!("Не удалось скачать {filename}"))
}

/// Качает `url` в `dest`, дёргая `progress(pct)` по мере роста файла.
/// HTTP-загрузка в процессе: ureq проходит редиректы GitHub/HF, размер берём
/// из Content-Length ответа. Внешние curl/tar не нужны ни на одной ОС —
/// на iOS их в сэндбоксе просто нет.
///
/// Пишет во временный `dest.part` и переименовывает по завершении: отмена
/// или обрыв не оставляют поломанный файл под настоящим именем.
fn download(url: &str, dest: &Path, _expected: u64, progress: &mut dyn FnMut(u8)) -> Result<()> {
    let response = agent_download()
        .get(url)
        .call()
        .with_context(|| format!("запрос {url} не удался"))?;
    if response.status().as_u16() != 200 {
        bail!("{} вернул HTTP {}", url, response.status());
    }
    let expected = content_length(&response).unwrap_or(0);

    if response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.starts_with("text/html"))
    {
        bail!("Сервер вернул веб-страницу вместо файла модели");
    }
    let dir = dest.parent().context("У файла модели нет каталога")?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".jarvis-part-")
        .tempfile_in(dir)?;
    let mut reader = response.into_body().into_reader();
    let file = tmp.as_file_mut();

    let cancel_msg = "Загрузка отменена";
    let mut buf = vec![0u8; 64 * 1024];
    let mut total: u64 = 0;
    let mut last = 0u8;
    loop {
        ensure_not_cancelled()?;
        let n = reader.read(&mut buf).map_err(|e| {
            if downloads_cancelled() {
                anyhow::Error::msg(cancel_msg)
            } else {
                anyhow::Error::new(e).context("обрыв при скачивании")
            }
        })?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(file, &buf[..n])
            .map_err(|e| anyhow::Error::new(e).context("запись файла модели"))?;
        total += n as u64;
        if total == n as u64 {
            progress(0);
        }
        if expected > 0 {
            let pct = ((total.min(expected) as f64 / expected as f64) * 100.0) as u8;
            if pct != last {
                last = pct;
                progress(pct.min(99));
            }
        }
    }
    std::io::Write::flush(file).context("Не удалось завершить запись файла модели")?;
    ensure_not_cancelled()?;
    if total == 0 || (expected > 0 && total != expected) {
        bail!("скачано {total} из {expected} байт — файл пуст или оборвался");
    }
    tmp.persist(dest)
        .with_context(|| format!("Не удалось сохранить {}", dest.display()))?;
    progress(100);
    Ok(())
}

/// Распаковка tar.gz в процессе: flate2 разворачивает поток, tar раскладывает
/// файлы. Внешние бинарники не нужны — в iOS-сэндбоксе их и не бывает.
fn extract(archive: &Path, dest: &Path) -> Result<()> {
    let file = std::fs::File::open(archive)
        .with_context(|| format!("не открыть {}", archive.display()))?;
    let gz = flate2::read::GzDecoder::new(file);
    let mut ar = tar::Archive::new(gz);
    ar.set_preserve_permissions(true);
    ar.unpack(dest)
        .with_context(|| format!("распаковка в {} не удалась", dest.display()))
}

/// Суммарный размер файлов в каталоге (рекурсивно).
fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_card_rejects_empty_or_incomplete_weights() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        for f in ["config.json","tokenizer.json"] {
            std::fs::write(dir.join(f),b"{}").unwrap();
        }
        let weights = dir.join("model.safetensors");
        std::fs::write(&weights,b"").unwrap();
        std::fs::write(dir.join("model.safetensors.part"),[0;16]).unwrap();
        assert!(!qwen35_ready(dir));
        std::fs::write(&weights,[0;16]).unwrap();
        assert!(qwen35_ready(dir));
    }

    #[test]
    fn extract_packs_tar_gz_back() {
        // Круг: каталог → tar.gz (системного tar нет, пакуем тем же tar-крейтом)
        // → extract() → содержимое на месте.
        let dir = tempfile::tempdir().expect("временный каталог");
        std::fs::write(dir.path().join("qwen3.5-0.8b_marker.txt"), "внутри").unwrap();
        let gz_path = dir.path().join("test.tar.gz");
        let gz = flate2::write::GzEncoder::new(
            std::fs::File::create(&gz_path).unwrap(),
            flate2::Compression::default(),
        );
        {
            let mut builder = tar::Builder::new(gz);
            builder
                .append_dir_all("models", dir.path())
                .expect("архив собирается");
            builder.into_inner().expect("gz закрывается");
        }
        let out = dir.path().join("out");
        std::fs::create_dir(&out).unwrap();
        extract(&gz_path, &out).expect("распаковка успешна");
        let marker = out.join("models/qwen3.5-0.8b_marker.txt");
        assert_eq!(
            std::fs::read_to_string(marker).unwrap(),
            "внутри",
            "файл после круга распаковки на месте"
        );
    }
}
