//! Доступ к микрофону: системное разрешение и аудио-сессия.
//!
//! Отдельный модуль от \`audio\`: разрешение на микрофон — вопрос ОС (TCC на
//! macOS, аудио-сессия на iOS), а \`audio\` занимается захватом звука,
//! математикой и выводом. Интерфейс аудио остаётся узким.

use anyhow::{Result, bail};

/// macOS-разрешение на микрофон (TCC).
///
/// При запрете macOS не возвращает ошибку cpal: HAL молча отдаёт тишину —
/// wake word не срабатывает, индикатор микрофона не горит, интерфейс выглядит
/// живым. Проверяем статус через AVFoundation, при первом запуске сами
/// показываем системный запрос, при запрете падаем с внятным сообщением.
#[cfg(target_os = "macos")]
mod tcc {
    // Грузим фреймворк в процесс, иначе класса AVCaptureDevice в рантайме нет.
    #[link(name = "AVFoundation", kind = "framework")]
    // SAFETY: загрузка AVFoundation нужна, чтобы класс AVCaptureDevice был
    // в рантайме. Объявлений в блоке нет — только линковка фреймворка.
    unsafe extern "C" {}

    use block2::RcBlock;
    use objc2::runtime::{AnyClass, Bool};
    use objc2_foundation::NSString;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};

    // GCD: системный TCC-диалог надёжно показывается только из главного
    // потока GUI-приложения — запрос из фонового потока может молча не
    // появиться (наблюдалось на macOS 26). dispatch живёт в libSystem.
    // SAFETY: GCD из libSystem. dispatch_async копирует блок до возврата,
    // поэтому блок не должен жить дольше вызова; очередь main — единственная,
    // где системный диалог TCC показывается.
    unsafe extern "C" {
        static _dispatch_main_q: u8;
        fn dispatch_async(queue: *mut c_void, work: *mut c_void);
    }

    /// AVAuthorizationStatus.
    const NOT_DETERMINED: isize = 0;
    const RESTRICTED: isize = 1;
    const DENIED: isize = 2;
    const AUTHORIZED: isize = 3;

    /// Запрос уже отправляли: системный диалог показывается один раз,
    /// дальше только опрашиваем статус.
    static REQUEST_FIRED: AtomicBool = AtomicBool::new(false);

    fn status() -> Option<isize> {
        let cls = AnyClass::get(c"AVCaptureDevice")?;
        // AVMediaTypeAudio — FourCC "soun" в виде NSString.
        let media = NSString::from_str("soun");
        // SAFETY: класс получен из AnyClass::get (не null), NSString живёт до конца
        // вызова, селектор возвращает isize — тип совпадает.
        Some(unsafe { objc2::msg_send![cls, authorizationStatusForMediaType: &*media] })
    }

    /// Показывает системный диалог «разрешить доступ к микрофону?».
    /// Ответ читаем опросом статуса — блок нужен только формально.
    /// Уходит в главный поток через GCD.
    fn fire_request() {
        let Some(cls) = AnyClass::get(c"AVCaptureDevice") else {
            return;
        };
        let media = NSString::from_str("soun");
        let block = RcBlock::new(move || {
            let handler = RcBlock::new(|_granted: Bool| {});
            // SAFETY: обработчик — RcBlock, он живёт до конца вызова (dispatch копирует
            // блок); типы селектора совпадают с объявлением AVFoundation.
            unsafe {
                let _: () = objc2::msg_send![
                    cls,
                    requestAccessForMediaType: &*media,
                    completionHandler: &*handler
                ];
            }
        });
        // SAFETY: очередь main передаётся указателем на статический символ
        // диспетчера, блок — как void*: диспетчер копирует его до возврата.
        unsafe {
            dispatch_async(
                std::ptr::addr_of!(_dispatch_main_q) as *mut c_void,
                &*block as *const _ as *mut c_void,
            );
        }
    }

    /// Шаг конечного автомата доступа: true — доступ есть, false — ждём
    /// ответа пользователя или запрещено. Вызывается из цикла запуска
    /// движка; при первом notDetermined показывает системный запрос.
    pub fn access_step() -> bool {
        let Some(st) = status() else {
            return true; // не смогли определить — не блокируем запуск
        };
        match st {
            AUTHORIZED => true,
            NOT_DETERMINED => {
                if !REQUEST_FIRED.swap(true, Ordering::SeqCst) {
                    fire_request();
                }
                false
            }
            DENIED | RESTRICTED => false,
            _ => false, // новые значения статуса трактует консервативно
        }
    }

    /// Для диагностики: true — authorized, false — denied или ждём ответа,
    /// None — статус не определился.
    pub fn authorized() -> Option<bool> {
        status().map(|st| st == AUTHORIZED)
    }

    /// Статус строкой для UI: authorized | denied | pending | unknown.
    pub fn status_str() -> &'static str {
        match status() {
            Some(AUTHORIZED) => "authorized",
            Some(NOT_DETERMINED) => "pending",
            Some(DENIED | RESTRICTED) => "denied",
            _ => "unknown",
        }
    }

    /// Повторный запрос из Настроек: не завязан на REQUEST_FIRED, поэтому
    /// показывает системный диалог снова, если статус notDetermined.
    /// После отказа macOS диалог не показывает — вернётся "denied",
    /// и вызывающий откроет Системные настройки.
    pub fn request_access() -> &'static str {
        if status() == Some(NOT_DETERMINED) {
            fire_request();
            "pending"
        } else {
            status_str()
        }
    }
}

