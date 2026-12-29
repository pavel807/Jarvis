//! Jarvis Voice uses one pinned Hugging Face snapshot. Optional Burn LLMs use release archives.
use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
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

const CONVERTER_SPEC: &str = include_str!("../../assets/gigaam_asr_spec.json");
const VOICE_URL: &str = "https://huggingface.co/pavel00002013/Jarvis-models/resolve/50fd1e833a45acb387ddb801b5bc0ffd7a68897a";
// Snapshot path, runtime path, bytes and SHA-256. Never trust a remote manifest for destinations.
const VOICE_FILES: &[(&str, &str, u64, &str)] = &[
    (
        "gigaam-v4/gigaam-v4-rnnt-f16.gguf",
        "gigaam/gigaam-v4-rnnt-f16.gguf",
        489274272,
        "40d3647a51fba851a46709520a70f5e1a44703f33ec711a29b30e408608d9fb5",
    ),
    (
        "gigaedge-tts/gigaedge-tts-f32.gguf",
        "gigaedge-tts/gigaedge-tts-f32.gguf",
        306263584,
        "ff250ee4c1ab6f22404e5d7ad2edf949c991bb1819bca7f1adef4bdf7e911ab1",
    ),
    (
        "giga-embeddings-480m-burn/encoder.bpk",
        "giga-embeddings/encoder.bpk",
        967688448,
        "15cd8cb321af9a715f5b2461b04bb7a8337ee947f3ff9b4343cfecbbd00f6759",
    ),
    (
        "giga-embeddings-480m-burn/tokenizer.json",
        "giga-embeddings/tokenizer.json",
        10728166,
        "0870f9c0f06a677f7e939e7765ae3a5d9582f2a6d7e7258176ecd1a3eab96cef",
    ),
    (
        "speakrs/segmentation-3.0.safetensors",
        "speakrs/segmentation-3.0.safetensors",
        5897576,
        "88e7883cf56f679170e162419efddf970f929915281ebce80e351c42b5a7115d",
    ),
    (
        "speakrs/wespeaker-multimask-tail.safetensors",
        "speakrs/wespeaker-multimask-tail.safetensors",
        26527656,
        "b97b090ceebcf10924732ad4552a2d867d76d38dcc1409a13687a6ba71ff1ef3",
    ),
    (
        "speakrs/wespeaker-voxceleb-resnet34.min_num_samples.txt",
        "speakrs/wespeaker-voxceleb-resnet34.min_num_samples.txt",
        4,
        "e4df891c484d7abb985dadf539fa1883a646dab6337af5cae4159c587b7050cc",
    ),
    (
        "speakrs/plda_lda.npy",
        "speakrs/plda_lda.npy",
        131200,
        "e20c9b012bebd1aabda5a38a127e63a43cf35debdc502715fc143e2fb6bc3c4b",
    ),
    (
        "speakrs/plda_tr.npy",
        "speakrs/plda_tr.npy",
        131200,
        "e700b68cb319de3fafb5fa093eb9222c23c447084741f8d3a533640d425510ee",
    ),
    (
        "speakrs/plda_mu.npy",
        "speakrs/plda_mu.npy",
        1152,
        "d286d48acf99bbc1ed1502fed0a3e361ae5626ce1870c8be9f7397c5e47886c6",
    ),
    (
        "speakrs/plda_psi.npy",
        "speakrs/plda_psi.npy",
        1152,
        "d7128c9ed2f28a9781971805131129f077c04f948e2df12e52dcdb99f2b4e5f5",
    ),
    (
        "speakrs/plda_mean1.npy",
        "speakrs/plda_mean1.npy",
        2176,
        "e424c0c352182aa8e0f555dec1f3b30e29a20b9ed6b25d339f112af92e51e36f",
    ),
    (
        "speakrs/plda_mean2.npy",
        "speakrs/plda_mean2.npy",
        640,
        "6f6fb708a2037197b5b84ffeaa8f140cb878088fbecd6ab042ad26a7691bd2cf",
    ),
];

fn verified(path: &Path, bytes: u64, hash: &str) -> Result<bool> {
    if !path.try_exists()? || path.metadata()?.len() != bytes {
        return Ok(false);
    }
    let mut file = std::fs::File::open(path)?;
    let mut digest = Sha256::new();
    std::io::copy(&mut file, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()) == hash)
}

