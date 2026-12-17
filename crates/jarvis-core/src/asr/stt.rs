//! STT: GigaAM-v4 RNN-T через audio.cpp (C API) — фасад для движка.
//!
//! Модель — один GGUF с двумя RNN-T-головами: e2e (с пунктуацией и
//! регистром — основная, работает везде) и raw (дословный текст — только
//! для диагностики и сравнения). Декодирование офлайн: буфер 16 кГц mono
//! на вход, текст на выход.

use crate::asr::audiocpp::{GigaAmAsr, Head, gguf_path};
use anyhow::{Context, Result, bail};
use std::path::Path;

/// Распознаватель речи поверх audio.cpp.
pub struct Stt {
    model: GigaAmAsr,
}

impl Stt {
    /// Поднять модель распознавания с диска.
    ///
    /// Модель НЕ скачивается: что взять — решает пользователь (кнопка
    /// «Скачать» в приложении). Нет файла — честная ошибка с подсказкой,
    /// где его взять; движок при этом продолжает работать без распознавания.
    pub fn load(models_dir: &Path) -> Result<Self> {
        Self::load_local(models_dir)
    }

    /// Поднять модель, предварительно скачав её, если её нет.
    ///
    /// Явный путь «скачать и поднять» — для утилит и CLI, где пользователь
    /// сам решил, что модели нужны. Приложение этот путь не использует:
    /// старт не должен качать сотни мегабайт без спроса.
    pub fn load_or_download(models_dir: &Path) -> Result<Self> {
        crate::voice::model_fetch::ensure_gigaam()
            .context("Не удалось подготовить модель GigaAM-v4")?;
        Self::load_local(models_dir)
    }

    /// Поднять без скачивания (пакет GigaAM-v4 должен быть на месте).
    pub fn load_local(models_dir: &Path) -> Result<Self> {
        let gguf = gguf_path(models_dir);
        if !gguf.exists() {
            bail!("Нет пакета GigaAM-v4: {}", gguf.display());
        }
        let model =
            GigaAmAsr::load(&gguf, &backend_name(), worker_threads()).with_context(|| {
                if gguf.exists() {
                    format!(
                        "Не поднять GigaAM-v4 (audio.cpp) из {}: файл повреждён. Удали его — \
                         приложение скачает заново.",
                        gguf.display()
                    )
                } else {
                    format!(
                        "Нет файла модели GigaAM-v4: {}. Скачай его в приложении \
                         (Настройки → Модели → «Скачать») — и распознавание заработает.",
                        gguf.display()
                    )
                }
            })?;
        Ok(Self { model })
    }

    /// Загрузить на CPU — для wake-детектора: он считает окна непрерывно, и
    /// отдельный экземпляр на CPU не мешает основному распознаванию.
    pub fn load_cpu(models_dir: &Path) -> Result<Self> {
        let gguf = gguf_path(models_dir);
        if !gguf.exists() {
            bail!("Нет пакета GigaAM-v4: {}", gguf.display());
        }
        let model = GigaAmAsr::load(&gguf, "cpu", worker_threads())
            .with_context(|| format!("Не поднять GigaAM-v4 (audio.cpp) из {}", gguf.display()))?;
        Ok(Self { model })
    }

    /// Распознавание готового буфера 16 кГц mono f32.
    ///
    /// Везде используется e2e-голова: она ставит пунктуацию и регистр, а
    /// командный разбор и wake-матчинг сами нормализуют текст (регистр,
    /// знаки, транслитерация), поэтому текст с пунктуацией им не мешает.
    pub fn transcribe(&mut self, samples: &[f32]) -> Result<String> {
        Ok(self
            .model
            .transcribe(samples, Head::E2e)?
            .trim()
            .to_string())
    }

    /// Raw-голова — дословный текст без пунктуации. Только для диагностики
    /// и сравнения голов (пример stt_smoke), в работе не используется.
    pub fn transcribe_raw(&mut self, samples: &[f32]) -> Result<String> {
        Ok(self
            .model
            .transcribe(samples, Head::Raw)?
            .trim()
            .to_string())
    }

    /// Открыть живую сессию распознавания.
    ///
    /// Отличие от [Stt::transcribe] — в моменте ответа: аудио уходит в
    /// модель чанками прямо во время речи, а промежуточный текст приходит по
    /// ходу. Сессия живёт в отдельном потоке и переиспользуется между
    /// фразами: поток сбрасывается, модель остаётся.
    pub fn open_stream(
        &mut self,
        future_context_ms: u32,
    ) -> Result<crate::asr::audiocpp::StreamingAsr> {
        self.model.open_stream(future_context_ms)
    }

    /// Потоковое распознавание GigaAM-v4: аудио уходит чанками, модель
    /// декодирует чанк по мере его готовности.
    ///
    /// Отличие от офлайна — не в тексте, а в моменте ответа: при потоке
    /// фраза распознаётся, пока пользователь ещё говорит, и конец реплики
    /// не ждёт. Ценой становится урезанный контекст: `future_context_ms` —
    /// сколько будущего аудио ждёт модель (160, 320 или 640 мс).
    pub fn transcribe_streaming(
        &mut self,
        samples: &[f32],
        future_context_ms: u32,
    ) -> Result<String> {
        Ok(self
            .model
            .transcribe_streaming(samples, future_context_ms)?
            .trim()
            .to_string())
    }
}

/// Имя бэкенда audio.cpp для ASR: Metal на macOS, CPU на остальных.
/// JARVIS_ASR_DEVICE=cpu принудительно возвращает CPU.
fn backend_name() -> String {
    if std::env::var_os("JARVIS_ASR_DEVICE").is_some_and(|v| v == "cpu") {
        return "cpu".into();
    }
    match std::env::consts::OS {
        "macos" => "metal".into(),
        _ => "cpu".into(),
    }
}

/// Потоки движка: половина ядер — модель небольшая, а систему не блокируем.
fn worker_threads() -> i32 {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    (cores.max(2) / 2).max(1) as i32
}
