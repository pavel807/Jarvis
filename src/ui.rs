//! Jarvis UI: голосовой режим с реактором и оформленными листами.
//!
//! Реактор не обрезается: кадр прозрачный сам по себе, круглой маски нет.
//! Все кнопки кита перекрашены кастомным вариантом — дефолтная бирюза не всплывает.

use std::time::Duration;

use gpui_kit::actions;
use gpui_kit::component::collapsible::Collapsible;
use gpui_kit::component::dialog::{DialogClose, DialogFooter};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Theme, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyWindowHandle, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    MouseMoveEvent, ObjectFit, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Task, Window,
    WindowControlArea, div, img, linear_color_stop, linear_gradient, px, relative, rems,
};

use crate::core3d;
use crate::icons::Icon as AppIcon;
use crate::key_button::{KeyButton, Variant as KeyVariant};
use crate::logic::{Logic, ModelCard, Role as TurnRole, Status, TaskRow, Turn, Tuning};
use crate::scene::Scene;
use crate::shader_sprite;
use crate::theme::Theme as Tokens;
use crate::tray::TrayCommand;

// ============================================================================
// Действия
// ============================================================================

actions!(
    jarvis,
    [
        ToggleChat,
        ToggleTasks,
        ToggleModels,
        ToggleSettings,
        PauseListening,
        StopSpeech,
        CancelDownload,
        Quit
    ]
);

pub const MIN_WINDOW_WIDTH: f32 = 360.;
pub const MIN_WINDOW_HEIGHT: f32 = 540.;

const FRAME: Duration = Duration::from_millis(8);
const PUMP: Duration = Duration::from_millis(40);

/// Доля ширины окна под реактор.
const REACTOR_FIT: f32 = 0.42;
/// Доля высоты окна под реактор.
const REACTOR_FIT_H: f32 = 0.46;
/// Минимальный размер реактора.
const REACTOR_MIN: f32 = 170.;

// ============================================================================
// Стадии, листы, кнопки дока
// ============================================================================

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    Seed,
    Charge,
    Bloom,
    Ready,
}

impl Stage {
    fn shows_app(self) -> bool {
        matches!(self, Self::Bloom | Self::Ready)
    }
}
/// Шаг стартовой настройки: мастер первого запуска.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SetupStep {
    /// Как называть ассистента.
    Name,
    /// Облачный провайдер: адрес, ключ, модель.
    Api,
    /// Мозг: локальная модель Qwen3.5 (без облака отвечать нечем).
    Brain,
    /// Голос: OmniVoice.
    Voice,
    /// Распознавание речи: GigaAM-v4.
    Speech,
    /// Всё настроено — можно начинать.
    Ready,
}

impl SetupStep {
    /// Шаги по порядку — для индикатора под заголовком.
    const ALL: [SetupStep; 6] = [
        SetupStep::Name,
        SetupStep::Api,
        SetupStep::Brain,
        SetupStep::Voice,
        SetupStep::Speech,
        SetupStep::Ready,
    ];

    /// Заголовок шага.
    fn title(self) -> &'static str {
        match self {
            SetupStep::Name => "КАК ТЕБЯ ЗОВУТ",
            SetupStep::Api => "ОБЛАКО ДЛЯ МОЗГА",
            SetupStep::Brain => "МОЗГ ДЛЯ ОТВЕТОВ",
            SetupStep::Voice => "ГОЛОС",
            SetupStep::Speech => "РАСПОЗНАВАНИЕ РЕЧИ",
            SetupStep::Ready => "ВСЁ ГОТОВО",
        }
    }

    /// Подсказка под заголовком.
    fn hint(self) -> &'static str {
        match self {
            SetupStep::Name => {
                "Имя, по которому к тебе будут обращаться. Поменять можно потом, в настройках."
            }
            SetupStep::Api => {
                "Не обязательно: без облака Джарвис думает локальной моделью на своём железе."
            }
            SetupStep::Brain => {
                "Локальная модель Qwen3.5 — ответы без облака. 0.8B (~1,3 ГБ) отвечает \
                 быстро, 2B–9B — точнее, но тяжелее. Все размеры — в разделе «Модели»."
            }
            SetupStep::Voice => "OmniVoice 0.6B — синтез речи на своей машине, ~1,3 ГБ.",
            SetupStep::Speech => {
                "GigaAM-v4 (Zapformer + RNN-T) — распознавание речи на своей машине, ~490 МБ."
            }
            SetupStep::Ready => {
                "Модели можно докачать позже, в разделе «Модели». Загрузка идёт в фоне."
            }
        }
    }

    /// Номер шага, начиная с единицы.
    fn number(self) -> usize {
        Self::ALL
            .iter()
            .position(|step| *step == self)
            .unwrap_or(0)
            + 1
    }

    /// Следующий шаг.
    fn next(self) -> SetupStep {
        match self {
            SetupStep::Name => SetupStep::Api,
            SetupStep::Api => SetupStep::Brain,
            SetupStep::Brain => SetupStep::Voice,
            SetupStep::Voice => SetupStep::Speech,
            SetupStep::Speech | SetupStep::Ready => SetupStep::Ready,
        }
    }

    /// Предыдущий шаг: у первого шага остаёмся на нём.
    fn prev(self) -> SetupStep {
        match self {
            SetupStep::Name => SetupStep::Name,
            SetupStep::Api => SetupStep::Name,
            SetupStep::Brain => SetupStep::Api,
            SetupStep::Voice => SetupStep::Brain,
            SetupStep::Speech => SetupStep::Voice,
            SetupStep::Ready => SetupStep::Speech,
        }
    }
}


#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sheet {
    None,
    Chat,
    Tasks,
    Models,
    Settings,
}

impl Sheet {
    fn is_open(self) -> bool {
        !matches!(self, Self::None)
    }

    fn title(self) -> &'static str {
        match self {
            Sheet::Chat => "Чат",
            Sheet::Tasks => "Задачи",
            Sheet::Models => "Модели",
            Sheet::Settings => "Настройки",
            Sheet::None => "",
        }
    }

    fn scene(self) -> Option<Scene> {
        match self {
            Sheet::Chat => Some(Scene::Journal),
            Sheet::Tasks => Some(Scene::Tasks),
            Sheet::Models => Some(Scene::Utils),
            Sheet::Settings => Some(Scene::Settings),
            Sheet::None => None,
        }
    }

    fn icon(self) -> AppIcon {
        match self {
            Sheet::Chat => AppIcon::Terminal,
            Sheet::Tasks => AppIcon::TaskList,
            Sheet::Models => AppIcon::NeuralCore,
            _ => AppIcon::Config,
        }
    }
}

/// «Тонкие» настройки, которые правятся прямо в листе «Настройки».
///
/// Раньше всё это лежало только в `settings.toml`, и чтобы поставить
/// галочку, нужно было открыть терминал и редактор. Теперь те же
/// значения доступны из приложения.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TuneKey {
    /// Озвучивать ответы.
    SpeakAnswers,
    /// Фильтр говорящего.
    SpeakerFilter,
    /// Разрешить shell-команды.
    AllowShell,
    /// Выполнять команды из Telegram-чатов.
    TelegramExecute,
    /// Скорость речи.
    TtsSpeed,
    /// Шагов генерации голоса.
    TtsSteps,
    /// Температура ответа.
    Temperature,
    /// Потолок длины ответа.
    MaxTokens,
}

/// Группа моделей в листе «Модели». Qwen3.5 — семейство, и его модели
/// сворачиваются в одну строку; остальные локальные веса — в другую.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ModelGroup {
    Qwen,
    Extra,
}