fn voice_verified_in(root: &Path) -> Result<bool> {
    for &(_, local, bytes, hash) in VOICE_FILES {
        if !verified(&root.join(local), bytes, hash)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Verify the full bundle on a worker, without any network requests.
pub fn voice_verified() -> Result<bool> {
    voice_verified_in(&crate::paths::models_dir())
}

/// Download only missing or damaged files, preserving completed work on retry.
pub fn ensure_voice(progress: &mut dyn FnMut(u8)) -> Result<()> {
    install_voice_files("", progress)
}

fn install_voice_files(prefix: &str, progress: &mut dyn FnMut(u8)) -> Result<()> {
    let root = crate::paths::models_dir();
    DOWNLOAD_CANCEL.store(false, std::sync::atomic::Ordering::SeqCst);
    let mut pending = Vec::new();
    progress(0);
    for &(remote, local, bytes, hash) in VOICE_FILES {
        ensure_not_cancelled()?;
        let path = root.join(local);
        if local.starts_with(prefix) && !verified(&path, bytes, hash)? {
            pending.push((remote, path, bytes, hash));
        }
    }
    // Fixed manifest: the whole snapshot is under 2 GiB.
    let total: u64 = pending.iter().map(|f| f.2).sum();
    let mut done = 0_u64;
    for (remote, path, bytes, hash) in pending {
        ensure_not_cancelled()?;
        std::fs::create_dir_all(path.parent().context("Нет каталога модели")?)?;
        download(
            &format!("{VOICE_URL}/{remote}"),
            &path,
            bytes,
            Some(hash),
            &mut |pct| {
                let percent = (done * 100 + bytes * u64::from(pct)) / total;
                if let Ok(value) = u8::try_from(percent) {
                    progress(value.min(99));
                }
            },
        )
        .with_context(|| format!("Не удалось установить {remote}"))?;
        done += bytes;
    }
    progress(100);
    Ok(())
}

pub fn ensure_gigaam() -> Result<()> {
    ensure_gigaam_with_progress(&mut |_| {})
}
pub fn ensure_gigaam_with_progress(progress: &mut dyn FnMut(u8)) -> Result<()> {
    install_voice_files("gigaam/", progress)
}
pub fn gigaam_ready() -> bool {
    crate::asr::audiocpp::gguf_path(&crate::paths::models_dir())
        .metadata()
        .is_ok_and(|m| m.len() == 489_274_272)
}
pub fn gigaam_status() -> Option<u64> {
    gigaam_ready().then(|| dir_size(&crate::paths::models_dir().join("gigaam")))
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
    download(&url, &tmp, 0, None, &mut |p| progress(p.min(99)))?;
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

pub fn gigaedge_dir() -> PathBuf {
    crate::io::paths::models_dir().join("gigaedge-tts")
}

/// Каталог кеша библиотеки audio.cpp (сюда её кладёт build.rs при сборке).
pub fn audiocpp_dir() -> PathBuf {
    crate::io::paths::models_dir().join("audiocpp")
}

const GIGAEDGE_FILE: &str = "gigaedge-tts-f32.gguf";
const GIGAEDGE_BYTES: u64 = 306_263_584;

pub fn gigaedge_model_path() -> Option<PathBuf> {
    let path = gigaedge_dir().join(GIGAEDGE_FILE);
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.len() == GIGAEDGE_BYTES)
        .then_some(path)
}

pub fn gigaedge_ready() -> bool {
    gigaedge_model_path().is_some()
}

pub fn ensure_gigaedge_with_progress(progress: &mut dyn FnMut(u8)) -> Result<()> {
    install_voice_files("gigaedge-tts/", progress)
}

/// Качает `url` в `dest`, дёргая `progress(pct)` по мере роста файла.
/// HTTP-загрузка в процессе: ureq проходит редиректы GitHub/HF, размер берём
/// из Content-Length ответа. Внешние curl/tar не нужны ни на одной ОС —
/// на iOS их в сэндбоксе просто нет.
///
/// Пишет во временный `dest.part` и переименовывает по завершении: отмена
/// или обрыв не оставляют поломанный файл под настоящим именем.
fn download(
    url: &str,
    dest: &Path,
    required_bytes: u64,
    hash: Option<&str>,
    progress: &mut dyn FnMut(u8),
) -> Result<()> {
    let response = agent_download()
        .get(url)
        .call()
        .with_context(|| format!("запрос {url} не удался"))?;
    if response.status().as_u16() != 200 {
        bail!("{} вернул HTTP {}", url, response.status());
    }
    let expected = if required_bytes > 0 {
        required_bytes
    } else {
        content_length(&response).unwrap_or(0)
    };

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
    let mut digest = Sha256::new();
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
        let chunk = buf.get(..n).context("Некорректный размер блока")?;
        total = total
            .checked_add(u64::try_from(n)?)
            .context("Файл слишком большой")?;
        if required_bytes > 0 && total > required_bytes {
            bail!("Превышен размер файла модели");
        }
        if hash.is_some() {
            digest.update(chunk);
        }
        std::io::Write::write_all(file, chunk)
            .map_err(|e| anyhow::Error::new(e).context("запись файла модели"))?;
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
    if let Some(expected_hash) = hash
        && format!("{:x}", digest.finalize()) != expected_hash
    {
        bail!("Не совпала контрольная сумма SHA-256. Повторите загрузку.");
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
    fn voice_bundle_rejects_same_size_corruption() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("weights");
        std::fs::write(&path, b"abc").unwrap();
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verified(&path, 3, hash).unwrap());
        std::fs::write(&path, b"abd").unwrap();
        assert!(!verified(&path, 3, hash).unwrap());
        assert!(!voice_verified_in(temp.path()).unwrap());
    }

    #[test]
    #[ignore = "requires packaged Jarvis models"]
    fn voice_bundle_matches_runtime() {
        assert_eq!(VOICE_FILES.len(), 13);
        assert!(voice_verified_in(&crate::paths::models_dir()).unwrap());
    }

    #[test]
    #[ignore = "requires network access to the pinned Hugging Face snapshot"]
    fn voice_download_checks_before_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let dest = temp.path().join("sample");
        let &(remote, _, size, hash) = VOICE_FILES.iter().find(|file| file.2 == 4).unwrap();
        let url = format!("{VOICE_URL}/{remote}");
        std::fs::write(&dest, b"old").unwrap();
        assert!(download(&url, &dest, size, Some("wrong"), &mut |_| {}).is_err());
        assert_eq!(std::fs::read(&dest).unwrap(), b"old");
        download(&url, &dest, size, Some(hash), &mut |_| {}).unwrap();
        assert!(verified(&dest, size, hash).unwrap());
    }

    #[test]
    fn model_card_rejects_empty_or_incomplete_weights() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        for f in ["config.json", "tokenizer.json"] {
            std::fs::write(dir.join(f), b"{}").unwrap();
        }
        let weights = dir.join("model.safetensors");
        std::fs::write(&weights, b"").unwrap();
        std::fs::write(dir.join("model.safetensors.part"), [0; 16]).unwrap();
        assert!(!qwen35_ready(dir));
        std::fs::write(&weights, [0; 16]).unwrap();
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