/// Гейт перед открытием входного потока: при явном запрете — ошибка с
/// инструкцией, а не тишина в канале.
#[cfg(target_os = "macos")]
pub(crate) fn ensure_permission() -> Result<()> {
    match tcc::authorized() {
        Some(true) => Ok(()),
        Some(false) => bail!(
            "Нет доступа к микрофону — macOS запрещает запись. Открой Системные настройки → \
             Конфиденциальность и безопасность → Микрофон, включи Jarvis (или свой терминал), \
             затем перезапусти приложение."
        ),
        None => Ok(()),
    }
}

/// Шаг автомата доступа к микрофону для цикла запуска движка: true —
/// доступ есть, false — ждём ответа пользователя (системный запрос
/// показан) или запрещено.
#[cfg(target_os = "macos")]
pub fn access_step() -> bool {
    tcc::access_step()
}

/// Текущий статус доступа к микрофону: Some(true) — разрешён,
/// Some(false) — запрещён или ждём ответа, None — не удалось определить.
/// Публичный для диагностики (пример mic_check).
#[cfg(target_os = "macos")]
pub fn authorized() -> Option<bool> {
    tcc::authorized()
}

/// Статус доступа для UI настроек: "authorized" | "denied" | "pending" |
/// "unknown" (pending — системный запрос показан и не отвечен).
#[cfg(target_os = "macos")]
pub fn status() -> &'static str {
    tcc::status_str()
}

/// Повторный запрос доступа из Настроек. При notDetermined показывает
/// системный диалог снова; после отказа macOS диалог уже не показывает —
/// вызывающий открывает Системные настройки.
#[cfg(target_os = "macos")]
pub fn request() -> &'static str {
    tcc::request_access()
}

/// iOS: аудио-сессия (AVAudioSession) и разрешение на микрофон.
///
/// На iPhone cpal-стрим без активной сессии открывается, но маршрут система
/// не выдаёт: запись молчит, вывод не слышен. Перед входным и выходным
/// потоком выставляем категорию PlayAndRecord (динамик вместо телефонного
/// наушника, Bluetooth-гарнитуры разрешены) и активируем сессию.
#[cfg(target_os = "ios")]
mod ios {
    #![allow(deprecated)] // recordPermission устарел в пользу AVAudioApplication (iOS 17+);
    // старый путь работает на всех поддерживаемых версиях iOS, а не только свежих.

    use anyhow::{Context, Result, bail};
    use objc2::rc::Retained;
    use objc2::runtime::Bool;
    use objc2_avf_audio::{
        AVAudioSession, AVAudioSessionCategoryOptions, AVAudioSessionRecordPermission,
    };
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Запрос уже отправляли: системный диалог показывается один раз,
    /// дальше только опрашиваем статус.
    static REQUEST_FIRED: AtomicBool = AtomicBool::new(false);

    fn session() -> Retained<AVAudioSession> {
        // SAFETY: возвращает синглтон сессии; Objective-C объект живёт сам,
        // вручную удерживать его не нужно.
        unsafe { AVAudioSession::sharedInstance() }
    }