impl ModelGroup {
    /// Идентичность пружинного раскрытия: стабильный ключ, по которому
    /// анимация продолжается с текущего значения, а не начинается заново.
    fn motion_id(self) -> &'static str {
        match self {
            ModelGroup::Qwen => "jarvis-qwen-group",
            ModelGroup::Extra => "jarvis-extra-models",
        }
    }

    fn is_open(self, view: &JarvisView) -> bool {
        match self {
            ModelGroup::Qwen => view.qwen_open,
            ModelGroup::Extra => view.extra_open,
        }
    }

    fn toggle(self, view: &mut JarvisView) {
        match self {
            ModelGroup::Qwen => view.qwen_open = !view.qwen_open,
            ModelGroup::Extra => view.extra_open = !view.extra_open,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Chip {
    Mic,
    Chat,
    Tasks,
    Models,
    Settings,
}

// ============================================================================
// Layout и Skin
// ============================================================================

#[derive(Clone, Copy, Debug)]
struct Layout {
    reactor: f32,
    label: f32,
    chip: f32,
    gap: f32,
    pad_top: f32,
    pad_bottom: f32,
    /// Вертикальный «телефонный» режим: окно уже, чем выше, интерфейс
    /// собран как экран смартфона — статус-бар сверху, вкладки снизу.
    phone: bool,
}

/// Высота верхней панели в «телефонном» режиме: часы, статус и зона
/// перетаскивания окна.
const PHONE_STATUS_H: f32 = 42.;
/// Высота нижней панели вкладок в «телефонном» режиме.
const PHONE_TABS_H: f32 = 62.;

impl Layout {
    fn for_window(width: f32, height: f32) -> Self {
        let phone = width < 560. && height > width;
        let reactor = if phone {
            // «Паспортный» формат (480×690): реактор крупный — почти две
            // трети ширины окна, но не выше 44% высоты сцены.
            (width * 0.68).min(height * 0.44).clamp(REACTOR_MIN, 320.)
        } else {
            (width * REACTOR_FIT)
                .min(height * REACTOR_FIT_H)
                .clamp(REACTOR_MIN, 1600.)
        };
        let scale = reactor / 320.;
        Self {
            reactor,
            label: if phone {
                23.
            } else {
                (32.0 * scale).clamp(15., 64.)
            },
            chip: if phone {
                44.
            } else {
                (44.0 * scale).clamp(30., 104.)
            },
            gap: if phone { 0.9 } else { 1.6 * scale },
            // Контент центрируется в обоих режимах — отступы симметричные.
            pad_top: if phone { 0.6 } else { 1.6 * scale },
            pad_bottom: if phone { 0.6 } else { 1.8 * scale },
            phone,
        }
    }
}

/// Размеры иконок, которые встречаются в интерфейсе.
const ICON_SIZES: [f32; 9] = [12., 14., 15., 16., 17., 18., 22., 34., 44.];

/// Прогреть все иконки: каждый глиф, каждый размер и каждый цвет, какие
/// только встречаются в панелях.
///
/// Пекарня справляется с этим за доли секунды, а иконка, проявившаяся на
/// втором кадре, — это тот самый визуальный баг, которого быть не должно.
fn warm_icons(s: &Skin, layout: &Layout, dpr: f32) {
    let colors = [
        s.accent,
        s.accent_light,
        s.fg,
        s.bg,
        s.muted,
        s.faint,
        s.secondary,
        s.amber,
        s.danger,
    ];
    for id in crate::shader_sprite::IconId::ALL {
        for size in ICON_SIZES {
            for color in colors {
                crate::shader_sprite::warm_icon(id, color, size, dpr);
            }
        }
    }
    // Иконки дока: их размер зависит от окна, поэтому греем текущий.
    let dock_size = (layout.chip * 0.42).round();
    for id in [
        AppIcon::Mic,
        AppIcon::MicOff,
        AppIcon::Terminal,
        AppIcon::TaskList,
        AppIcon::NeuralCore,
        AppIcon::Config,
    ] {
        for color in [s.fg, s.accent, s.danger, s.amber, s.secondary] {
            crate::shader_sprite::warm_icon(id.id(), color, dock_size, dpr);
        }
    }
}

/// Прогреть фон: небо, дек и сканлайны.
///
/// Они занимают весь кадр, поэтому готовятся целиком: пока картинка не
/// испечена, фон проявляется отдельным кадром после запуска.
fn warm_background(w: f32, h: f32, dpr: f32) {
    crate::shader_sprite::warm_sky(Scene::Reactor, w, h, dpr);
    crate::shader_sprite::warm_deck(w, w * JarvisView::DECK_ASPECT, dpr);
    crate::shader_sprite::warm_scanlines(w, h, dpr);
}

/// Палитра интерфейса.
///
/// Публичная: кнопка-клавиша в `key_button` красит себя этими же
/// цветами, что и остальной интерфейс, иначе она выглядела бы чужой.
#[derive(Clone, Copy)]
pub struct Skin {
    pub bg: Hsla,
    pub fg: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub accent: Hsla,
    pub accent_light: Hsla,
    pub secondary: Hsla,
    pub success: Hsla,
    pub amber: Hsla,
    pub danger: Hsla,
    pub glass: Hsla,
    pub elevated: Hsla,
    pub hairline: Hsla,
    pub hairline_strong: Hsla,
    pub scrim: Hsla,
}

fn skin(theme: &Theme) -> Skin {
    let c = &theme.colors;
    Skin {
        bg: c.background,
        fg: c.foreground,
        muted: c.muted_foreground,
        faint: Tokens::text_faint(),
        accent: c.primary,
        accent_light: c.primary_hover,
        secondary: Tokens::secondary(),
        success: Tokens::success(),
        amber: Tokens::amber(),
        danger: Tokens::danger(),
        glass: Tokens::glass(),
        elevated: Tokens::elevated(),
        hairline: Tokens::hairline(),
        hairline_strong: Tokens::hairline_strong(),
        scrim: Tokens::scrim(),
    }
}

// Штатная модель облака — когда в списке провайдера ничего не выбрано.
fn default_api_model(preset: &str) -> &'static str {
    match preset {
        "gigachat" => jarvis_core::llm::endpoints::GIGACHAT_DEFAULT_MODEL,
        "yandex" => jarvis_core::llm::endpoints::YANDEX_DEFAULT_MODEL,
        "evolution" => jarvis_core::llm::endpoints::EVOLUTION_DEFAULT_MODEL,
        _ => "",
    }
}

// Какую модель выбрать в списке провайдера: сохранённую, если она у него
// есть, иначе первую из его списка. Модель чужого облака (например,
// «yandexgpt-lite» у GigaChat) в списке не найдётся — и выбрать её нельзя.
fn pick_api_model(current: &str, models: &[String]) -> Option<String> {
    if !current.trim().is_empty() && models.iter().any(|m| m == current) {
        return Some(current.to_string());
    }
    models.first().cloned()
}

// Тени и кольцо фокуса берём из дизайн-системы (Tokens), чтобы лист, док
// и поле ввода светились одинаково.

/// Нейтральная клавиша — пиксельная кнопка: рамка, прямые углы, тень.
fn ghost_button(id: impl Into<SharedString>, s: &Skin) -> KeyButton {
    KeyButton::new(id, KeyVariant::Ghost, *s)
}

/// Главное действие: фосфорная клавиша — яркая заливка, тёмный текст.
fn accent_button(id: impl Into<SharedString>, s: &Skin) -> KeyButton {
    KeyButton::new(id, KeyVariant::Accent, *s)
}

/// Разрушающее действие: красная рамка и красный текст, без заливки.
fn danger_button(id: impl Into<SharedString>, s: &Skin) -> KeyButton {
    KeyButton::new(id, KeyVariant::Danger, *s)
}

/// Снимок голосового состояния.
struct VoiceSnapshot {
    listening: bool,
    processing: bool,
    speaking: bool,
    mic_granted: bool,
    paused: bool,
    engine_running: bool,
    transcript: String,
    streaming: String,
    last_error: Option<String>,
    llm_status: String,
    tts_ready: bool,
    /// Текущая загрузка модели: (что, процент).
    download: Option<(String, u8)>,
}

// ============================================================================
// JarvisView
// ============================================================================

pub struct JarvisView {
    logic: Entity<Logic>,
    focus_handle: FocusHandle,
    stage: Stage,
    seed: f32,
    progress: u8,
    /// Угол бегущей точки по кольцу загрузки (0..1 — полный оборот).
    spin: f32,
    bloom: f32,
    reveal: f32,
    sheet: Sheet,
    sheet_t: f32,
    sheet_target: f32,
    hover_chip: f32,
    hover_chip_target: f32,
    pulse: f32,
    veil: f32,
    veil_on: bool,
    reactor_blend: f32,
    /// Идентификатор нажатой клавиши: пока он задан, лицо уходит вниз,
    /// а тень становится утопленной. Пусто — ничего не нажато.
    pressed: Option<SharedString>,
    /// Размер кадра, под который прогрет фон: при ресайзе картинку
    /// печём заново.
    warm_w: f32,
    warm_h: f32,
    /// Плотность пикселей на момент последнего прогорева.
    warm_dpr: f32,
    /// Когда последний раз прогревали фон: чтобы при перетаскивании
    /// границы окна не сыпать очередь полноэкранных выпечек.
    warm_at: Option<std::time::Instant>,
    breath: f32,
    chat_input_state: Entity<InputState>,
    /// Развёрнута ли группа локальных моделей Qwen3.5.
    qwen_open: bool,
    /// Развёрнута ли группа прочих локальных моделей.
    extra_open: bool,
    /// Развёрнут ли блок настройки облачного провайдера.
    api_open: bool,
    /// Пресет облачного провайдера: yandex | gigachat | evolution | openai.
    api_preset: String,
    /// Поля формы API: адрес и ключ.
    api_base_state: Entity<InputState>,
    api_key_state: Entity<InputState>,
    /// Модель выбирают из списка провайдера, а не вводят руками.
    /// Выбранная модель (из списка).
    api_model: String,
    /// Модели текущего провайдера (из его /models).
    api_models: Vec<String>,
    /// Раскрыт ли список выбора модели.
    api_models_open: bool,
    /// Ключ, по которому последний раз брали список моделей.
    api_models_key: String,
    /// Запрос списка моделей в полёте: второй раз не запускаем.
    api_models_pending: bool,
    micro_running: bool,
    /// Команды из трея: показать окно, свернуть, выйти.
    tray_rx: std::sync::mpsc::Receiver<TrayCommand>,
    /// Ручка окна: трею нужно знать, что показать или свернуть.
    pub window_handle: Option<AnyWindowHandle>,
    /// Время в статус-баре: «09:57».
    clock: String,
    /// Нажатие на зоне перетаскивания: окно поедет, когда мышь двинется.
    drag_pending: bool,
    /// Первый запуск: вместо приложения показан стартовый экран.
    first_run: bool,
    /// Шаг стартовой настройки (мастер первого запуска).
    setup_step: SetupStep,
    /// Поле имени ассистента на стартовом экране.
    name_state: Entity<InputState>,
    /// Поля тонких настроек: город для погоды и Telegram.
    tune_city_state: Entity<InputState>,
    telegram_token_state: Entity<InputState>,
    telegram_chats_state: Entity<InputState>,
    _boot: Task<()>,
    _pump: Task<()>,
    _micro: Task<()>,
    /// Тик WGSL-фона: будит отрисовку только когда пришёл новый кадр.
    _shader: Task<()>,
}

impl JarvisView {
    pub fn new(
        logic: Entity<Logic>,
        window: &mut Window,
        cx: &mut Context<Self>,
        tray_rx: std::sync::mpsc::Receiver<TrayCommand>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        // Пекарня спрайтов поднимается сразу: иконки и кольцо должны быть
        // готовы к первому кадру, иначе они проявятся позже отдельными
        // кадрами — это и есть «визуальный баг», которого хочется избежать.
        crate::shader_sprite::start();
        let dpr = window.scale_factor();
        let skin = skin(cx.theme());
        let viewport = window.viewport_size();
        let width = viewport.width.as_f32().max(1.);
        let height = viewport.height.as_f32().max(1.);
        // Прогрев: пекарня печёт заранее всё, что может появиться на
        // первом кадре, — иначе иконка или фон проявятся позже отдельным
        // кадром. Это и есть тот визуальный баг, которого быть не должно.
        let layout = Layout::for_window(width, height);
        warm_icons(&skin, &layout, dpr);
        crate::shader_sprite::warm_ring(
            0,
            skin.accent_light,
            skin.accent,
            skin.fg.opacity(0.14),
            dpr,
        );
        warm_background(width, height, dpr);

        // Поле чата — обычный Input из кита: IME, вставка, выделение и
        // позиция курсора достаются бесплатно. Отправка — по Enter
        // (PressEnter) или по кнопке.
        let chat_input_state =
            cx.new(|cx| InputState::new(&mut *window, cx).placeholder("Спроси что-нибудь…"));
        cx.subscribe_in(&chat_input_state, window, {
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.send_chat(window, cx),
                // Кольцо фокуса, подсказка и кнопка «Отправить» зависят
                // от фокуса и содержимого поля.
                _ => cx.notify(),
            }
        })
        .detach();

        // Приветствие показывается до записи маркера первого запуска.
        let first_run = logic.read_with(cx, |l, _| l.is_first_run());

        // Поля формы облачного провайдера живут в своих состояниях: их
        // содержимое читается при отрисовке и сохраняется по кнопке.
        let (preset, base, key, model) = logic.read_with(cx, |l, _| l.api_config());
        let api_base_state = cx.new(|cx| {
            InputState::new(&mut *window, cx)
                .placeholder("https://llm.api.cloud.yandex.net/v1")
                .default_value(base)
        });
        let api_key_state = cx.new(|cx| {
            InputState::new(&mut *window, cx)
                .placeholder("Ключ провайдера")
                .default_value(key)
        });
        // Имя ассистента — на стартовом экране: по умолчанию «Джарвис».
        let assistant_name = logic.read_with(cx, |l, _| l.assistant_name());
        let name_state = cx.new(|cx| {
            InputState::new(&mut *window, cx)
                .placeholder("Джарвис")
                .default_value(assistant_name)
        });
        // Модель — из списка провайдера: список приходит ответом /models,
        // а пока он не пришёл, выбор пустой (имя из настроек показываем
        // подписью поля).

        // Поля тонких настроек: город для погоды и Telegram. Значения
        // берём из сохранённых — поля показывают то, что сохранено.
        let tuning = logic.read_with(cx, |l, _| l.tuning());
        let tune_city_state = cx.new(|cx| {
            InputState::new(&mut *window, cx)
                .placeholder("Москва")
                .default_value(tuning.weather_city)
        });
        let telegram_token_state = cx.new(|cx| {
            InputState::new(&mut *window, cx)
                .placeholder("Токен бота от @BotFather")
                .default_value(tuning.telegram_token)
        });
        let telegram_chats_state = cx.new(|cx| {
            InputState::new(&mut *window, cx)
                .placeholder("123456789, -1001234567890")
                .default_value(tuning.telegram_chats)
        });

        let pump_logic = logic.clone();
        let pump = cx.spawn(async move |this, cx| {
            loop {
                let outcome = this.update(cx, |view, cx| {
                    pump_logic.update(cx, |state, cx_l| {
                        state.tick(cx_l);
                    });
                    // Список моделей облака обновляем сами, как только
                    // пользователь вставил свой ключ: сразу получаем
                    // перечень доступных моделей — выбрать можно из списка.
                    view.sync_api_key_models(cx);
                    // Часы в статус-баре: обновляем, когда сменилась минута.
                    let now = chrono::Local::now().format("%H:%M").to_string();
                    if view.clock != now {
                        view.clock = now;
                        cx.notify();
                    }
                    // Команда трея (показать/свернуть/выход) — одна за такт.
                    view.tray_rx.try_recv().ok()
                });
                let Ok(command) = outcome else {
                    return;
                };
                if let Some(command) = command {
                    let handle = this.read_with(&*cx, |view, _| view.window_handle);
                    if let Ok(Some(handle)) = handle {
                        let _ = handle.update(cx, |_root, window, _app| match command {
                            TrayCommand::Show => window.activate_window(),
                            TrayCommand::Hide => window.minimize_window(),
                            // Выход без аварии: ggml при завершении процесса
                            // требует, чтобы все Metal-ресурсы моделей уже были
                            // освобождены, а они живут в потоках движка и TTS и
                            // не успевают завершиться. Через app.quit() macOS
                            // уходит в NSApplication terminate → exit() → ggml
                            // падает с GGML_ASSERT и показывает «приложение
                            // завершилось аварийно». Завершаем процесс сами.
                            TrayCommand::Quit => crate::quit_now(),
                        });
                    }
                }
                cx.background_executor().timer(PUMP).await;
            }
        });

        // WGSL-фон обновляется в своём потоке; здесь только следим за
        // номером кадра и просим перерисовку, когда картинка действительна
        // новая. Без этого окно не узнает, что пора показать свежий кадр.
        let shader = cx.spawn(async move |this, cx| {
            let mut last = 0u64;
            let mut last_sprites = 0u64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                // Смотрим и на фон, и на пекарню спрайтов: видимость
                // спрайтов не должна зависеть от живости фонового потока.
                let generation = crate::shader3d::generation();
                let sprites = crate::shader_sprite::generation();
                if generation == last && sprites == last_sprites {
                    continue;
                }
                last = generation;
                last_sprites = sprites;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });

        let boot = cx.spawn(async move |this, cx| {
            // Барьер готовности: не показываем первый кадр, пока пекарня
            // не испечёт кольцо и иконки. Иначе они проявятся позже.
            // Страховка по времени: если пекарня не поднялась, ждать
            // бесконечно нельзя — интерфейс всё равно должен открыться.
            let mut waited = 0u32;
            loop {
                if crate::shader_sprite::pending_count() == 0 {
                    break;
                }
                if waited >= 200 {
                    eprintln!("⚠️  спрайты не испеклись за 4 с — рисуем как есть");
                    break;
                }
                waited += 1;
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }
            let mut t = 0.0f32;
            loop {
                cx.background_executor().timer(FRAME).await;
                t = (t + 0.008 / 0.44).min(1.0);
                let done = this
                    .update(cx, |state, cx| {
                        state.seed = ease_out_back(t);
                        cx.notify();
                        t >= 1.0
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }

            let _ = this.update(cx, |state, cx| {
                state.seed = 1.0;
                state.stage = Stage::Charge;
                cx.notify();
            });

            // Кольцо загрузки: ждём реального запекания 3D-реактора и
            // показываем настоящий прогресс, а не счётчик в вакуум.
            let mut spin = 0.0f32;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                spin = (spin + 0.035) % 1.0;
                let finished = core3d::is_finished();
                let progress = core3d::progress();
                let done = this
                    .update(cx, |state, cx| {
                        state.spin = spin;
                        state.progress = if finished { 100 } else { progress };
                        cx.notify();
                        finished
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }

            cx.background_executor()
                .timer(Duration::from_millis(240))
                .await;
            let _ = this.update(cx, |state, cx| {
                state.stage = Stage::Bloom;
                cx.notify();
            });

            let mut b = 0.0f32;
            loop {
                cx.background_executor().timer(FRAME).await;
                b = (b + 0.008 / 0.72).min(1.0);
                let done = this
                    .update(cx, |state, cx| {
                        state.bloom = ease_in_out_cubic(b);
                        state.reveal = ease_out_cubic(((b - 0.42) / 0.58).clamp(0.0, 1.0));
                        cx.notify();
                        b >= 1.0
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }

            let _ = this.update(cx, |state, cx| {
                state.stage = Stage::Ready;
                state.bloom = 1.0;
                state.reveal = 1.0;
                cx.notify();
            });
        });

        Self {
            logic,
            focus_handle,
            stage: Stage::Seed,
            seed: 0.0,
            progress: 0,
            spin: 0.0,
            bloom: 0.0,
            reveal: 0.0,
            sheet: Sheet::None,
            sheet_t: 0.0,
            sheet_target: 0.0,
            hover_chip: 0.0,
            hover_chip_target: 0.0,
            pulse: 1.0,
            veil: 0.0,
            warm_w: 0.,
            warm_h: 0.,
            warm_dpr: 1.,
            warm_at: None,
            veil_on: false,
            pressed: None,
            reactor_blend: 0.0,
            breath: 0.0,
            chat_input_state,
            qwen_open: false,
            extra_open: false,
            api_open: false,
            api_preset: preset,
            api_base_state,
            api_key_state,
            api_model: model,
            api_models: Vec::new(),
            api_models_open: false,
            api_models_key: String::new(),
            api_models_pending: false,
            micro_running: false,
            tray_rx,
            window_handle: None,
            clock: String::new(),
            drag_pending: false,
            first_run,
            setup_step: SetupStep::Name,
            name_state,
            tune_city_state,
            telegram_token_state,
            telegram_chats_state,
            _boot: boot,
            _pump: pump,
            _micro: Task::ready(()),
            _shader: shader,
        }
    }

    fn set_sheet(&mut self, sheet: Sheet, cx: &mut Context<Self>) {
        let prev = self.sheet;
        self.sheet = sheet;
        // Небо листа печём заранее: оно проявляется на переходе, а мигать
        // на переходе нечего.
        if let Some(scene) = sheet.scene() {
            crate::shader_sprite::warm_sky(scene, self.warm_w, self.warm_h, self.warm_dpr);
        }
        self.sheet_target = if sheet.is_open() { 1.0 } else { 0.0 };
        if prev != sheet {
            self.pulse = 0.0;
            if sheet.is_open() {
                self.veil = 0.0;
                self.veil_on = true;
            }
            match sheet {
                Sheet::Tasks => {
                    self.logic.update(cx, |l, cx_l| l.tasks_reload(cx_l));
                }
                Sheet::Models => {
                    self.logic.update(cx, |l, _| l.refresh_models());
                }
                Sheet::Settings => {
                    self.logic.update(cx, |l, _| l.refresh_voices());
                }
                _ => {}
            }
        }
        self.kick_micro(cx);
        cx.notify();
    }

    fn toggle_sheet(&mut self, sheet: Sheet, cx: &mut Context<Self>) {
        if self.sheet == sheet {
            self.set_sheet(Sheet::None, cx);
        } else {
            self.set_sheet(sheet, cx);
        }
    }

    fn kick_micro(&mut self, cx: &mut Context<Self>) {
        if self.micro_running {
            return;
        }
        self.micro_running = true;
        let logic = self.logic.clone();
        self._micro = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FRAME).await;
                let active = this
                    .update(cx, |state, cx| {
                        let mut active = false;

                        let d = state.sheet_target - state.sheet_t;
                        if d.abs() > 0.002 {
                            state.sheet_t += d * 0.22;
                            active = true;
                        } else {
                            state.sheet_t = state.sheet_target;
                        }

                        let d = state.hover_chip_target - state.hover_chip;
                        if d.abs() > 0.002 {
                            state.hover_chip += d * 0.20;
                            active = true;
                        } else {
                            state.hover_chip = state.hover_chip_target;
                        }

                        if state.pulse < 1.0 {
                            state.pulse = (state.pulse + 0.075).min(1.0);
                            active = true;
                        }

                        if state.veil_on {
                            state.veil += 0.055;
                            if state.veil >= 1.0 {
                                state.veil = 0.0;
                                state.veil_on = false;
                            }
                            active = true;
                        }

                        let (target, breath_target) = logic.read_with(cx, |l, _| {
                            let lit = (l.voice_blend).max(l.speaking_blend * 0.85).clamp(0.0, 1.0);
                            let br = (l.audio_smooth * 0.35).clamp(0.0, 1.0);
                            (lit, br)
                        });

                        let d = target - state.reactor_blend;
                        if d.abs() > 0.002 {
                            state.reactor_blend += d * 0.18;
                            active = true;
                        } else {
                            state.reactor_blend = target;
                        }

                        let d = breath_target - state.breath;
                        if d.abs() > 0.002 {
                            state.breath += d * 0.12;
                            active = true;
                        } else {
                            state.breath = breath_target;
                        }
                        // Голос заставляет WGSL-сцену дышать: сетка и ядро
                        // пульсируют в такт речи, а не живут сами по себе.
                        crate::shader3d::set_energy(state.breath.max(0.0));

                        if active {
                            cx.notify();
                        }
                        active
                    })
                    .unwrap_or(false);
                if !active {
                    break;
                }
            }
            let _ = this.update(cx, |state, _| state.micro_running = false);
        });
    }

    fn snapshot(&self, cx: &Context<Self>) -> VoiceSnapshot {
        self.logic.read_with(cx, |l, _| VoiceSnapshot {
            listening: l.listening,
            processing: l.processing,
            speaking: l.speaking,
            mic_granted: l.mic_granted,
            paused: l.status.paused,
            engine_running: l.status.engine_running,
            transcript: l.transcript.clone(),
            streaming: l.streaming.clone(),
            last_error: l.last_error.clone(),
            llm_status: l.status.llm_status.clone(),
            tts_ready: l.status.tts_ready,
            download: l.download.clone(),
        })
    }

    fn skin(&self, cx: &Context<Self>) -> Skin {
        skin(cx.theme())
    }

    fn state_or_bake_label() -> String {
        core3d::state_label().unwrap_or_else(|| "Инициализация реактора…".into())
    }

    // ── Seed ────────────────────────────────────────────────────────────

    fn render_seed(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let viewport = window.viewport_size();
        let w = viewport.width.as_f32().max(1.);
        let h = viewport.height.as_f32().max(1.);

        // Диаметр круга загрузки: настоящий круг на любой стадии, а не
        // «скруглённый квадрат», меняющий форму по ходу анимации.
        let diameter = (w.min(h) * 0.44).clamp(150.0, 292.0);
        let bloom = self.bloom;

        // Seed — круг растёт от нуля; Bloom — раскрывается ореолом на весь
        // экран и растворяется.
        let dial = diameter * self.seed.max(0.0);
        let diagonal = (w * w + h * h).sqrt() * 1.3;
        let halo_size = dial + (diagonal - dial) * bloom;
        let halo_radius = halo_size * 0.5 * (1.0 - bloom);
        let shell_opacity = 1.0 - smoothstep(0.26, 0.86, bloom);
        let dial_left = (w - dial) * 0.5;
        let dial_top = (h - dial) * 0.5;

        let aura = div()
            .absolute()
            .left(px((w - halo_size) * 0.5))
            .top(px((h - halo_size) * 0.5))
            .w(px(halo_size))
            .h(px(halo_size))
            .rounded(px(halo_radius))
            .opacity(shell_opacity)
            .bg(linear_gradient(
                180.,
                linear_color_stop(s.accent, 0.)
                    .opacity(0.05 + 0.18 * (self.progress as f32 / 100.0)),
                linear_color_stop(s.accent, 1.).opacity(0.),
            ));

        // Стеклянный диск-круг.
        let shell = div()
            .absolute()
            .left(px(dial_left))
            .top(px(dial_top))
            .w(px(dial))
            .h(px(dial))
            .rounded_full()
            .bg(s.glass)
            .opacity(shell_opacity)
            .border_1()
            .border_color(s.hairline)
            .shadow(Tokens::panel_shadow());

        // Кольцо прогресса: та же геометрия, что и у диска. Рисует
        // WGSL-шейдер, поэтому дуга гладкая на любом размере.
        let ring = div()
            .absolute()
            .left(px(dial_left))
            .top(px(dial_top))
            .w(px(dial))
            .h(px(dial))
            .opacity(shell_opacity)
            .child(shader_sprite::ring(
                self.progress,
                s.accent_light,
                s.accent,
                s.fg.opacity(0.14),
                dial,
            ));

        // Бегущая точка по кольцу: позиция считается на лету, поэтому растр
        // не перерисовывается на каждом кадре.
        let ring_radius = dial * 0.5 * (RING_RADIUS / 120.0);
        let angle = self.spin * std::f32::consts::TAU;
        let dot_x = dial_left + dial * 0.5 + ring_radius * angle.cos();
        let dot_y = dial_top + dial * 0.5 + ring_radius * angle.sin();
        let sweep = div()
            .absolute()
            .left(px(dot_x - 3.0))
            .top(px(dot_y - 3.0))
            .size(px(6.0))
            .rounded(px(0.))
            .bg(s.accent_light)
            .opacity(shell_opacity)
            .shadow(Tokens::glow(s.accent, 0.85, 12.));

        let percent = div()
            .font_family(Tokens::MONO)
            .text_size(rems(2.2))
            .line_height(relative(1.))
            .font_weight(FontWeight::BOLD)
            .text_color(s.accent)
            .child(format!("[{}%]", self.progress.min(100)));

        let caption = div()
            .max_w(px(dial * 0.58))
            .font_family(Tokens::MONO)
            .text_size(px(10.5))
            .line_height(relative(1.25))
            .text_center()
            .text_color(s.muted)
            .child(Self::state_or_bake_label().to_uppercase());

        // Процент и подпись — отдельным слоем, отцентрованным по кругу:
        // раньше текст выдавливался из-под кольца наружу.
        let inner = v_flex()
            .absolute()
            .left(px(dial_left))
            .top(px(dial_top))
            .w(px(dial))
            .h(px(dial))
            .items_center()
            .justify_center()
            .gap(px(5.))
            .opacity(shell_opacity)
            .child(percent)
            .child(caption);

        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .child(aura)
            .child(shell)
            .child(ring)
            .child(sweep)
            .child(inner)
            .into_any_element()
    }

    /// Блок «НАДО СКАЧАТЬ»: чего не хватает для работы и кнопка
    /// «Скачать» у каждой позиции.
    ///
    /// Показывается поверх сцены, когда моделей на диске нет. Приложение
    /// при этом работает: текстовый ввод, чат и задачи доступны сразу, а
    /// голос и распознавание включатся, как только модели скачаны.
    fn render_missing_models(&self, snap: &VoiceSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let (missing, hidden) = self
            .logic
            .read_with(cx, |l, _| (l.missing.clone(), l.missing_hidden));
        if missing.is_empty() || hidden {
            return div().into_any_element();
        }

        // Крестик в углу блока: убирает его с экрана, чтобы не мешал сцене.
        // Блок вернётся сам, если появится новая недостающая модель; вручную
        // открыть его можно всегда — лист «Модели» или мастер первого запуска.
        let close = ghost_button("close-missing", &s)
            .small()
            .icon(AppIcon::Close.view(12., s.muted))
            .accessibility_label("Закрыть список недостающих моделей")
            .on_click(cx.listener(|this, _, _, cx| {
                this.logic.update(cx, |l, _| l.hide_missing());
                cx.notify();
            }));

        let rows = missing.iter().map(|m| {
            let name = m.name.clone();
            let kind = m.kind.clone();
            let button = accent_button(SharedString::from(format!("miss-{}", m.name)), &s)
                .small()
                .label("Скачать")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.logic.update(cx, |l, _| {
                        if kind == "llm" {
                            l.download_llm_model(&name);
                        } else {
                            l.download_speech_model(&name);
                        }
                    });
                    cx.notify();
                }));

            h_flex()
                .w_full()
                .items_center()
                .gap(px(8.))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(1.))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.fg)
                                .child(m.title.clone()),
                        )
                        .child(
                            div()
                                .font_family(Tokens::MONO)
                                .text_size(px(9.))
                                .text_color(s.muted)
                                .child(format!("{} МБ", m.size_mb)),
                        ),
                )
                .child(button)
        });

        // Общий прогресс — под списком, чтобы не спорить с кнопкой.
        let progress = snap.download.as_ref().map(|(what, pct)| {
            v_flex()
                .w_full()
                .gap(px(4.))
                .child(
                    div()
                        .font_family(Tokens::MONO)
                        .text_size(px(9.))
                        .text_color(s.accent)
                        .child(format!("{what} — {pct}%")),
                )
                .child(pixel_progress(*pct as f32 / 100., &s))
        });

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .px(px(16.))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(380.))
                    .gap(px(9.))
                    .px(px(14.))
                    .py(px(13.))
                    .rounded(px(Tokens::RADIUS_MD))
                    .bg(s.glass)
                    .border_1()
                    .border_color(s.hairline_strong)
                    .shadow(Tokens::pixel_shadow(0.72))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .font_family(Tokens::MONO)
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(s.accent)
                                    .child("НАДО СКАЧАТЬ"),
                            )
                            .child(div().flex_1())
                            .child(close),
                    )
                    .child(
                        div()
                            .font_family(Tokens::MONO)
                            .text_size(px(9.))
                            .line_height(relative(1.35))
                            .text_color(s.muted)
                            .child("Без этого Джарвис работает частично. Скачай нужное — и всё включится."),
                    )
                    .children(rows)
                    .when_some(progress, |el, item| el.child(item)),
            )
            .into_any_element()
    }

    // ── Голосовая сцена ─────────────────────────────────────────────────

    fn render_voice_stage(
        &self,
        layout: Layout,
        snap: &VoiceSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.skin(cx);
        let reactor_size = layout.reactor * (1.0 + 0.03 * self.breath);
        let halo_size = reactor_size * 1.22;
        let halo_opacity = 0.40 + 0.35 * self.reactor_blend + 0.12 * self.breath;
        let quiet_opacity = 1.0 - self.reactor_blend;
        let lit_opacity = self.reactor_blend;
        let (label, hint) = self.describe_state(snap);

        // Ореол — мягкое радиальное свечение из WGSL-шейдера. Оно
        // отделяет тёмный низ корпуса реактора от тёмного фона: без
        // ореола нижняя четверть реактора «теряется».
        let halo = div()
            .absolute()
            .left(px((reactor_size - halo_size) * 0.5))
            .top(px((reactor_size - halo_size) * 0.5))
            .w(px(halo_size))
            .h(px(halo_size))
            .opacity(halo_opacity)
            .child(shader_sprite::glow(s.accent_light, halo_size));

        // Без круглой маски и без overflow_hidden: кадр прозрачный, модель не режется.
        let quiet = div().absolute().inset_0().opacity(quiet_opacity).child(
            img(core3d::source(false))
                .size_full()
                .object_fit(ObjectFit::Contain),
        );

        let lit = div().absolute().inset_0().opacity(lit_opacity).child(
            img(core3d::source(true))
                .size_full()
                .object_fit(ObjectFit::Contain),
        );

        let reactor = div()
            .relative()
            .w(px(reactor_size))
            .h(px(reactor_size))
            .child(halo)
            .child(quiet)
            .child(lit);

        let headline = div()
            .font_family(Tokens::MONO)
            .text_size(px(layout.label))
            .line_height(relative(1.05))
            .font_weight(FontWeight::BOLD)
            .text_color(s.fg)
            .text_center()
            .child(label.to_uppercase());

        let hint_line = div()
            .max_w(rems(30.))
            .font_family(Tokens::MONO)
            .text_size(px(10.))
            .text_center()
            .text_color(s.muted)
            .child(hint.clone());

        // В «телефонном» режиме док не нужен: внизу висит панель вкладок.
        let dock = if layout.phone {
            None
        } else {
            Some(self.render_dock(layout, snap, cx))
        };

        let mut stage = v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap(rems(layout.gap))
            .px(rems(1.5))
            .pt(rems(layout.pad_top))
            .pb(rems(layout.pad_bottom))
            .child(reactor)
            .child(headline)
            .when(!hint.is_empty(), |this| this.child(hint_line));

        if let Some(dock) = dock {
            stage = stage.child(dock);
        }

        stage.into_any_element()
    }

    fn describe_state(&self, snap: &VoiceSnapshot) -> (String, String) {
        if !snap.mic_granted {
            return (
                "Нет доступа к микрофону".into(),
                "Откройте настройки и разрешите доступ к микрофону.".into(),
            );
        }
        if let Some(err) = &snap.last_error {
            return ("Ошибка".into(), shorten(err, 120));
        }
        if snap.paused {
            return (
                "Пауза".into(),
                "Прослушивание остановлено. Нажмите микрофон, чтобы продолжить.".into(),
            );
        }
        if !snap.streaming.is_empty() {
            return ("Отвечаю".into(), shorten(&snap.streaming, 96));
        }
        if snap.speaking {
            return ("Говорю".into(), "Ассистент озвучивает ответ.".into());
        }
        if snap.processing {
            return ("Думаю".into(), "Обрабатываю запрос.".into());
        }
        if snap.listening {
            return (
                "Слушаю".into(),
                "Скажите «эй Джарвис» или нажмите «Чат», чтобы написать.".into(),
            );
        }
        if !snap.transcript.is_empty() {
            return (shorten(&snap.transcript, 42), String::new());
        }
        // «Загружаю модель» показываем только при живом движке: без него
        // (JARVIS_NO_ENGINE=1) llm_status навсегда «loading» и честнее
        // сказать «Готов», чем вечно обещать загрузку.
        match (snap.engine_running, snap.llm_status.as_str()) {
            (true, "loading") => (
                "Загружаю модель".into(),
                "Это может занять несколько секунд.".into(),
            ),
            (true, "missing") => (
                "Модель не скачана".into(),
                "Откройте Настройки → Модели и нажмите «Скачать».".into(),
            ),
            (true, "failed") => (
                "Модель не загрузилась".into(),
                "Откройте настройки, чтобы перезагрузить LLM.".into(),
            ),
            _ => (
                "Готов".into(),
                "Скажите «эй Джарвис» или откройте чат.".into(),
            ),
        }
    }

    // ── Сцена ───────────────────────────────────────────────────────────

    const DECK_ASPECT: f32 = 260. / 1600.;

    fn render_scene(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let viewport = window.viewport_size();
        let w = viewport.width.as_f32().max(1.);
        let h = viewport.height.as_f32().max(1.);
        // Небо и дек рисует WGSL-шейдер: те же звёзды, туманности и
        // перспективная сетка, что были в SVG-сценах.
        let sky = shader_sprite::sky(Scene::Reactor, w, h);
        let deck = shader_sprite::deck(w, w * Self::DECK_ASPECT);
        let sheet_t = ease_out_cubic(self.sheet_t);
        let sheet_sky = self.sheet.scene().map(|scene| shader_sprite::sky(scene, w, h));

        let top_veil = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(180.))
            .bg(linear_gradient(
                180.,
                linear_color_stop(gpui_kit::black(), 0.).opacity(0.70),
                linear_color_stop(gpui_kit::black(), 1.).opacity(0.),
            ));

        let bottom_veil = div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(280.))
            .bg(linear_gradient(
                180.,
                linear_color_stop(gpui_kit::black(), 0.).opacity(0.),
                linear_color_stop(gpui_kit::black(), 1.).opacity(0.92),
            ));

        let dim = div()
            .absolute()
            .inset_0()
            .bg(s.scrim)
            .opacity(sheet_t * 0.35);

        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .w(px(w))
                    .h(px(h))
                    .child(sky),
            )
            .when_some(sheet_sky, |el, image| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .w(px(w))
                        .h(px(h))
                        .opacity(sheet_t * 0.9)
                        .child(image),
                )
            })
            .child(
                // Живой WGSL-фон: неоновый пол, голограмма и дождь. Лежит
                // поверх неба, но под полом сцены и вуалями, чтобы не
                // перебивать реактор и текст.
                img(crate::shader3d::source())
                    .absolute()
                    .inset_0()
                    .w(px(w))
                    .h(px(h))
                    .object_fit(ObjectFit::Fill)
                    .opacity(0.52),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .w(px(w))
                    .h(px(w * Self::DECK_ASPECT))
                    .child(deck),
            )
            .child(top_veil)
            .child(bottom_veil)
            .when(sheet_t > 0.001, |el| el.child(dim))
            .into_any_element()
    }

    fn render_brand_bar(
        &self,
        snap: &VoiceSnapshot,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.skin(cx);

        let version = div()
            .font_family(Tokens::MONO)
            .text_size(px(9.5))
            .text_color(s.muted)
            .px(px(6.))
            .py(px(2.))
            .rounded(px(Tokens::RADIUS_XS))
            .bg(s.fg.opacity(0.06))
            .border_1()
            .border_color(s.hairline)
            .child(format!("[v{}]", env!("CARGO_PKG_VERSION")));

        let status = self.render_status_line(snap, &s, compact);

        h_flex()
            .id(SharedString::from("brand-bar"))
            .window_control_area(WindowControlArea::Drag)
            .w_full()
            .items_center()
            .gap(px(9.))
            .pl(px(84.))
            .pr(px(22.))
            .py(px(13.))
            // Широкая панель — тоже зона перетаскивания окна.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, _| {
                    this.drag_begin(window);
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.drag_move(event, window, cx);
            }))
            .child(AppIcon::Core.view(17., s.accent))
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(12.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(s.accent)
                    .child(">"),
            )
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(12.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(s.accent)
                    .child("J.A.R.V.I.S"),
            )
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(12.))
                    .text_color(s.accent.opacity(0.55))
                    .child("_"),
            )
            .when(!compact, |this| this.child(version))
            .child(div().flex_1())
            .child(status)
            .into_any_element()
    }

    /// Цвета индикаторов системы: движок, микрофон, голос, wake-слово.
    fn status_colors(&self, snap: &VoiceSnapshot, s: &Skin) -> [Hsla; 4] {
        [
            if snap.engine_running {
                s.success
            } else {
                s.danger
            },
            if snap.mic_granted {
                s.secondary
            } else {
                s.danger
            },
            if snap.tts_ready {
                s.success
            } else {
                s.fg.opacity(0.45)
            },
            if snap.listening {
                s.secondary
            } else {
                s.fg.opacity(0.45)
            },
        ]
    }

    /// Верхняя панель «телефонного» режима: логотип, индикаторы системы и
    /// часы. Вся панель работает зоной перетаскивания окна.
    fn render_phone_status_bar(&self, snap: &VoiceSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let colors = self.status_colors(snap, &s);

        let dots = h_flex()
            .items_center()
            .gap(px(5.))
            .children(colors.iter().map(|color| {
                div()
                    .size(px(5.))
                    .rounded(px(0.))
                    .bg(*color)
                    .border_1()
                    .border_color(color.opacity(0.8))
                    .shadow(Tokens::glow(*color, 0.55, 7.))
            }));

        let clock = div()
            .font_family(Tokens::MONO)
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(s.fg)
            .child(if self.clock.is_empty() {
                "--:--".to_string()
            } else {
                self.clock.clone()
            });

        h_flex()
            .id(SharedString::from("phone-status"))
            .window_control_area(WindowControlArea::Drag)
            .w_full()
            .h(px(PHONE_STATUS_H))
            .items_center()
            .gap(px(8.))
            .pl(px(84.))
            .pr(px(14.))
            // Перетаскивание: нажатие только запоминается, окно едет на
            // первом движении мыши — иначе обычный клик дёрнул бы окно.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, _| {
                    this.drag_begin(window);
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.drag_move(event, window, cx);
            }))
            .child(AppIcon::Core.view(15., s.accent))
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(10.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(s.accent)
                    .child("J.A.R.V.I.S_"),
            )
            .child(div().flex_1())
            .child(dots)
            .child(clock)
            .into_any_element()
    }

    fn render_status_line(&self, snap: &VoiceSnapshot, s: &Skin, compact: bool) -> AnyElement {
        let colors = self.status_colors(snap, s);

        h_flex()
            .items_center()
            .gap(px(if compact { 10. } else { 16. }))
            .child(self.render_status_chip("ДВИЖОК", colors[0], compact))
            .child(self.render_status_chip("МИКРОФОН", colors[1], compact))
            .child(self.render_status_chip("ГОЛОС", colors[2], compact))
            .child(self.render_status_chip("WAKE", colors[3], compact))
            .into_any_element()
    }

    fn render_status_chip(&self, label: &str, color: Hsla, compact: bool) -> AnyElement {
        let dot = div()
            .size(px(6.))
            .rounded(px(0.))
            .bg(color)
            .border_1()
            .border_color(color.opacity(0.8))
            .shadow(Tokens::glow(color, 0.55, 7.));

        let text = div()
            .font_family(Tokens::MONO)
            .text_size(px(9.5))
            .text_color(color.opacity(0.78))
            .child(label.to_string());

        h_flex()
            .items_center()
            .gap(px(6.))
            .child(dot)
            .when(!compact, |this| this.child(text))
            .into_any_element()
    }

    // ── Док ─────────────────────────────────────────────────────────────

    fn render_dock(
        &self,
        layout: Layout,
        snap: &VoiceSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.skin(cx);
        let items = [
            (Chip::Mic, "Микрофон"),
            (Chip::Chat, "Чат"),
            (Chip::Tasks, "Задачи"),
            (Chip::Models, "Модели"),
            (Chip::Settings, "Настройки"),
        ]
        .map(|(chip, label)| self.render_dock_item(layout, chip, label, snap, cx));

        h_flex()
            .items_center()
            .gap(px(2.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(0.))
            .bg(s.glass)
            .border_2()
            .border_color(s.hairline_strong)
            .shadow(Tokens::pixel_shadow(0.72))
            .children(items)
            .into_any_element()
    }

    fn render_dock_item(
        &self,
        layout: Layout,
        chip: Chip,
        label: &'static str,
        snap: &VoiceSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.skin(cx);
        let size = layout.chip * (1.0 + 0.04 * self.hover_chip);
        // Иконка не растёт вместе с клавишей: иначе на каждом кадре
        // подъёма менялся бы её размер, а значит и растровый кадр — и
        // иконка мигала бы, пока печётся новый.
        let icon_size = (layout.chip * 0.42).round();

        let active = self.chip_active(chip, snap);
        let tone = Self::chip_tone(chip, snap, active, &s);

        // Как и во вкладках телефона: разрешение на микрофон — не
        // активность, горим только когда слушаем или на паузе.
        let engaged = match chip {
            Chip::Mic => snap.listening || snap.paused,
            _ => active,
        };

        let icon = chip_icon(chip, snap);

        let id = match chip {
            Chip::Mic => "dock-mic",
            Chip::Chat => "dock-chat",
            Chip::Tasks => "dock-tasks",
            Chip::Models => "dock-models",
            Chip::Settings => "dock-settings",
        };
        let pressed = self.pressed.as_deref() == Some(id);

        let key_bg = if engaged {
            tone.opacity(0.18)
        } else {
            s.bg.opacity(0.72)
        };
        let key_border = if engaged {
            tone.opacity(0.85)
        } else {
            s.hairline_strong
        };
        let icon_color = if engaged { tone } else { s.fg };
        let label_color = if engaged { tone } else { s.muted };
        let hover_bg = s.accent.opacity(0.10);

        // Гранёная клавиша: сверху светлее, снизу темнее, под ней — цветной
        // торец. Пульс тот же, что у WGSL-фона, поэтому док «дышит» вместе
        // с интерфейсом.
        let pulse = (crate::shader3d::time() * 1.6).sin() * 0.5 + 0.5;
        let face = linear_gradient(
            180.,
            linear_color_stop(
                if engaged {
                    tone.opacity(0.30)
                } else {
                    s.fg.opacity(0.10)
                },
                0.,
            ),
            linear_color_stop(key_bg, 1.),
        );
        let edge = if engaged {
            tone
        } else {
            Tokens::accent_dark().opacity(0.62)
        };
        let key = div()
            .w(px(size))
            .h(px(size))
            .rounded(px(0.))
            .bg(face)
            .border_2()
            .border_color(key_border)
            .flex()
            .items_center()
            .justify_center()
            .shadow(if pressed {
                Tokens::key_3d_pressed(edge, 0.16 + 0.14 * pulse)
            } else {
                Tokens::key_3d(edge, if engaged { 0.16 + 0.14 * pulse } else { 0.0 })
            })
            // Продавливание: лицо уходит вниз на глубину фаски.
            .when(pressed, |el| el.mt(px(4.)))
            .child(icon.view(icon_size, icon_color));

        let caption = div()
            .font_family(Tokens::MONO)
            .text_size(px(8.5))
            .text_color(label_color)
            .child(label.to_uppercase());

        div()
            .id(SharedString::from(id))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .px(px(10.))
            .py(px(5.))
            .rounded(px(0.))
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            // Нажатие запоминаем в состоянии: так клавиша продавливается
            // независимо от того, где именно нажали — по подписи тоже.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.pressed = Some(SharedString::from(id));
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.pressed = None;
                    cx.notify();
                }),
            )
            // Отпустили мышь мимо элемента — клавиша не должна остаться
            // продавленной.
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.pressed = None;
                    cx.notify();
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.on_chip(chip, cx);
                cx.notify();
            }))
            .child(key)
            .child(caption)
            .into_any_element()
    }

    // ── Нижняя панель вкладок (телефонный режим) ───────────────────────

    /// Нижняя панель — как в мобильном приложении: пять равных пунктов,
    /// активный подсвечен акцентом.
    fn render_tab_bar(&self, snap: &VoiceSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let items = [
            (Chip::Mic, "Микрофон"),
            (Chip::Chat, "Чат"),
            (Chip::Tasks, "Задачи"),
            (Chip::Models, "Модели"),
            (Chip::Settings, "Настройки"),
        ]
        .map(|(chip, label)| self.render_tab_item(chip, label, snap, cx));

        h_flex()
            .w_full()
            .h(px(PHONE_TABS_H))
            .items_center()
            .gap(px(2.))
            .px(px(6.))
            .pb(px(8.))
            .border_t_2()
            .border_color(s.hairline_strong)
            .bg(s.bg)
            .children(items)
            .into_any_element()
    }

    /// Пункт нижней панели: иконка в «капсуле» и подпись.
    fn render_tab_item(
        &self,
        chip: Chip,
        label: &'static str,
        snap: &VoiceSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.skin(cx);
        let active = self.chip_active(chip, snap);
        let tone = Self::chip_tone(chip, snap, active, &s);
        // Микрофон горит, только когда реально используется: слушает
        // (циан) или стоит на паузе (янтарь). Само по себе разрешение —
        // не активность: иначе вкладка всегда выглядит включённой кнопкой.
        let engaged = match chip {
            Chip::Mic => snap.listening || snap.paused,
            _ => active,
        };

        // Цвет подсветки — тот же тон, что и у состояния: пауза янтарная,
        // слушание циановое, остальные вкладки — фирменная магента.
        let engaged_tone = match chip {
            Chip::Mic => tone,
            _ => s.accent,
        };

        let pulse = (crate::shader3d::time() * 1.6).sin() * 0.5 + 0.5;
        let badge_face = linear_gradient(
            180.,
            linear_color_stop(
                if engaged {
                    engaged_tone.opacity(0.30)
                } else {
                    s.fg.opacity(0.08)
                },
                0.,
            ),
            linear_color_stop(
                if engaged {
                    engaged_tone.opacity(0.16)
                } else {
                    s.elevated
                },
                1.,
            ),
        );
        let tab_id = chip_id(chip);
        let pressed = self.pressed.as_deref() == Some(tab_id);

        let badge = div()
            .w(px(46.))
            .h(px(28.))
            .rounded(px(0.))
            .bg(badge_face)
            .border_1()
            .border_color(if engaged {
                engaged_tone.opacity(0.80)
            } else {
                s.hairline
            })
            .flex()
            .items_center()
            .justify_center()
            .when(engaged, |el| el.border_2())
            .shadow(if pressed {
                Tokens::key_3d_pressed(
                    if engaged {
                        engaged_tone
                    } else {
                        Tokens::accent_dark().opacity(0.55)
                    },
                    if engaged { 0.14 + 0.12 * pulse } else { 0.0 },
                )
            } else {
                Tokens::key_3d(
                    if engaged {
                        engaged_tone
                    } else {
                        Tokens::accent_dark().opacity(0.55)
                    },
                    if engaged { 0.14 + 0.12 * pulse } else { 0.0 },
                )
            })
            .when(pressed, |el| el.mt(px(4.)))
            .child(
                chip_icon(chip, snap)
                    .view(18., if engaged { engaged_tone } else { s.fg }),
            );

        let caption = div()
            .font_family(Tokens::MONO)
            .text_size(px(8.5))
            .text_color(if engaged { tone } else { s.muted })
            .child(label.to_uppercase());

        div()
            .id(SharedString::from(tab_id))
            .flex_1()
            // Без display:flex items_center не работает: иконка и подпись
            // липли к левому краю ячейки вместо центрирования.
            .flex()
            .flex_col()
            .items_center()
            .gap(px(3.))
            .py(px(4.))
            .cursor_pointer()
            .hover(|style| style.bg(s.accent.opacity(0.08)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.pressed = Some(SharedString::from(tab_id));
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.pressed = None;
                    cx.notify();
                }),
            )
            // Отпустили мышь мимо элемента — вкладка не должна остаться
            // продавленной.
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.pressed = None;
                    cx.notify();
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.on_chip(chip, cx);
                cx.notify();
            }))
            .child(badge)
            .child(caption)
            .into_any_element()
    }

    /// Активен ли пункт навигации.
    fn chip_active(&self, chip: Chip, snap: &VoiceSnapshot) -> bool {
        match chip {
            Chip::Mic => snap.paused,
            Chip::Chat => self.sheet == Sheet::Chat,
            Chip::Tasks => self.sheet == Sheet::Tasks,
            Chip::Models => self.sheet == Sheet::Models,
            Chip::Settings => self.sheet == Sheet::Settings,
        }
    }

    /// Цвет пункта навигации: состояние системы или акцент активного пункта.
    fn chip_tone(chip: Chip, snap: &VoiceSnapshot, active: bool, s: &Skin) -> Hsla {
        match chip {
            Chip::Mic => {
                if !snap.mic_granted {
                    s.danger
                } else if snap.paused {
                    s.amber
                } else if snap.listening {
                    s.secondary
                } else {
                    s.fg
                }
            }
            _ => {
                if active {
                    s.accent
                } else {
                    s.fg
                }
            }
        }
    }

    /// Нажатие в зоне перетаскивания: запоминаем, что окно можно везти.
    /// Сам переезд стартует на первом движении (см. drag_move): вызов
    /// start_window_move прямо в mouse-down на macOS не даёт системного
    /// драга, а зона помечена WindowControlArea::Drag — двойной клик по ней
    /// разворачивает окно штатно.
    fn drag_begin(&mut self, _window: &mut Window) {
        self.drag_pending = true;
    }

    /// Движение мыши: первое же движение с зажатой кнопкой уводит окно.
    fn drag_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.drag_pending {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag_pending = false;
            return;
        }
        self.drag_pending = false;
        // Гасим активный драг GPUI (например, выделение текста), иначе
        // системный перенос окна не начнётся.
        cx.stop_active_drag(window);
        window.start_window_move();
    }

    /// Действие пункта навигации: микрофон или переключение листа.
    fn on_chip(&mut self, chip: Chip, cx: &mut Context<Self>) {
        match chip {
            Chip::Mic => {
                self.logic.update(cx, |l, _| {
                    if !l.mic_granted {
                        l.mic_request();
                    } else {
                        let p = !l.status.paused;
                        l.status.paused = p;
                        l.set_paused(p);
                    }
                });
            }
            Chip::Chat => self.toggle_sheet(Sheet::Chat, cx),
            Chip::Tasks => self.toggle_sheet(Sheet::Tasks, cx),
            Chip::Models => self.toggle_sheet(Sheet::Models, cx),
            Chip::Settings => self.toggle_sheet(Sheet::Settings, cx),
        }
    }

    // ── Лист ────────────────────────────────────────────────────────────

    fn render_sheet(
        &self,
        window: &mut Window,
        snap: &VoiceSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.sheet == Sheet::None && self.sheet_t < 0.001 {
            return div().into_any_element();
        }

        let s = self.skin(cx);
        let viewport = window.viewport_size();
        let layout = Layout::for_window(
            viewport.width.as_f32().max(1.),
            viewport.height.as_f32().max(1.),
        );
        let phone = layout.phone;
        let pad = if phone { 16. } else { 20. };
        let t = ease_out_cubic(self.sheet_t);
        let offset = (1.0 - t) * 140.0;
        // В телефонном режиме лист — полноэкранная страница: она выезжает
        // снизу целиком, поэтому ход анимации равен высоте окна.
        let slide = (1.0 - t) * viewport.height.as_f32();

        let (n_turns, n_tasks, n_done, n_models, n_installed) = self.logic.read_with(cx, |l, _| {
            (
                l.turns.len(),
                l.tasks.len(),
                l.tasks.iter().filter(|t| t.done).count(),
                l.models.len(),
                l.models.iter().filter(|m| m.installed).count(),
            )
        });

        let subtitle = match self.sheet {
            Sheet::Chat => format!("{n_turns} сообщений"),
            Sheet::Tasks => format!("{n_done}/{n_tasks} выполнено"),
            Sheet::Models => format!("{n_installed}/{n_models} установлено"),
            Sheet::Settings => "состояние систем".to_string(),
            Sheet::None => String::new(),
        };

        let body: AnyElement = match self.sheet {
            Sheet::Chat => self.render_chat_body(snap, cx),
            Sheet::Tasks => self.render_tasks_body(cx),
            Sheet::Models => self.render_models_body(window, cx),
            Sheet::Settings => self.render_settings_body(snap, cx),
            Sheet::None => div().into_any_element(),
        };

        let content: AnyElement = if self.sheet == Sheet::Chat {
            let scroll = div()
                .id("chat-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(pad))
                .py(px(12.))
                .child(body);

            let input_bar = div()
                .px(px(pad))
                .pt(px(8.))
                .pb(px(14.))
                .border_t_1()
                .border_color(s.hairline)
                .child(self.render_chat_input(window, cx));

            v_flex()
                .flex_1()
                .min_h_0()
                .child(scroll)
                .child(input_bar)
                .into_any_element()
        } else {
            div()
                .id("sheet-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(pad))
                .py(px(12.))
                .child(body)
                .into_any_element()
        };

        let grabber = div()
            .id("sheet-grabber")
            .w_full()
            .flex()
            .justify_center()
            .py(px(4.))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.set_sheet(Sheet::None, cx);
            }))
            .child(h_flex().gap(px(3.)).children((0..3).map(|_| {
                div()
                    .w(px(12.))
                    .h(px(4.))
                    .rounded(px(0.))
                    .bg(s.muted.opacity(0.55))
            })));

        let titles = v_flex()
            .gap(px(2.))
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(14.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(s.fg)
                    .child(format!("> {}", self.sheet.title().to_uppercase())),
            )
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.5))
                    .text_color(s.muted)
                    .child(format!("// {subtitle}")),
            );

        let refresh = ghost_button("models-refresh", &s)
            .small()
            .label("Обновить")
            .on_click(cx.listener(|this, _, _, cx| {
                this.logic.update(cx, |l, _| l.refresh_models());
                cx.notify();
            }));

        let close = ghost_button("close-sheet", &s)
            .icon(AppIcon::Close.view(22., s.fg))
            .accessibility_label("Закрыть")
            .on_click(cx.listener(|this, _, _, cx| {
                this.set_sheet(Sheet::None, cx);
            }));

        // Кнопка «назад» — в телефонном режиме страница возвращается
        // на домашний экран, как в мобильном приложении.
        let back = div()
            .id(SharedString::from("sheet-back"))
            .size(px(30.))
            .rounded(px(0.))
            .border_1()
            .border_color(s.hairline_strong)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|style| style.bg(s.accent.opacity(0.12)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.set_sheet(Sheet::None, cx);
            }))
            .child(AppIcon::BracketLeft.view(18., s.fg));

        let header = h_flex()
            .w_full()
            .px(px(pad))
            .pt(px(6.))
            .pb(px(10.))
            .items_center()
            .gap(px(10.))
            .when(phone, |this| this.child(back))
            .child(self.sheet.icon().view(18., s.accent))
            .child(titles)
            .child(div().flex_1())
            .when(self.sheet == Sheet::Models, |this| this.child(refresh))
            .child(close);

        let divider = div().h(px(1.)).w_full().bg(s.hairline);

        if phone {
            // Страница выезжает снизу и останавливается над панелью вкладок:
            // навигация остаётся на месте, как в мобильном приложении.
            return v_flex()
                .absolute()
                .left_0()
                .right_0()
                .top(px(PHONE_STATUS_H + slide))
                .bottom(px(PHONE_TABS_H - slide))
                .rounded(px(0.))
                .bg(s.elevated)
                .border_2()
                .border_color(s.hairline_strong)
                .shadow(Tokens::panel_shadow())
                .pt(px(6.))
                .opacity(t)
                .child(header)
                .child(divider)
                .child(content)
                .child(hud_corners(s.accent.opacity(0.75), 18.))
                .into_any_element();
        }

        v_flex()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(-offset))
            .h(relative(0.68))
            .rounded(px(0.))
            .bg(s.elevated)
            .border_2()
            .border_color(s.hairline_strong)
            .shadow(Tokens::panel_shadow())
            .pt(px(8.))
            .opacity(t)
            .child(grabber)
            .child(header)
            .child(divider)
            .child(content)
            .into_any_element()
    }

    // ── Чат ─────────────────────────────────────────────────────────────

    fn render_chat_body(&self, snap: &VoiceSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let turns = self.logic.read_with(cx, |l, _| l.turns.clone());
        let streaming = snap.streaming.clone();
        let mut col = v_flex().w_full().gap(px(10.));

        if turns.is_empty() && streaming.is_empty() {
            col = col.child(empty_state(
                AppIcon::Terminal,
                "Пока тихо",
                "Скажите «эй Джарвис» или напишите ниже.",
                &s,
            ));
        }

        for turn in &turns {
            col = col.child(self.render_turn(turn, s));
        }

        if !streaming.is_empty() {
            let bubble = div()
                .max_w(relative(0.92))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(0.))
                .border_l_2()
                .border_color(s.secondary.opacity(0.70))
                .bg(s.secondary.opacity(0.06))
                .text_size(px(13.))
                .line_height(relative(1.45))
                .text_color(s.fg)
                .child(format!("> {streaming}▌"));

            let block = v_flex()
                .w_full()
                .items_start()
                .gap(px(4.))
                .child(role_label("ДЖАРВИС", s.secondary))
                .child(bubble);

            col = col.child(block);
        }

        col.into_any_element()
    }

    fn render_turn(&self, turn: &Turn, s: Skin) -> AnyElement {
        let (label, tone, align_end) = match turn.role {
            TurnRole::User => ("ВЫ", s.accent, true),
            TurnRole::Assistant => ("ДЖАРВИС", s.secondary, false),
            TurnRole::Note => ("СИСТЕМА", s.muted, false),
        };

        let (prefix, bubble) = match turn.role {
            TurnRole::User => (
                "$ ",
                div()
                    .bg(s.accent.opacity(0.08))
                    .border_l_2()
                    .border_color(s.accent.opacity(0.70))
                    .text_color(s.fg),
            ),
            TurnRole::Assistant => (
                "> ",
                div()
                    .bg(s.glass)
                    .border_l_2()
                    .border_color(s.secondary.opacity(0.65))
                    .text_color(s.fg),
            ),
            TurnRole::Note => (
                "// ",
                div()
                    .bg(s.elevated)
                    .border_l_2()
                    .border_color(s.muted.opacity(0.50))
                    .text_color(s.muted),
            ),
        };

        let bubble = bubble
            .px(px(12.))
            .py(px(8.))
            .rounded(px(0.))
            .text_size(px(13.))
            .line_height(relative(1.45))
            .child(format!("{prefix}{}", turn.text));

        let block = v_flex()
            .max_w(relative(0.92))
            .items_start()
            .gap(px(4.))
            .child(role_label(label, tone))
            .child(bubble);

        if align_end {
            h_flex()
                .w_full()
                .justify_end()
                .child(block)
                .into_any_element()
        } else {
            h_flex().w_full().child(block).into_any_element()
        }
    }

    fn render_chat_input(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let focused = self
            .chat_input_state
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let text = self.chat_input_state.read(cx).value().to_string();
        let send_enabled = !text.trim().is_empty();

        let border = if focused { s.accent } else { s.hairline_strong };

        let send_button = accent_button("send-chat", &s)
            .small()
            .label("ОТПРАВИТЬ")
            .on_click(cx.listener(|this, _, window, cx| {
                this.send_chat(window, cx);
            }));

        // Само поле — Input из кита без собственной рамки: оформление
        // (терминальная подложка, рамка, кольцо фокуса) рисует подложка.
        let prompt = div()
            .font_family(Tokens::MONO)
            .text_size(px(13.))
            .font_weight(FontWeight::BOLD)
            .text_color(s.accent)
            .child(">");

        let row = h_flex()
            .gap(px(8.))
            .items_center()
            .child(prompt)
            .child(
                Input::new(&self.chat_input_state)
                    .appearance(false)
                    .bordered(false)
                    .w_full()
                    .aria_label("Сообщение Джарвису"),
            )
            .when(send_enabled, move |this| this.child(send_button));

        let input = div()
            .id("chat-input")
            .w_full()
            .px(px(10.))
            .py(px(8.))
            .rounded(px(0.))
            .bg(s.elevated)
            .border_2()
            .border_color(border)
            .when(focused, |el| el.shadow(Tokens::focus_ring(s.accent)))
            .cursor_text()
            // Клик по подложке мимо текста тоже ставит фокус в поле.
            .on_click(cx.listener(|this, _, window, cx| {
                let handle = this.chat_input_state.read(cx).focus_handle(cx);
                handle.focus(window, cx);
            }))
            .child(row);

        let hint = div()
            .font_family(Tokens::MONO)
            .text_size(px(9.))
            .text_color(s.faint)
            .child("Enter — отправить · Esc — закрыть");

        v_flex()
            .gap(px(6.))
            .child(input)
            .when(focused, |this| this.child(hint))
            .into_any_element()
    }

    /// Отправить текст из поля чата движку и очистить поле.
    fn send_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.chat_input_state.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.logic.update(cx, |l, _| l.send_chat(&text));
        self.chat_input_state
            .update(cx, |st, cx| st.replace_all("", window, cx));
        cx.notify();
    }

    // ── Задачи ──────────────────────────────────────────────────────────

    fn render_tasks_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let tasks: Vec<TaskRow> = self.logic.read_with(cx, |l, _| l.tasks.clone());
        let total = tasks.len();
        let done = tasks.iter().filter(|t| t.done).count();
        let mut col = v_flex().w_full().gap(px(8.));

        if tasks.is_empty() {
            col = col.child(empty_state(
                AppIcon::TaskList,
                "Задач пока нет",
                "Список синхронизируется с tasks.md.",
                &s,
            ));
        } else {
            let progress = done as f32 / total as f32;

            let summary_head = h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_family(Tokens::MONO)
                        .text_size(px(10.))
                        .text_color(s.muted)
                        .child("ПРОГРЕСС"),
                )
                .child(
                    div()
                        .font_family(Tokens::MONO)
                        .text_size(px(10.))
                        .text_color(s.accent)
                        .child(format!("{done}/{total}")),
                );

            let bar = pixel_progress(progress, &s);

            let summary = v_flex()
                .w_full()
                .gap(px(8.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(Tokens::RADIUS_MD))
                .bg(s.glass)
                .border_1()
                .border_color(s.hairline)
                .child(summary_head)
                .child(bar);

            col = col.child(summary);

            let mut ordered: Vec<&TaskRow> = tasks.iter().filter(|t| !t.done).collect();
            ordered.extend(tasks.iter().filter(|t| t.done));

            for task in ordered {
                let id = task.id;
                let is_done = task.done;
                let label = task.text.clone();

                let check_border = if is_done { s.accent } else { s.hairline_strong };
                let check_bg = if is_done { s.accent } else { s.elevated };

                let checkbox = div()
                    .id(SharedString::from(format!("task-{id}")))
                    .w(px(20.))
                    .h(px(20.))
                    .rounded(px(0.))
                    .border_2()
                    .border_color(check_border)
                    .bg(check_bg)
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|style| style.border_color(s.accent))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.logic.update(cx, |l, cx_l| {
                            l.tasks_set_done(id, !is_done, cx_l);
                        });
                        cx.notify();
                    }))
                    .when(is_done, |this| this.child(AppIcon::OkMark.view(12., s.bg)));

                let text_color = if is_done { s.muted } else { s.fg };
                let label_el = div()
                    .flex_1()
                    .text_size(px(13.))
                    .line_height(relative(1.4))
                    .text_color(text_color)
                    .child(label);

                let remove = danger_button(SharedString::from(format!("del-task-{id}")), &s)
                    .icon(AppIcon::Close.view(16., s.danger))
                    .accessibility_label("Удалить задачу")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.logic.update(cx, |l, cx_l| {
                            l.tasks_remove(id, cx_l);
                        });
                        cx.notify();
                    }));

                let card = h_flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(Tokens::RADIUS_MD))
                    .bg(s.glass)
                    .border_1()
                    .border_color(s.hairline)
                    .opacity(if is_done { 0.7 } else { 1.0 })
                    .child(checkbox)
                    .child(label_el)
                    .child(remove);

                col = col.child(card);
            }
        }

        let open_file = ghost_button("open-tasks-file", &s)
            .small()
            .label("Открыть tasks.md")
            .on_click(cx.listener(|this, _, _, cx| {
                this.logic.update(cx, |l, _| l.tasks_open());
            }));

        let footer = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .pt(px(8.))
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.faint)
                    .child("Файл: tasks.md"),
            )
            .child(open_file);

        col.child(footer).into_any_element()
    }

    // ── Модели ──────────────────────────────────────────────────────────

    fn render_models_body(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let models = self.logic.read_with(cx, |l, _| l.models.clone());
        let download = self.logic.read_with(cx, |l, _| l.download.clone());

        let mut col = v_flex().w_full().gap(px(10.));

        col = col.child(self.render_llm_source(cx));
        col = col.child(self.render_models_actions(cx));

        if models.is_empty() {
            col = col.child(empty_state(
                AppIcon::NeuralCore,
                "Каталог пуст",
                "Нажмите «Обновить», чтобы загрузить список моделей.",
                &s,
            ));
        }

        // Локальные модели мозга из семейства Qwen3.5 — их десяток, и по
        // одной карточке на каждую список превращается в шум. Поэтому они
        // лежат в свёрнутой группе и раскрываются по клику.
        let qwen: Vec<&ModelCard> = models
            .iter()
            .filter(|m| m.kind == "llm" && is_qwen_family(&m.name))
            .collect();
        let extra: Vec<&ModelCard> = models
            .iter()
            .filter(|m| m.kind == "llm" && !is_qwen_family(&m.name))
            .collect();
        let speech: Vec<&ModelCard> = models.iter().filter(|m| m.kind == "asr").collect();
        let voice: Vec<&ModelCard> = models.iter().filter(|m| m.kind == "tts").collect();

        if !qwen.is_empty() {
            col = col.child(self.render_model_group(
                ModelGroup::Qwen,
                "Qwen3.5",
                &format!("{} · локальные веса", kind_label("llm")),
                qwen.len(),
                &qwen,
                cx,
            ));
        }
        if !extra.is_empty() {
            col = col.child(self.render_model_group(
                ModelGroup::Extra,
                "Другие модели",
                &format!("{} · прочие веса", kind_label("llm")),
                extra.len(),
                &extra,
                cx,
            ));
        }
        if !speech.is_empty() {
            col =
                col.child(self.render_section_head("asr", "Распознавание речи", speech.len(), cx));
            let mut group = v_flex().w_full().gap(px(6.));
            for m in &speech {
                group = group.child(self.render_model_card(m, cx));
            }
            col = col.child(group);
        }
        if !voice.is_empty() {
            col = col.child(self.render_section_head("tts", "Озвучка", voice.len(), cx));
            let mut group = v_flex().w_full().gap(px(6.));
            for m in &voice {
                group = group.child(self.render_model_card(m, cx));
            }
            col = col.child(group);
        }

        col = col.child(self.render_api_section(cx));
        col = col.child(self.render_models_footer(download.as_ref(), cx));

        col.into_any_element()
    }

    /// Источник модели: локальные веса или облако.
    ///
    /// Раньше облачные параметры менялись, а бэкенд оставался прежним —
    /// и выбранный GigaChat молча уступал локальной модели. Теперь выбор
    /// источника здесь же, и видно, кто отвечает прямо сейчас.
    fn render_llm_source(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let (backend, model) = self.logic.read_with(cx, |l, _| l.llm_source());
        let cloud = backend == "api";
        let local = ghost_button("src-local", &s)
            .small()
            .label("Локальные веса")
            .on_click(cx.listener(|this, _, _, cx| {
                this.logic.update(cx, |l, _| l.set_llm_source("local"));
                cx.notify();
            }));
        let cloud_button = if cloud {
            accent_button("src-cloud", &s).small().label("Облако")
        } else {
            ghost_button("src-cloud", &s).small().label("Облако")
        }
        .on_click(cx.listener(|this, _, _, cx| {
            this.logic.update(cx, |l, _| l.set_llm_source("api"));
            cx.notify();
        }));
        let (source, name) = if cloud {
            let (preset, _, _, api_model) = self.logic.read_with(cx, |l, _| l.api_config());
            let name = if api_model.trim().is_empty() {
                "модель не выбрана".to_string()
            } else {
                api_model
            };
            (format!("облако {preset}"), name)
        } else {
            (
                format!("локально · {backend}"),
                if model.trim().is_empty() {
                    "модель не выбрана".to_string()
                } else {
                    model
                },
            )
        };
        v_flex()
            .w_full()
            .gap(px(6.))
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.muted)
                    .child("Источник модели"),
            )
            .child(h_flex().gap(px(6.)).child(local).child(cloud_button))
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.faint)
                    .child(format!("Сейчас отвечает: {source} · {name}")),
            )
            .into_any_element()
    }

    /// Пресеты облачного провайдера: (идентификатор, подпись, адрес).
    const API_PRESETS: [(&'static str, &'static str, &'static str); 4] = [
        ("yandex", "Yandex", "https://llm.api.cloud.yandex.net/v1"),
        ("gigachat", "GigaChat", "https://api.giga.chat/v1"),
        (
            "evolution",
            "Evolution",
            "https://foundation-models.api.cloud.ru/v1",
        ),
        ("openai", "OpenAI", "https://api.openai.com/v1"),
    ];

    /// Точка входа: главное действие (загрузка) и настройка облака.
    fn render_models_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let download = accent_button("models-download", &s)
            .small()
            .label("Загрузить модель…")
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_download_dialog(window, cx);
            }));
        let api = ghost_button("models-api", &s)
            .small()
            .label("Настроить API")
            .on_click(cx.listener(|this, _, _, cx| {
                this.api_open = !this.api_open;
                cx.notify();
            }));
        h_flex()
            .w_full()
            .gap(px(8.))
            .child(download)
            .child(api)
            .into_any_element()
    }

    /// Свёрнутая группа моделей с пружинным раскрытием.
    fn render_model_group(
        &self,
        group: ModelGroup,
        title: &'static str,
        hint: &str,
        count: usize,
        cards: &[&ModelCard],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.skin(cx);
        let open = group.is_open(self);
        let chevron = if open {
            AppIcon::BracketDown
        } else {
            AppIcon::BracketRight
        };

        let header = h_flex()
            .id(SharedString::from(group.motion_id()))
            .w_full()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(9.))
            .rounded(px(Tokens::RADIUS_MD))
            .bg(s.glass)
            .border_1()
            .border_color(s.hairline)
            .cursor_pointer()
            .hover(|style| style.bg(s.accent.opacity(0.08)))
            .on_click(cx.listener(move |this, _, _, cx| {
                group.toggle(this);
                cx.notify();
            }))
            .child(chevron.view(14., s.accent))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.fg)
                    .child(title),
            )
            .child(
                div()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.faint)
                    .child(hint.to_string()),
            )
            .child(div().flex_1())
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.muted)
                    .child(format!("{count}")),
            );

        let mut body = v_flex().w_full().gap(px(6.));
        for m in cards {
            body = body.child(self.render_model_card(m, cx));
        }

        Collapsible::new()
            .motion_id(group.motion_id())
            .open(open)
            .child(header)
            .content(body)
            .into_any_element()
    }

    /// Заголовок раздела списка: иконка, название и количество.
    fn render_section_head(
        &self,
        kind: &str,
        title: &str,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.skin(cx);
        h_flex()
            .w_full()
            .items_center()
            .gap(px(8.))
            .pt(px(4.))
            .pb(px(2.))
            .child(kind_icon(kind).view(14., s.muted))
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(10.))
                    .text_color(s.muted)
                    .child(title.to_uppercase()),
            )
            .child(div().flex_1())
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.faint)
                    .child(format!("{count}")),
            )
            .into_any_element()
    }

    /// Карточка модели: имя, состояние, размер и действия.
    fn render_model_card(&self, m: &ModelCard, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let installed = m.installed;
        let downloadable = m.downloadable;
        let removable = m.removable;

        let size_label = m
            .size_mb
            .map(|sz| format!("{sz} МБ"))
            .unwrap_or_else(|| "размер неизвестен".into());

        let (pill_text, pill_color) = if installed {
            ("готова", s.success)
        } else {
            ("не установлена", s.muted)
        };

        let pill = div()
            .font_family(Tokens::MONO)
            .text_size(px(9.))
            .text_color(pill_color)
            .px(px(8.))
            .py(px(3.))
            .rounded(px(Tokens::RADIUS_PILL))
            .bg(pill_color.opacity(0.12))
            .border_1()
            .border_color(pill_color.opacity(0.40))
            .child(pill_text.to_string());

        let title_row = h_flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.fg)
                    .child(m.title.clone()),
            )
            .child(pill);

        let mut actions = h_flex().items_center().gap(px(8.)).child(
            div()
                .flex_1()
                .min_w(px(0.))
                .font_family(Tokens::MONO)
                .text_size(px(10.))
                .text_color(s.muted)
                .child(size_label),
        );

        if downloadable && !installed {
            let nm = m.name.clone();
            let kd = m.kind.clone();
            let download = accent_button(SharedString::from(format!("dl-{}", m.name)), &s)
                .small()
                .label("Скачать")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.logic.update(cx, |l, _| {
                        if kd == "llm" {
                            l.download_llm_model(&nm);
                        } else {
                            l.download_speech_model(&nm);
                        }
                    });
                    cx.notify();
                }));
            actions = actions.child(download);
        }

        // Локальные веса мозга: кнопка «Включить» — переключает ассистента
        // на эту модель (и уводит с облака, если оно отвечало).
        if m.kind == "llm" && installed {
            let nm = m.name.clone();
            let use_button = accent_button(SharedString::from(format!("use-{}", m.name)), &s)
                .small()
                .label("Включить")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.logic.update(cx, |l, _| l.set_local_model(&nm));
                    cx.notify();
                }));
            actions = actions.child(use_button);
        }

        if removable && installed {
            let nm = m.name.clone();
            let remove = danger_button(SharedString::from(format!("rm-{}", m.name)), &s)
                .small()
                .label("Удалить")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.logic.update(cx, |l, _| l.model_remove(&nm));
                    cx.notify();
                }));
            actions = actions.child(remove);
        }

        v_flex()
            .w_full()
            .gap(px(8.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(Tokens::RADIUS_MD))
            .bg(s.glass)
            .border_1()
            .border_color(s.hairline)
            .hover(|style| {
                style
                    .bg(s.accent.opacity(0.05))
                    .border_color(s.accent.opacity(0.35))
            })
            .child(title_row)
            .child(actions)
            .into_any_element()
    }

    /// Блок настройки облачного провайдера: пресет, адрес, ключ, модель.
    fn render_api_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let open = self.api_open;
        let chevron = if open {
            AppIcon::BracketDown
        } else {
            AppIcon::BracketRight
        };

        let header = h_flex()
            .id(SharedString::from("jarvis-api-group"))
            .w_full()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(9.))
            .rounded(px(Tokens::RADIUS_MD))
            .bg(s.glass)
            .border_1()
            .border_color(s.hairline)
            .cursor_pointer()
            .hover(|style| style.bg(s.accent.opacity(0.08)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.api_open = !this.api_open;
                cx.notify();
            }))
            .child(chevron.view(14., s.accent))
            .child(
                div()
                    .min_w(px(0.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.fg)
                    .child("Облачный провайдер"),
            )
            .child(
                div()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.faint)
                    .child("Облако вместо локальных весов"),
            )
            .child(div().flex_1())
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.muted)
                    .child(self.api_preset.clone()),
            );

        let form = self.render_api_form(cx);

        Collapsible::new()
            .motion_id("jarvis-api-group")
            .open(open)
            .child(header)
            .content(form)
            .into_any_element()
    }

    /// Форма облачного провайдера: пресет, адрес, ключ, модель.
    ///
    /// Один и тот же блок нужен и в листе настроек, и на стартовом экране:
    /// в двух местах он иначе разъезжается.
    fn render_api_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let mut presets = h_flex().gap(px(6.));
        for (id, label, base) in Self::API_PRESETS {
            let selected = self.api_preset == id;
            let button = if selected {
                accent_button(id, &s).small().label(label)
            } else {
                ghost_button(id, &s).small().label(label)
            }
            .on_click(cx.listener(move |this, _, window, cx| {
                this.api_preset = id.to_string();
                let addr = base.to_string();
                this.api_base_state
                    .update(cx, |st, cx| st.replace_all(addr, &mut *window, cx));
                // Модель прежнего облака в новом списке быть не может:
                // список очищаем, выбор сбрасываем.
                this.api_model.clear();
                this.api_models.clear();
                this.api_models_open = false;
                // Список моделей нового провайдера запрашиваем сразу —
                // но только если ключ уже введён.
                let key = this.api_key_state.read(cx).value().to_string();
                if !key.trim().is_empty() {
                    let preset = this.api_preset.clone();
                    let base = this.api_base_state.read(cx).value().to_string();
                    this.api_models_key = key.trim().to_string();
                    this.api_models_pending = true;
                    this.logic
                        .update(cx, |l, _| l.refresh_api_models(preset, base, key));
                }
                cx.notify();
            }));
            presets = presets.child(button);
        }

        let save = accent_button("api-save", &s)
            .small()
            .label("Сохранить")
            .on_click(cx.listener(|this, _, _, cx| {
                let base = this.api_base_state.read(cx).value().to_string();
                let key = this.api_key_state.read(cx).value().to_string();
                let preset = this.api_preset.clone();
                // Модель — из списка провайдера: сохранённую оставляем, если
                // она у него есть, иначе берём лучшую из того, что он
                // отдал по введённому ключу.
                let model = {
                    let picked = jarvis_core::llm::api_models::resolve_model_name(
                        &preset,
                        &this.api_model,
                        &this.api_models,
                    );
                    if picked.trim().is_empty() {
                        default_api_model(&preset).to_string()
                    } else {
                        picked
                    }
                };
                this.logic
                    .update(cx, |l, _| l.save_api_config(preset, base, key, model));
                cx.notify();
            }));

        let check = ghost_button("api-check", &s)
            .small()
            .label("Проверить API")
            .on_click(cx.listener(|this, _, _, cx| {
                this.logic.update(cx, |l, _| l.llm_api_test());
                cx.notify();
            }));

        let refresh = ghost_button("api-models-refresh", &s)
            .small()
            .label("Обновить список")
            .on_click(cx.listener(|this, _, _, cx| {
                let base = this.api_base_state.read(cx).value().to_string();
                let key = this.api_key_state.read(cx).value().to_string();
                let preset = this.api_preset.clone();
                this.api_models_key = key.trim().to_string();
                this.api_models_pending = true;
                this.logic
                    .update(cx, |l, _| l.refresh_api_models(preset, base, key));
                cx.notify();
            }));

        v_flex()
            .w_full()
            .gap(px(10.))
            .px(px(10.))
            .pb(px(12.))
            .child(presets)
            .child(self.render_api_field("Адрес API", &self.api_base_state, cx))
            .child(self.render_api_field("Ключ", &self.api_key_state, cx))
            .child(self.render_api_models(cx))
            .child(h_flex().gap(px(8.)).child(save).child(check).child(refresh))
            .into_any_element()
    }

    /// Поле формы: подпись сверху, ввод снизу.
    fn render_api_field(
        &self,
        label: &'static str,
        state: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.skin(cx);
        v_flex()
            .w_full()
            .gap(px(4.))
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.muted)
                    .child(label),
            )
            .child(Input::new(state).w_full().small().aria_label(label))
            .into_any_element()
    }

    /// Поле «Модель»: кнопка выбора и раскрывающийся список моделей,
    /// которые отдал API.
    ///
    /// Список приходит от провайдера (`/models`), поэтому модель руками не
    /// вводят: у Яндекса и GigaChat разные имена, и модель чужого облака
    /// в запросе даёт 404.
    fn render_api_models(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let error = self.logic.read_with(cx, |l, _| l.api_models_error.clone());
        let current = if self.api_model.is_empty() {
            "не выбрана".to_string()
        } else {
            self.api_model.clone()
        };
        let toggle = ghost_button("api-models-toggle", &s)
            .small()
            .label(format!("Выбрать модель: {current}"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.api_models_open = !this.api_models_open;
                cx.notify();
            }));
        let mut col = v_flex()
            .w_full()
            .gap(px(4.))
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.muted)
                    .child("Модель"),
            )
            .child(toggle);
        if self.api_models_open {
            col = col.child(self.render_api_model_list(cx));
        }
        // Ошибку показываем текстом: чаще всего она означает неверный ключ.
        if let Some(err) = error {
            col = col.child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.danger)
                    .child(err),
            );
        }
        col.into_any_element()
    }

    /// Раскрытый список моделей провайдера: выбор из того, что он отдал.
    fn render_api_model_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let mut list = v_flex()
            .w_full()
            .gap(px(2.))
            .max_h(px(180.))
            .overflow_y_scrollbar()
            .px(px(4.))
            .py(px(4.))
            .rounded(px(Tokens::RADIUS_MD))
            .border_1()
            .border_color(s.hairline)
            .bg(s.glass);
        if self.api_models.is_empty() {
            list = list.child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.faint)
                    .child("Список пуст — нажмите «Обновить список»"),
            );
        }
        for model in &self.api_models {
            let selected = *model == self.api_model;
            let name = model.clone();
            let id = format!("api-model-{model}");
            let button = if selected {
                accent_button(id, &s).small().label(name.clone())
            } else {
                ghost_button(id, &s).small().label(name.clone())
            };
            list = list.child(button.on_click(cx.listener(move |this, _, _, cx| {
                this.api_model = name.clone();
                this.api_models_open = false;
                cx.notify();
            })));
        }
        list.into_any_element()
    }

    /// Ключ в поле изменился — обновляем список моделей у провайдера.
    ///
    /// Так пользователь вставляет свой ключ и сразу получает перечень
    /// моделей, которые у него доступны: выбрать можно из списка, а не
    /// знать имя заранее.
    fn sync_api_key_models(&mut self, cx: &mut Context<Self>) {
        let key = self.api_key_state.read(cx).value().to_string();
        let trimmed = key.trim().to_string();
        if trimmed.is_empty() {
            // Ключ снесли — список прежнего облака больше не в счёт.
            if !self.api_models_key.is_empty() {
                self.api_models_key.clear();
                self.api_models.clear();
                self.api_models_open = false;
                cx.notify();
            }
            return;
        }
        if trimmed == self.api_models_key || self.api_models_pending {
            return;
        }
        self.api_models_key = trimmed;
        self.api_models_pending = true;
        let preset = self.api_preset.clone();
        let base = self.api_base_state.read(cx).value().to_string();
        self.logic
            .update(cx, |l, _| l.refresh_api_models(preset, base, key));
        cx.notify();
    }

    /// Список моделей от провайдера: ответ пришёл в логику — переносим его
    /// в список выбора.
    fn sync_api_models(&mut self, cx: &mut Context<Self>) {
        let (models, preset) = self.logic.read_with(cx, |l, _| {
            (l.api_models.clone(), l.api_models_preset.clone())
        });
        // Ответ запоздал и относится к прежнему пресету — игнорируем.
        if preset != self.api_preset {
            self.api_models.clear();
            return;
        }
        // Ответ пришёл: запрос больше не в полёте.
        self.api_models_pending = false;
        if models == self.api_models {
            return;
        }
        // Сохранённой модели у нового провайдера может не быть (имя из другого
        // облака) — тогда выбираем первую из его списка.
        if let Some(pick) = pick_api_model(&self.api_model, &models) {
            self.api_model = pick;
        }
        self.api_models = models;
    }

    /// Подвал: прогресс загрузки и отмена.
    fn render_models_footer(
        &self,
        download: Option<&(String, u8)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.skin(cx);
        let cancel = ghost_button("cancel-download", &s)
            .small()
            .label("Отменить загрузку")
            .on_click(cx.listener(|this, _, _, cx| {
                this.logic.update(cx, |l, _| l.download_cancel());
                cx.notify();
            }));

        let mut row = h_flex().w_full().items_center().justify_between();
        if let Some((what, percent)) = download {
            row = row.child(
                v_flex()
                    .flex_1()
                    .gap(px(4.))
                    .child(
                        div()
                            .font_family(Tokens::MONO)
                            .text_size(px(9.))
                            .text_color(s.muted)
                            .child(format!("{what} · {percent}%")),
                    )
                    .child(pixel_progress(*percent as f32 / 100., &s)),
            );
        } else {
            row = row.child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.faint)
                    .child("Модели хранятся локально"),
            );
        }
        row = row.child(cancel);
        row.into_any_element()
    }

    /// Диалог загрузки: что приложение умеет качать сам и куда положить своё.
    fn open_download_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let logic = self.logic.clone();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            dialog
                .title("Загрузить модель")
                .w(px(460.))
                .content({
                    let logic = logic.clone();
                    move |content, _window, cx| {
                    let s = skin(cx.theme());
                    let mut list = v_flex().w_full().gap(px(8.));
                    // Все модели мозга из каталога — и uzu (Metal на macOS,
                    // CPU/Vulkan на Windows и Linux), и burn.
                    for model in jarvis_core::llm::catalog::MODELS {
                        let note = format!(
                            "Мозг (LLM) · {} · ~{}",
                            model.runtime.note(),
                            size_text(model.size_mb)
                        );
                        list = list.child(download_row(
                            model.title,
                            &note,
                            model.name,
                            "llm",
                            &logic,
                            &s,
                        ));
                    }
                    list = list.child(download_row(
                        "GigaAM-v4 RNN-T",
                        "Распознавание речи · ~490 МБ",
                        "gigaam",
                        "speech",
                        &logic,
                        &s,
                    ));
                    list = list.child(download_row(
                        "OmniVoice 0.6B Q8",
                        "Озвучка · ~1,3 ГБ",
                        "omnivoice",
                        "speech",
                        &logic,
                        &s,
                    ));
                    list = list.child(
                        div()
                            .font_family(Tokens::MONO)
                            .text_size(px(9.))
                            .text_color(s.faint)
                            .child("Свою модель положите в каталог models/ — она появится в списке сама."),
                    );
                    content.gap(px(8.)).child(list)
                    }
                })
                .footer(
                    DialogFooter::new().child(DialogClose::new().trigger(|button| {
                        button.small().label("Закрыть")
                    })),
                )
        });
    }
    // ── Настройки ───────────────────────────────────────────────────────

    // ── Тонкие настройки ────────────────────────────────────────────────

    /// Текущее значение настройки — в том виде, в каком оно показано.
    fn tune_value(key: TuneKey, tuning: &Tuning) -> String {
        match key {
            TuneKey::TtsSpeed => format!("{:.1}×", tuning.tts_speed),
            TuneKey::TtsSteps => tuning.tts_inference_steps.to_string(),
            TuneKey::Temperature => format!("{:.1}", tuning.llm_temperature),
            TuneKey::MaxTokens => tuning.llm_max_tokens.to_string(),
            _ => {
                if Self::tune_on(key, tuning) {
                    "вкл".to_string()
                } else {
                    "выкл".to_string()
                }
            }
        }
    }

    /// Включён ли переключатель.
    fn tune_on(key: TuneKey, tuning: &Tuning) -> bool {
        match key {
            TuneKey::SpeakAnswers => tuning.tts_speak_answers,
            TuneKey::SpeakerFilter => tuning.speaker_filter,
            TuneKey::AllowShell => tuning.allow_shell,
            TuneKey::TelegramExecute => tuning.telegram_execute,
            _ => false,
        }
    }

    /// Применить изменение настройки.
    ///
    /// `up` — для чисел «больше», для переключателей новое состояние.
    /// Новое значение считается от сохранённого, а не от нарисованного:
    /// так шаг всегда отталкивается от того, что действительно лежит в
    /// настройках.
    fn apply_tune(&mut self, key: TuneKey, up: bool, cx: &mut Context<Self>) {
        let tuning = self.logic.read_with(cx, |l, _| l.tuning());
        match key {
            TuneKey::SpeakAnswers => {
                self.logic.update(cx, |l, _| l.set_tts_speak_answers(up));
            }
            TuneKey::SpeakerFilter => {
                self.logic.update(cx, |l, _| l.set_speaker_filter(up));
            }
            TuneKey::AllowShell => {
                self.logic.update(cx, |l, _| l.set_allow_shell(up));
            }
            TuneKey::TelegramExecute => {
                self.logic.update(cx, |l, _| l.set_telegram_execute(up));
            }
            TuneKey::TtsSpeed => {
                let next = if up {
                    tuning.tts_speed + 0.1
                } else {
                    tuning.tts_speed - 0.1
                };
                self.logic.update(cx, |l, _| l.set_tts_speed(next));
            }
            TuneKey::TtsSteps => {
                let next = if up {
                    tuning.tts_inference_steps + 1
                } else {
                    tuning.tts_inference_steps.saturating_sub(1)
                };
                self.logic.update(cx, |l, _| l.set_tts_inference_steps(next));
            }
            TuneKey::Temperature => {
                let next = if up {
                    tuning.llm_temperature + 0.1
                } else {
                    tuning.llm_temperature - 0.1
                };
                self.logic.update(cx, |l, _| l.set_llm_temperature(next));
            }
            TuneKey::MaxTokens => {
                let next = if up {
                    tuning.llm_max_tokens + 128
                } else {
                    tuning.llm_max_tokens.saturating_sub(128)
                };
                self.logic.update(cx, |l, _| l.set_llm_max_tokens(next));
            }
        }
        cx.notify();
    }

    /// Строка настройки: подпись слева, значение и управление справа.
    ///
    /// Для чисел — «−» и «+», для переключателей — одна кнопка.
    fn render_tune_row(
        &self,
        key: TuneKey,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.skin(cx);
        let tuning = self.logic.read_with(cx, |l, _| l.tuning());
        let numeric = matches!(
            key,
            TuneKey::TtsSpeed | TuneKey::TtsSteps | TuneKey::Temperature | TuneKey::MaxTokens
        );
        let value = Self::tune_value(key, &tuning);

        let control: AnyElement = if numeric {
            let minus = ghost_button(SharedString::from(format!("tune-{key:?}-minus")), &s)
                .small()
                .label("−")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.apply_tune(key, false, cx);
                }));
            let plus = ghost_button(SharedString::from(format!("tune-{key:?}-plus")), &s)
                .small()
                .label("+")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.apply_tune(key, true, cx);
                }));
            h_flex()
                .gap(px(6.))
                .child(minus)
                .child(
                    div()
                        .font_family(Tokens::MONO)
                        .text_size(px(10.))
                        .text_color(s.secondary)
                        .child(value),
                )
                .child(plus)
                .into_any_element()
        } else {
            let on = Self::tune_on(key, &tuning);
            let button = if on {
                accent_button(SharedString::from(format!("tune-{key:?}-switch")), &s)
                    .small()
                    .label("вкл")
            } else {
                ghost_button(SharedString::from(format!("tune-{key:?}-switch")), &s)
                    .small()
                    .label("выкл")
            }
            .on_click(cx.listener(move |this, _, _, cx| {
                this.apply_tune(key, !on, cx);
            }));
            button.into_any_element()
        };

        h_flex()
            .w_full()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.muted)
                    .child(label),
            )
            .child(control)
            .into_any_element()
    }

    /// Блок «Параметры»: всё, что раньше менялось только в settings.toml.
    fn render_tuning_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let save_city = ghost_button("tune-city-save", &s)
            .small()
            .label("Сохранить")
            .on_click(cx.listener(|this, _, _, cx| {
                let city = this.tune_city_state.read(cx).value().to_string();
                this.logic.update(cx, |l, _| l.set_weather_city(&city));
                cx.notify();
            }));
        v_flex()
            .w_full()
            .gap(px(6.))
            .child(self.render_tune_row(
                TuneKey::SpeakAnswers,
                "Озвучивать ответы",
                cx,
            ))
            .child(self.render_tune_row(TuneKey::TtsSpeed, "Скорость речи", cx))
            .child(self.render_tune_row(
                TuneKey::TtsSteps,
                "Шагов генерации голоса",
                cx,
            ))
            .child(self.render_tune_row(
                TuneKey::Temperature,
                "Температура ответа",
                cx,
            ))
            .child(self.render_tune_row(
                TuneKey::MaxTokens,
                "Длина ответа (токенов)",
                cx,
            ))
            .child(self.render_tune_row(
                TuneKey::SpeakerFilter,
                "Фильтр говорящего",
                cx,
            ))
            .child(self.render_tune_row(
                TuneKey::AllowShell,
                "Разрешить shell-команды",
                cx,
            ))
            .child(
                v_flex()
                    .w_full()
                    .gap(px(4.))
                    .child(
                        div()
                            .font_family(Tokens::MONO)
                            .text_size(px(9.))
                            .text_color(s.muted)
                            .child("Город для погоды"),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(6.))
                            .child(
                                Input::new(&self.tune_city_state)
                                    .w_full()
                                    .small()
                                    .aria_label("Город для погоды"),
                            )
                            .child(save_city),
                    ),
            )
            .into_any_element()
    }

    /// Блок «Telegram»: токен бота, разрешённые чаты и право команд.
    fn render_telegram_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let save = accent_button("telegram-save", &s)
            .small()
            .label("Сохранить")
            .on_click(cx.listener(|this, _, _, cx| {
                let token = this.telegram_token_state.read(cx).value().to_string();
                let chats = this.telegram_chats_state.read(cx).value().to_string();
                this.logic.update(cx, |l, _| l.save_telegram(token, chats));
                cx.notify();
            }));
        let hint = div()
            .font_family(Tokens::MONO)
            .text_size(px(9.))
            .text_color(s.faint)
            .child("Токен и список чатов читаются при старте: после сохранения перезапусти приложение. Право на команды действует сразу.");
        v_flex()
            .w_full()
            .gap(px(6.))
            .child(self.render_tune_row(
                TuneKey::TelegramExecute,
                "Выполнять команды из чатов",
                cx,
            ))
            .child(self.render_api_field("Токен бота", &self.telegram_token_state, cx))
            .child(self.render_api_field(
                "Чаты (через запятую)",
                &self.telegram_chats_state,
                cx,
            ))
            .child(h_flex().justify_end().child(save))
            .child(hint)
            .into_any_element()
    }

    fn render_settings_body(&self, snap: &VoiceSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let status: Status = self.logic.read_with(cx, |l, _| l.status.clone());
        let (llm_label, llm_color) = llm_pill(&status.llm_status, &s);

        let engine_value = if status.engine_running {
            "запущен"
        } else {
            "остановлен"
        };
        let engine_color = if status.engine_running {
            s.success
        } else {
            s.danger
        };
        let listen_value = if snap.paused {
            "пауза"
        } else {
            "активно"
        };
        let listen_color = if snap.paused { s.amber } else { s.secondary };
        let tts_value = if status.tts_ready {
            "готов"
        } else {
            "нет"
        };
        let tts_color = if status.tts_ready { s.success } else { s.muted };
        let mic_value = if snap.mic_granted {
            "разрешён"
        } else {
            "нет доступа"
        };
        let mic_color = if snap.mic_granted {
            s.success
        } else {
            s.danger
        };

        let cwd = if status.cwd.is_empty() {
            "—".to_string()
        } else {
            status.cwd.clone()
        };

        let open_dir = ghost_button("open-models-dir", &s)
            .small()
            .label("Открыть каталог моделей")
            .on_click(cx.listener(|this, _, _, cx| {
                this.logic.update(cx, |l, _| l.open_models_dir());
            }));

        let catalog = v_flex()
            .w_full()
            .gap(px(8.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(Tokens::RADIUS_MD))
            .bg(s.glass)
            .border_1()
            .border_color(s.hairline)
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(10.))
                    .text_color(s.muted)
                    .child(cwd),
            )
            .child(h_flex().w_full().justify_end().child(open_dir));

        let mic_request = accent_button("mic-request", &s)
            .small()
            .label("Запросить микрофон")
            .on_click(cx.listener(|this, _, _, cx| {
                this.logic.update(cx, |l, _| l.mic_request());
                cx.notify();
            }));

        let llm_reload = ghost_button("llm-reload", &s)
            .small()
            .label("Перезагрузить LLM")
            .on_click(cx.listener(|this, _, _, cx| {
                this.logic.update(cx, |l, _| l.llm_reload());
                cx.notify();
            }));

        let api_test = ghost_button("api-test", &s)
            .small()
            .label("Проверить API")
            .on_click(cx.listener(|this, _, _, cx| {
                this.logic.update(cx, |l, _| l.llm_api_test());
                cx.notify();
            }));

        let stop_speech = ghost_button("stop-speech", &s)
            .small()
            .label("Остановить речь")
            .on_click(cx.listener(|this, _, _, cx| {
                this.logic.update(cx, |l, _| l.stop_speech());
                cx.notify();
            }));

        let actions = h_flex()
            .w_full()
            .flex_wrap()
            .gap(px(8.))
            .child(mic_request)
            .child(llm_reload)
            .child(api_test)
            .when(snap.speaking, |this| this.child(stop_speech));

        // Фраза-активация: пресеты из ядра, активный подсвечен. Выбор
        // сохраняется сразу и пересобирает детектор на ходу — перезапуск
        // приложения не нужен.
        let mut wake_row = h_flex().w_full().flex_wrap().gap(px(8.));
        for (idx, (label, value)) in jarvis_core::settings::WAKE_PHRASES.iter().enumerate() {
            let id = SharedString::from(format!("wake-phrase-{}", idx));
            let selected = jarvis_core::settings::same_wake_phrase(&status.wake_word, value);
            let button = if selected {
                accent_button(id, &s).small().label(*label)
            } else {
                ghost_button(id, &s).small().label(*label)
            };
            let phrase = value.to_string();
            wake_row = wake_row.child(button.on_click(cx.listener(move |this, _, _, cx| {
                this.logic.update(cx, |l, _| l.set_wake_phrase(&phrase));
                cx.notify();
            })));
        }
        let wake_hint = div()
            .font_family(Tokens::MONO)
            .text_size(px(9.))
            .text_color(s.muted)
            .child("Фраза, на которую откликается Джарвис. Смена пересобирает детектор сразу.");

        v_flex()
            .w_full()
            .gap(px(8.))
            .child(section_title("СОСТОЯНИЕ", &s))
            .child(status_row("Движок", engine_value, engine_color, &s))
            .child(status_row("Прослушивание", listen_value, listen_color, &s))
            .child(status_row("LLM", &llm_label, llm_color, &s))
            .child(status_row("TTS", tts_value, tts_color, &s))
            .child(status_row("Микрофон", mic_value, mic_color, &s))
            .child(section_title("ФРАЗА АКТИВАЦИИ", &s))
            .child(wake_row)
            .child(wake_hint)
            .child(section_title("ПАРАМЕТРЫ", &s))
            .child(self.render_tuning_section(cx))
            .child(section_title("TELEGRAM", &s))
            .child(self.render_telegram_section(cx))
            .child(section_title("КАТАЛОГ", &s))
            .child(catalog)
            .child(section_title("ДЕЙСТВИЯ", &s))
            .child(actions)
            .into_any_element()
    }

    // ── Первый запуск ───────────────────────────────────────────────────

    /// Стартовый экран: мастер первого запуска.
    ///
    /// Пока пользователь его не закончил, вместо приложения — экран
    /// настройки: имя ассистента, облако для мозга, голос и распознавание
    /// речи. Модели качаются в фоне, любой шаг можно пропустить.
    fn render_start_screen(
        &self,
        snap: &VoiceSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.skin(cx);
        let step = self.setup_step;

        let head = h_flex()
            .w_full()
            .justify_between()
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(s.accent.opacity(0.75))
                    .child("// START"),
            )
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.muted)
                    .child("root@jarvis:~$"),
            );

        let title = div()
            .font_family(Tokens::MONO)
            .text_size(px(20.))
            .font_weight(FontWeight::BOLD)
            .text_color(s.accent)
            .text_center()
            .child(step.title());

        let hint = div()
            .font_family(Tokens::MONO)
            .text_size(px(10.))
            .line_height(relative(1.4))
            .text_color(s.muted)
            .text_center()
            .max_w(px(380.))
            .child(step.hint());

        let body = match step {
            SetupStep::Name => self.render_setup_name(cx),
            SetupStep::Api => self.render_api_form(cx),
            SetupStep::Brain => self.render_setup_brain(snap, cx),
            SetupStep::Voice => {
                self.render_setup_model("setup-dl-voice", "omnivoice", AppIcon::Signal, "ОЗВУЧКА · 1,3 ГБ", snap, cx)
            }
            SetupStep::Speech => {
                self.render_setup_model("setup-dl-speech", "gigaam", AppIcon::Waveform, "РЕЧЬ · 490 МБ", snap, cx)
            }
            SetupStep::Ready => self.render_setup_ready(cx),
        };

        // Индикатор шагов: пройденные — тусклые, текущий — яркий.
        let dots = h_flex().gap(px(5.)).children(SetupStep::ALL.iter().enumerate().map(
            |(index, item)| {
                let current = *item == step;
                let passed = index + 1 < step.number();
                div()
                    .h(px(3.))
                    .w(px(30.))
                    .bg(if current {
                        s.accent
                    } else if passed {
                        s.accent.opacity(0.32)
                    } else {
                        s.fg.opacity(0.12)
                    })
            },
        ));

        let back = ghost_button("setup-back", &s)
            .small()
            .label("← НАЗАД")
            .on_click(cx.listener(|this, _, _, cx| {
                this.setup_step = this.setup_step.prev();
                cx.notify();
            }));

        let next = if step == SetupStep::Ready {
            accent_button("setup-start", &s)
                .label("НАЧАТЬ")
                .on_click(cx.listener(|this, _, _, cx| {
                    let name = this.name_state.read(cx).value().to_string();
                    this.logic.update(cx, |l, _| l.set_assistant_name(&name));
                    this.logic.update(cx, |l, _| l.complete_first_run());
                    this.first_run = false;
                    cx.notify();
                }))
        } else {
            accent_button("setup-next", &s)
                .label("ДАЛЕЕ →")
                .on_click(cx.listener(|this, _, _, cx| {
                    // Имя сохраняем сразу: пользователь может вернуться
                    // назад и поменять.
                    if this.setup_step == SetupStep::Name {
                        let name = this.name_state.read(cx).value().to_string();
                        this.logic.update(cx, |l, _| l.set_assistant_name(&name));
                    }
                    this.setup_step = this.setup_step.next();
                    cx.notify();
                }))
        };

        let panel = v_flex()
            .w(px(470.))
            .max_w(relative(0.94))
            .items_center()
            .gap(px(12.))
            .px(px(24.))
            .py(px(20.))
            .child(head)
            .child(div().h(px(1.)).w_full().bg(s.accent.opacity(0.22)))
            .child(div().child(AppIcon::Core.view(44., s.accent)))
            .child(title)
            .child(hint)
            .child(body)
            .child(dots)
            .child(h_flex().gap(px(8.)).child(back).child(next));

        // Мастер лежит поверх сцены: реактор и небо видны сквозь
        // затемнение — экран Джарвиса не пропадает даже на загрузке.
        div()
            .absolute()
            .inset_0()
            .child(div().absolute().inset_0().bg(s.bg.opacity(0.82)))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(20.))
                    .child(panel),
            )
            .into_any_element()
    }

    /// Шаг «Как тебя зовут»: поле имени ассистента.
    fn render_setup_name(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        v_flex()
            .w_full()
            .gap(px(6.))
            .child(
                Input::new(&self.name_state)
                    .w_full()
                    .aria_label("Имя ассистента"),
            )
            .child(
                div()
                    .font_family(Tokens::MONO)
                    .text_size(px(9.))
                    .text_color(s.faint)
                    .text_center()
                    .child("ПУСТОЕ ИМЯ — ДЖАРВИС"),
            )
            .into_any_element()
    }

    /// Шаг речевой модели: кнопка скачивания и прогресс загрузки.
    fn render_setup_model(
        &self,
        id: &'static str,
        model: &'static str,
        icon: AppIcon,
        label: &'static str,
        snap: &VoiceSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.skin(cx);
        // Прогресс показываем только у той модели, что качается сейчас:
        // чужая загрузка в соседнем шаге сбивала бы с толку.
        let mine = snap
            .download
            .as_ref()
            .filter(|(what, _)| {
                (model == "omnivoice" && what.contains("OmniVoice"))
                    || (model == "gigaam" && what.contains("Распознавание"))
            })
            .map(|(_, pct)| *pct);

        let button = accent_button(id, &s)
            .icon(icon.view(14., s.bg))
            .label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.logic
                    .update(cx, |l, _| l.download_speech_model(model));
                cx.notify();
            }));

        let progress = mine.map(|pct| {
            v_flex()
                .w_full()
                .gap(px(6.))
                .child(
                    div()
                        .font_family(Tokens::MONO)
                        .text_size(px(10.))
                        .text_color(s.accent)
                        .child(format!("{pct}%")),
                )
                .child(pixel_progress(pct as f32 / 100., &s))
        });

        v_flex()
            .w_full()
            .gap(px(10.))
            .items_center()
            .child(button)
            .when_some(progress, |el, item| el.child(item))
            .into_any_element()
    }

    /// Шаг «Мозг»: локальная модель Qwen3.5. Без неё (и без облака)
    /// отвечать нечем — поэтому модель здесь и предлагается скачать.
    /// Основная кнопка — самая лёгкая модель; остальные размеры и uzu
    /// — в разделе «Модели».
    fn render_setup_brain(&self, snap: &VoiceSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let model = "qwen3.5-0.8b";
        // Прогресс — только у этой модели: чужая загрузка в соседнем шаге
        // сбивала бы с толку.
        let mine = snap
            .download
            .as_ref()
            .filter(|(what, _)| what.contains("qwen3.5-0.8b"))
            .map(|(_, pct)| *pct);

        let button = accent_button("setup-dl-brain", &s)
            .icon(AppIcon::NeuralCore.view(14., s.bg))
            .label("СКАЧАТЬ МОЗГ · 1,3 ГБ")
            .on_click(cx.listener(move |this, _, _, cx| {
                this.logic
                    .update(cx, |l, _| l.download_llm_model(model));
                cx.notify();
            }));

        let progress = mine.map(|pct| {
            v_flex()
                .w_full()
                .gap(px(6.))
                .child(
                    div()
                        .font_family(Tokens::MONO)
                        .text_size(px(10.))
                        .text_color(s.accent)
                        .child(format!("{pct}%")),
                )
                .child(pixel_progress(pct as f32 / 100., &s))
        });

        let note = div()
            .font_family(Tokens::MONO)
            .text_size(px(9.))
            .text_color(s.faint)
            .text_center()
            .child("Другие размеры (2B, 4B, 9B) и движок uzu — в разделе «Модели»");

        v_flex()
            .w_full()
            .gap(px(10.))
            .items_center()
            .child(button)
            .when_some(progress, |el, item| el.child(item))
            .child(note)
            .into_any_element()
    }

    /// Шаг «Всё готово»: сводка настроек перед запуском.
    fn render_setup_ready(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.skin(cx);
        let name = self.name_state.read(cx).value().to_string();
        let name = if name.trim().is_empty() {
            "Джарвис".to_string()
        } else {
            name
        };
        let cloud = if self.api_preset.trim().is_empty() {
            "ЛОКАЛЬНО".to_string()
        } else {
            self.api_preset.clone()
        };
        let row = |label: &'static str, value: String| {
            h_flex()
                .w_full()
                .justify_between()
                .child(
                    div()
                        .font_family(Tokens::MONO)
                        .text_size(px(10.))
                        .text_color(s.muted)
                        .child(label),
                )
                .child(
                    div()
                        .font_family(Tokens::MONO)
                        .text_size(px(10.))
                        .text_color(s.fg)
                        .child(value),
                )
        };
        v_flex()
            .w_full()
            .gap(px(6.))
            .child(row("АССИСТЕНТ", name))
            .child(row("ОБЛАКО", cloud))
            .child(row("ГОЛОС", "OMNIVOICE 0.6B".to_string()))
            .child(row("РЕЧЬ", "GIGAAM-V4 RNN-T".to_string()))
            .into_any_element()
    }


    fn root(&self, window: &mut Window, cx: &mut Context<Self>, content: AnyElement) -> AnyElement {
        let s = self.skin(cx);
        let radii = gpui_kit::component::window_corner_radii(window, cx);

        div()
            .id("jarvis-root")
            .key_context("Jarvis")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.sheet.is_open() {
                    this.set_sheet(Sheet::None, cx);
                    this.focus_handle.focus(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleChat, _, cx| {
                this.toggle_sheet(Sheet::Chat, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleTasks, _, cx| {
                this.toggle_sheet(Sheet::Tasks, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleModels, _, cx| {
                this.toggle_sheet(Sheet::Models, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSettings, _, cx| {
                this.toggle_sheet(Sheet::Settings, cx);
            }))
            .on_action(cx.listener(|this, _: &PauseListening, _, cx| {
                this.logic.update(cx, |l, _| {
                    let p = !l.status.paused;
                    l.status.paused = p;
                    l.set_paused(p);
                });
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &StopSpeech, _, cx| {
                this.logic.update(cx, |l, _| l.stop_speech());
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CancelDownload, _, cx| {
                this.logic.update(cx, |l, _| l.download_cancel());
                cx.notify();
            }))
            .on_action(|_: &Quit, _, _| crate::quit_now())
            .size_full()
            .relative()
            .overflow_hidden()
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .bg(s.bg)
            .child(content)
            .into_any_element()
    }
}

// ============================================================================
// Render
// ============================================================================

impl Render for JarvisView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Список моделей провайдера мог прийти из логики — переносим в меню.
        self.sync_api_models(cx);

        // Фон печём под текущий размер окна: при ресайзе старая картинка
        // растягивается (небо это переносит спокойно), а новая печётся сама.
        // Пауза между выпечками бережёт очередь при перетаскивании границы.
        let viewport = window.viewport_size();
        let w = viewport.width.as_f32().max(1.);
        let h = viewport.height.as_f32().max(1.);
        let changed = (w - self.warm_w).abs() > 1. || (h - self.warm_h).abs() > 1.;
        let cooled = self
            .warm_at
            .map(|at| at.elapsed() > Duration::from_millis(250))
            .unwrap_or(true);
        if changed && cooled {
            self.warm_w = w;
            self.warm_h = h;
            self.warm_dpr = window.scale_factor();
            self.warm_at = Some(std::time::Instant::now());
            warm_background(w, h, self.warm_dpr);
        }
        // Фон печём под текущий размер окна: при ресайзе старая картинка
        // растягивается (небо это переносит спокойно), а новая печётся сама.
        // Пауза между выпечками бережёт очередь при перетаскивании границы.
        let viewport = window.viewport_size();
        let w = viewport.width.as_f32().max(1.);
        let h = viewport.height.as_f32().max(1.);
        let changed = (w - self.warm_w).abs() > 1. || (h - self.warm_h).abs() > 1.;
        let cooled = self
            .warm_at
            .map(|at| at.elapsed() > Duration::from_millis(250))
            .unwrap_or(true);
        if changed && cooled {
            self.warm_w = w;
            self.warm_h = h;
            self.warm_dpr = window.scale_factor();
            self.warm_at = Some(std::time::Instant::now());
            warm_background(w, h, self.warm_dpr);
        }
        let s = self.skin(cx);
        let viewport = window.viewport_size();
        let layout = Layout::for_window(
            viewport.width.as_f32().max(1.),
            viewport.height.as_f32().max(1.),
        );
        let compact = viewport.width.as_f32() < 640.;
        let snap = self.snapshot(cx);

        let mut page = div().relative().size_full().overflow_hidden().bg(s.bg);

        // Сцена рисуется всегда: пока грузятся модели, пользователь видит
        // экран Джарвиса (небо, реактор, дек), а не пустоту.
        page = page.child(self.render_scene(window, cx));

        if self.stage.shows_app() {
            let voice = self.render_voice_stage(layout, &snap, cx);

            let column = if layout.phone {
                // Телефонный макет: статус-бар сверху (он же зона
                // перетаскивания окна) и панель вкладок снизу.
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .opacity(self.reveal)
                    .child(self.render_phone_status_bar(&snap, cx))
                    .child(voice)
                    .child(self.render_tab_bar(&snap, cx))
            } else {
                let brand = self.render_brand_bar(&snap, compact, cx);
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .opacity(self.reveal)
                    .child(brand)
                    .child(voice)
            };

            page = page.child(column);

            // Нехватка моделей — поверх сцены, но под листами: пока
            // пользователь не разобрался с моделями, лист открывать не
            // обязательно, скачать можно прямо отсюда.
            page = page.child(self.render_missing_models(&snap, cx));

            let sheet = self.render_sheet(window, &snap, cx);
            page = page.child(sheet);

            // Сканлайн-оверлей поверх панелей: CRT-строки по всему окну.
            // Печёт их WGSL-пекарня, линии идут по device-пикселям, поэтому
            // на Retina не расплываются.
            page = page.child(
                div()
                    .absolute()
                    .inset_0()
                    .opacity(0.35)
                    .child(shader_sprite::scanlines(
                        viewport.width.as_f32(),
                        viewport.height.as_f32(),
                    )),
            );
        }

        if self.stage != Stage::Ready {
            let seed = self.render_seed(window, cx);
            page = page.child(seed);
        }

        if self.veil_on {
            let curve = (self.veil * std::f32::consts::PI).sin();
            let veil = div().absolute().inset_0().bg(s.scrim).opacity(curve * 0.22);
            page = page.child(veil);
        }

        // Приветствие первого запуска — поверх всего: и над сценой, и над
        // листами, чтобы ничего нельзя было нажать мимо него.
        // Стартовый экран: пока первый запуск не завершён, вместо
        // приложения — мастер настройки.
        if self.first_run {
            let start = self.render_start_screen(&snap, cx);
            page = page.child(start);
        }

        let content = page.into_any_element();
        self.root(window, cx, content)
    }
}

// ============================================================================
// Вспомогательные элементы
// ============================================================================

/// Уголки HUD: четыре Г-образные рамки по краям панели.
///
/// Обычные элементы GPUI, без картинок: рамка рисуется границами, а
/// неона даёт цвет. Так панель держит «приборный» вид и не тянет лишних
/// ассетов.
fn hud_corners(color: Hsla, len: f32) -> AnyElement {
    let corner = |top: bool, left: bool| {
        let el = div()
            .absolute()
            .w(px(len))
            .h(px(len))
            .border_color(color);
        let el = if top { el.top_0() } else { el.bottom_0() };
        let el = if left { el.left_0() } else { el.right_0() };
        // Внутренние стороны угла: верх и лево — как у скобки.
        let el = if top { el.border_t_2() } else { el.border_b_2() };
        if left { el.border_l_2() } else { el.border_r_2() }
    };
    div()
        .absolute()
        .inset_0()
        .child(corner(true, true))
        .child(corner(true, false))
        .child(corner(false, true))
        .child(corner(false, false))
        .into_any_element()
}

fn role_label(text: &str, color: Hsla) -> AnyElement {
    div()
        .font_family(Tokens::MONO)
        .text_size(px(9.))
        .font_weight(FontWeight::BOLD)
        .text_color(color.opacity(0.85))
        .child(format!("[{text}]"))
        .into_any_element()
}

/// Пиксельный индикатор прогресса: ряд отдельных сегментов, без плавной
/// заливки и скруглений.
fn pixel_progress(value: f32, s: &Skin) -> AnyElement {
    const SEGMENTS: usize = 24;
    let filled = (value.clamp(0.0, 1.0) * SEGMENTS as f32).round() as usize;
    h_flex()
        .w_full()
        .h(px(8.))
        .gap(px(2.))
        .children((0..SEGMENTS).map(move |i| {
            div().flex_1().h_full().bg(if i < filled {
                s.accent
            } else {
                s.fg.opacity(0.10)
            })
        }))
        .into_any_element()
}

fn section_title(text: &str, s: &Skin) -> AnyElement {
    div()
        .font_family(Tokens::MONO)
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .text_color(s.accent.opacity(0.65))
        .pt(px(8.))
        .pb(px(2.))
        .child(format!("// {}", text.to_uppercase()))
        .into_any_element()
}

fn status_row(label: &str, value: &str, color: Hsla, s: &Skin) -> AnyElement {
    let dot = div()
        .size(px(6.))
        .rounded(px(0.))
        .bg(color)
        .border_1()
        .border_color(color.opacity(0.8))
        .shadow(Tokens::glow(color, 0.5, 6.));

    let left = h_flex().items_center().gap(px(8.)).child(dot).child(
        div()
            .font_family(Tokens::MONO)
            .text_size(px(11.))
            .text_color(s.muted)
            .child(label.to_uppercase()),
    );

    let right = div()
        .font_family(Tokens::MONO)
        .text_size(px(11.))
        .text_color(color)
        .child(value.to_string());

    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(Tokens::RADIUS_MD))
        .bg(s.glass)
        .border_1()
        .border_color(s.hairline)
        .child(left)
        .child(right)
        .into_any_element()
}

fn empty_state(icon: AppIcon, title: &str, hint: &str, s: &Skin) -> AnyElement {
    v_flex()
        .w_full()
        .items_center()
        .gap(px(10.))
        .py(px(40.))
        .child(icon.view(34., s.faint))
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(s.fg)
                .child(title.to_string()),
        )
        .child(
            div()
                .font_family(Tokens::MONO)
                .text_size(px(10.))
                .text_color(s.muted)
                .text_center()
                .child(hint.to_string()),
        )
        .into_any_element()
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "llm" => "Языковая модель",
        "speech" | "asr" => "Распознавание речи",
        "tts" => "Синтез речи",
        "wake" => "Wake-word",
        "vad" => "VAD",
        _ => "Модель",
    }
}

fn kind_icon(kind: &str) -> AppIcon {
    match kind {
        "llm" => AppIcon::NeuralCore,
        "tts" => AppIcon::Terminal,
        "speech" | "asr" | "wake" | "vad" => AppIcon::Mic,
        _ => AppIcon::NeuralCore,
    }
}

/// Идентификатор пункта навигации: стабильный ключ для состояния кнопки.
fn chip_id(chip: Chip) -> &'static str {
    match chip {
        Chip::Mic => "tab-mic",
        Chip::Chat => "tab-chat",
        Chip::Tasks => "tab-tasks",
        Chip::Models => "tab-models",
        Chip::Settings => "tab-settings",
    }
}

/// Иконка пункта навигации: у микрофона она меняется на «выключен».
fn chip_icon(chip: Chip, snap: &VoiceSnapshot) -> AppIcon {
    match chip {
        Chip::Mic => {
            if snap.paused {
                AppIcon::MicOff
            } else {
                AppIcon::Mic
            }
        }
        Chip::Chat => AppIcon::Terminal,
        Chip::Tasks => AppIcon::TaskList,
        Chip::Models => AppIcon::NeuralCore,
        Chip::Settings => AppIcon::Config,
    }
}

/// Локальная модель мозга из семейства Qwen3.5 — их много, и в общем
/// списке они превращаются в шум. Такие собираются в одну группу.
fn is_qwen_family(name: &str) -> bool {
    name.starts_with("qwen3.5") || name.starts_with("qwen3-5")
}

/// Строка каталога загрузки: название, пояснение и действие.
fn download_row(
    title: &'static str,
    note: &str,
    key: &'static str,
    kind: &'static str,
    logic: &Entity<Logic>,
    s: &Skin,
) -> AnyElement {
    let logic = logic.clone();
    let button = accent_button(SharedString::from(format!("dl-{key}")), s)
        .small()
        .label("Скачать")
        .on_click(move |_, _, cx| {
            logic.update(cx, |l, _| {
                if kind == "llm" {
                    l.download_llm_model(key);
                } else {
                    l.download_speech_model(key);
                }
            });
        });

    h_flex()
        .w_full()
        .items_center()
        .gap(px(12.))
        .justify_between()
        .child(
            v_flex()
                .flex_1()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.fg)
                        .child(title),
                )
                .child(
                    div()
                        .font_family(Tokens::MONO)
                        .text_size(px(9.))
                        .text_color(s.muted)
                        .child(SharedString::from(note)),
                ),
        )
        .child(button)
        .into_any_element()
}

