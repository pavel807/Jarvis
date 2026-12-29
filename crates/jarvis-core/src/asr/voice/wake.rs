//! Детектор wake word: эмиссии ASR-модели (GigaAM-v4 RNN-T), создание и
//! горячая подмена.
//!
//! Эталон — фраза текстом (`wake_word`), не облако аудио: фраза любая,
//! голос не важен, пересборка модели при смене фразы не нужна.
//! Прежние пути (.rpw DTW и .jref метрика) удалены — активный детектор
//! один (см. wake_ctc).

use anyhow::{Result, bail};
use std::sync::{Arc, Mutex};

pub const SAMPLE_RATE: usize = 16_000;

pub struct WakeHit {
    pub name: String,
    pub score: f32,
}

/// Детектор wake word движка.
pub struct WakeEngine {
    inner: crate::voice::wake_ctc::CtcWakeEngine,
    /// Фраза-активация как в настройках («компьютер»). Наружу отдаём её:
    /// внутри детектора сравнение идёт по транслитерированной форме
    /// («kompyuter»), но пользователю показываем то, что он настроил.
    phrase: String,
}

impl WakeEngine {
    pub(super) fn activation_window(&self) -> &[f32] {
        self.inner.activation_window()
    }

    pub fn process_16k(&mut self, chunk: &[f32]) -> Option<WakeHit> {
        self.inner.process(chunk).map(|c| WakeHit {
            name: self.phrase.clone(),
            score: c.score,
        })
    }

    /// Сброс потокового состояния (после срабатывания/паузы). Буфер окна
    /// сохраняется — детектор не слепнет (см. wake_ctc::reset).
    pub fn reset(&mut self) {
        self.inner.reset();
    }

    /// Предзаполнить окно историческим аудио (16 кГц mono) — при старте
    /// движка и горячей подмене детектора, пока живого потока ещё нет.
    pub fn prefill(&mut self, samples: &[f32]) {
        self.inner.prefill(samples);
    }

    /// Счёт последнего окна (тюнение порога в UI/журнале).
    pub fn last_score(&self) -> Option<f32> {
        self.inner.last_score()
    }

    /// Что услышала модель в последнем окне — для журнала: видно, что
    /// детектор вообще слышит речь.
    pub fn last_decoded(&self) -> String {
        self.inner.last_decoded()
    }

    /// Порог срабатывания детектора.
    pub fn threshold(&self) -> f32 {
        self.inner.threshold()
    }

    /// Сколько правок понадобилось, чтобы вписать фразу в декод.
    ///
    /// 0 — фраза услышана буквально, 1 — одна фонетическая ошибка (ещё
    /// «Джарвис»), 2 и больше — чужое слово.
    pub fn edits(&self) -> Option<usize> {
        self.inner.last_diag().and_then(|d| d.edits)
    }

    /// Признано ли совпадение допустимым (звуковое совпадение или одна
    /// правка с совпавшей первой согласной).
    pub fn admissible(&self) -> bool {
        self.inner
            .last_diag()
            .map(|d| d.admissible)
            .unwrap_or(false)
    }

    /// Фраза-активация (как в настройках, по-русски).
    pub fn phrase(&self) -> &str {
        &self.phrase
    }

    /// Человекочитаемая диагностика последнего окна — в журнал.
    pub fn describe(&self) -> String {
        match self.inner.last_diag() {
            Some(diag) => format!(
                "rms {:.4}, декод «{}», счёт {:?}, правок {:?}, {} попаданий {}/{}",
                diag.rms,
                diag.decoded,
                diag.score,
                diag.edits,
                if diag.admissible {
                    "допустимо"
                } else {
                    "не допустимо"
                },
                diag.hits,
                diag.min_hits
            ),
            None => "нет диагностики".to_string(),
        }
    }
}

/// Создать движок вакворда: эмиссии GigaAM-v4 RNN-T, эталон — фраза текстом.
pub fn create_engine(
    stt: &Arc<Mutex<crate::asr::stt::Stt>>,
    word: &str,
    ctc_threshold: f32,
    window_ms: usize,
) -> Result<WakeEngine> {
    let w = crate::voice::wake_ctc::normalize_word(word);
    // Фраза как в настройках — её показываем в логе и в интерфейсе.
    let phrase = word.trim();
    if w.is_empty() {
        bail!("Пустое слово-активация: задайте wake_word в настройках");
    }

    // Окно теперь «идёт за фразой»: его начало — начало текущей речи
    // (по энергии), конец — «сейчас». Поэтому окно всегда накрывает
    // фразу целиком при любом темпе, а его длина равна длине речи
    // (в тишине — минимум 1 с).
    //
    // window_ms — теперь ПОТОЛОК окна: если фраза сказана медленно,
    // окно растёт до него. Кламп 1200..=4000: шире нельзя (инференс
    // окна на CPU отстаёт от реального времени — детектор слепнет).
    let config = crate::voice::wake_ctc::CtcConfig {
        window_ms: window_ms.clamp(1200, 4000),
        threshold: ctc_threshold,
        ..Default::default()
    };
    let (window_used, threshold_used) = (config.window_ms, config.threshold);

    // Детектор и транскрипция делят ОДИН экземпляр модели.
    //
    // Раньше детектору давали отдельную CPU-копию: тогда Metal-вызов
    // энкодера стоил ~0.7 с (наивный порт копировал матрицы на каждый
    // слой), и воркер захлёбывался очередью. После оптимизации порта
    // (предвычисленные транспонированные веса, f16→f32 один раз) окно
    // считается на Metal за 50–90 мс, на CPU — за 85–185 мс, то есть
    // CPU теперь медленнее и вдвое тяжелее по памяти (вторая копия
    // весов ~1 ГБ). Держим общий экземпляр: блокировка держится только
    // на время расчёта окна, транскрипция ждёт не дольше одного окна.
    let wake_stt = Arc::clone(stt);

    let inner = crate::voice::wake_ctc::CtcWakeEngine::new(wake_stt, &w, config);
    // Наружу — фраза из настроек («компьютер»), внутри сравнение идёт по
    // транслитерированной форме («kompyuter»): так декод модели в любом
    // алфавите сравним с эталоном.
    println!(
        "🎯 Wake word: детектор GigaAM-RNNT, фраза «{phrase}» (сравнение по «{w}», эталон не нужен), \
         окно до {window_used} мс, порог {threshold_used}"
    );
    Ok(WakeEngine {
        inner,
        phrase: phrase.to_string(),
    })
}