    /// Активирует сессию: запись + воспроизведение, вывод на динамик.
    /// Повторные вызовы безопасны — setCategory/setActive идемпотентны.
    pub fn activate() -> Result<()> {
        let session = session();
        // SAFETY: методы AVAudioSession возвращают bool/NSError*, ошибки
        // обрабатываются через context(); ссылки на объекты сессии переживают вызов.
        unsafe {
            let Some(category) = objc2_avf_audio::AVAudioSessionCategoryPlayAndRecord else {
                bail!("категория PlayAndRecord недоступна в этой версии iOS");
            };
            session
                .setCategory_withOptions_error(
                    &category,
                    AVAudioSessionCategoryOptions::DefaultToSpeaker
                        | AVAudioSessionCategoryOptions::AllowBluetoothHFP,
                )
                .context("не задать категорию аудио-сессии")?;
            session
                .setActive_error(true)
                .context("не активировать аудио-сессию")?;
        }
        Ok(())
    }

    /// Статус разрешения на микрофон: "authorized" | "denied" | "pending" |
    /// "unknown" (pending — системный запрос ещё не отвечен).
    pub fn status_str() -> &'static str {
        // SAFETY: recordPermission возвращает перечисление без указателей.
        let permission = unsafe { session().recordPermission() };
        match permission {
            AVAudioSessionRecordPermission::Granted => "authorized",
            AVAudioSessionRecordPermission::Undetermined => "pending",
            AVAudioSessionRecordPermission::Denied => "denied",
            _ => "unknown",
        }
    }

    /// Показывает системный диалог «Разрешить Jarvis доступ к микрофону?»,
    /// если статус ещё не определён. Ответ приходит асинхронно — вызывающий
    /// опрашивает [`status_str`], как на macOS.
    pub fn request() -> &'static str {
        // SAFETY: recordPermission возвращает перечисление без указателей.
        if unsafe { session().recordPermission() } == AVAudioSessionRecordPermission::Undetermined
            && !REQUEST_FIRED.swap(true, Ordering::SeqCst)
        {
            let session = session();
            let block = block2::RcBlock::new(|_granted: Bool| {
                // Ответ читаем опросом статуса — здесь делать нечего.
            });
            // SAFETY: блок — RcBlock, живёт до конца вызова; метод сам копирует
            // обработчик.
            unsafe { session.requestRecordPermission(&block) };
        }
        status_str()
    }
}

/// Статус доступа к микрофону для UI: "authorized" | "denied" | "pending".
#[cfg(target_os = "ios")]
pub fn status() -> &'static str {
    ios::status_str()
}

/// Запрос доступа к микрофону (системный диалог iOS). После отказа iOS
/// диалог не показывает — вернётся "denied", вызывающий откроет Настройки.
#[cfg(target_os = "ios")]
pub fn request() -> &'static str {
    ios::request()
}

/// На Linux системного диалога доступа нет: «разрешён» = есть устройство
/// ввода. Запрос доступа — та же проверка: спрашивать нечего, кроме
/// наличия самого микрофона.
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub fn status() -> &'static str {
    mic_probe()
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub fn request() -> &'static str {
    mic_probe()
}

/// Есть ли микрофон: pactl (PipeWire/PulseAudio), исключая источники
/// `.monitor` — это петля вывода, а не вход. Отсутствие pactl — «не
/// удалось определить», не ложное «разрешён».
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
fn probe() -> &'static str {
    let Ok(out) = std::process::Command::new("sh")
        .arg("-c")
        .arg("pactl list sources short 2>/dev/null")
        .output()
    else {
        return "unknown";
    };
    let has_mic = String::from_utf8_lossy(&out.stdout)
        .lines()
        .any(|l| !l.trim().is_empty() && !l.contains(".monitor"));
    if has_mic { "authorized" } else { "unknown" }
}
/// Статус аудио-сессии iOS: "authorized" | "denied" | "pending" | "unknown".
#[cfg(target_os = "ios")]
pub(crate) fn session_status() -> &'static str {
    ios::status_str()
}

/// Активировать аудио-сессию iOS: без неё cpal-стрим не получает маршрут.
#[cfg(target_os = "ios")]
pub(crate) fn activate_session() -> Result<()> {
    ios::activate()
}