/// Размер модели человеческим текстом: 520 МБ, 1,3 ГБ.
fn size_text(mb: u64) -> String {
    if mb >= 1024 {
        format!("{:.1} ГБ", mb as f64 / 1024.0)
    } else {
        format!("{mb} МБ")
    }
}

fn llm_pill(status: &str, s: &Skin) -> (String, Hsla) {
    match status {
        "ready" => ("готов".into(), s.success),
        "loading" => ("загрузка".into(), s.amber),
        "missing" => ("не скачана".into(), s.muted),
        "failed" => ("ошибка".into(), s.danger),
        other => (other.to_string(), s.muted),
    }
}


fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

// ============================================================================
// Утилиты
// ============================================================================

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        let u = -2.0 * t + 2.0;
        1.0 - u * u * u / 2.0
    }
}

fn ease_out_back(t: f32) -> f32 {
    const C1: f32 = 1.70158;
    const C3: f32 = C1 + 1.0;
    let u = t.clamp(0.0, 1.0) - 1.0;
    1.0 + C3 * u * u * u + C1 * u * u
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Радиус кольца прогресса в долях полуразмера. Шейдер рисует кольцо
/// ровно с этим отношением (104/120 в старом SVG), иначе бегущая точка
/// сошла бы с дуги.
const RING_RADIUS: f32 = 104.;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easings_hit_their_endpoints() {
        for f in [ease_out_cubic, ease_in_out_cubic, ease_out_back] {
            assert!(f(0.0).abs() < 1e-4);
            assert!((f(1.0) - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn smoothstep_is_monotonic_and_bounded() {
        assert_eq!(smoothstep(0.3, 0.9, 0.0), 0.0);
        assert_eq!(smoothstep(0.3, 0.9, 1.0), 1.0);
        assert!(smoothstep(0.3, 0.9, 0.5) < smoothstep(0.3, 0.9, 0.7));
    }

    #[test]
    fn only_bloom_and_ready_show_the_app() {
        assert!(!Stage::Seed.shows_app());
        assert!(!Stage::Charge.shows_app());
        assert!(Stage::Bloom.shows_app());
        assert!(Stage::Ready.shows_app());
    }

    #[test]
    fn layout_shrinks_monotonically_with_height() {
        let heights = [820.0, 760.0, 620.0, 540.0, 480.0];
        let layouts: Vec<Layout> = heights
            .iter()
            .map(|h| Layout::for_window(440., *h))
            .collect();
        for pair in layouts.windows(2) {
            assert!(pair[1].reactor <= pair[0].reactor);
            assert!(pair[1].label <= pair[0].label);
            assert!(pair[1].chip <= pair[0].chip);
            assert!(pair[1].gap <= pair[0].gap);
        }
    }

    #[test]
    fn smallest_layout_is_compact() {
        let layout = Layout::for_window(360., MIN_WINDOW_HEIGHT);
        // Узкое окно — телефонный режим: элементы компактнее.
        assert!(layout.phone);
        assert!(layout.chip <= 44.);
    }

    #[test]
    fn sheets_map_to_scenes() {
        assert_eq!(Sheet::Chat.scene(), Some(Scene::Journal));
        assert_eq!(Sheet::Tasks.scene(), Some(Scene::Tasks));
        assert_eq!(Sheet::Models.scene(), Some(Scene::Utils));
        assert_eq!(Sheet::Settings.scene(), Some(Scene::Settings));
        assert_eq!(Sheet::None.scene(), None);
    }

    #[test]
    fn shorten_keeps_short_text() {
        assert_eq!(shorten("привет", 10), "привет");
        assert_eq!(shorten("abcdefghij", 5), "abcd…");
    }

    #[test]
    fn kind_labels_are_human() {
        assert_eq!(kind_label("llm"), "Языковая модель");
        assert_eq!(kind_label("unknown"), "Модель");
    }

    #[test]
    fn saved_model_survives_if_provider_has_it() {
        let models = vec!["GigaChat-2".to_string(), "GigaChat-3-Pro".to_string()];
        assert_eq!(
            pick_api_model("GigaChat-3-Pro", &models),
            Some("GigaChat-3-Pro".to_string())
        );
    }

    #[test]
    fn foreign_model_is_replaced_by_first_of_new_provider() {
        // Модель от Яндекса не должна остаться в выборе у GigaChat.
        let models = vec!["GigaChat-2".to_string(), "GigaChat-3-Pro".to_string()];
        assert_eq!(
            pick_api_model("yandexgpt-lite", &models),
            Some("GigaChat-2".to_string())
        );
    }

    #[test]
    fn empty_list_leaves_no_selection() {
        assert_eq!(pick_api_model("GigaChat", &[]), None);
    }
}
