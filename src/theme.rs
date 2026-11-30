//! Дизайн-система IRONHEART J.A.R.V.I.S.
//!
//! Один файл — все токены интерфейса. Компоненты берут значения только отсюда.
//! `apply` красит глобальную тему gpui-kit через `Theme::update`, поэтому
//! встроенные кнопки/меню/скроллбары получают нашу палитру, а не дефолтную.

use gpui_kit::component::{Theme as KitTheme, ThemeColor};
use gpui_kit::{App, BoxShadow, Hsla, point, px};

/// Токены цветов темы.
pub struct Theme;

impl Theme {
    // --- Поверхности -----------------------------------------------------

    /// База окна: OLED-чёрный.
    pub fn base() -> Hsla {
        gpui_kit::rgb(0x08080c).into()
    }

    /// Второй слой: карточки, панели, всплывающие блоки.
    pub fn overlay() -> Hsla {
        gpui_kit::rgb(0x121216).into()
    }

    /// Третий слой: подложки, вложенные карточки, поля ввода.
    pub fn elevated() -> Hsla {
        gpui_kit::rgb(0x18181e).into()
    }

    /// Стекло: база, приподнятая белым.
    pub fn glass() -> Hsla {
        Theme::base().blend(Theme::on_scene().opacity(0.07))
    }

    /// Стекло, подкрашенное акцентом.
    pub fn tint() -> Hsla {
        Theme::glass().blend(Theme::accent().opacity(0.12))
    }

    /// Волосяная граница.
    pub fn hairline() -> Hsla {
        Theme::on_scene().opacity(0.12)
    }

    /// Граница плотнее — активные и наведённые элементы.
    pub fn hairline_strong() -> Hsla {
        Theme::on_scene().opacity(0.22)
    }

    /// Затемняющая вуаль.
    pub fn scrim() -> Hsla {
        Theme::base()
    }

    // --- Акценты ---------------------------------------------------------

    /// Primary: неоновая магента.
    pub fn accent() -> Hsla {
        gpui_kit::rgb(0xff2e88).into()
    }

    /// Светлый оттенок акцента.
    pub fn accent_light() -> Hsla {
        shade(Theme::accent(), 1.34)
    }

    /// Тёмный оттенок акцента.
    pub fn accent_dark() -> Hsla {
        shade(Theme::accent(), 0.56)
    }

    /// Secondary: неоновый циан.
    pub fn secondary() -> Hsla {
        gpui_kit::rgb(0x22e1ff).into()
    }

    /// Имя акцента для виджетов.
    pub fn magenta() -> Hsla {
        Theme::accent()
    }

    /// Имя второго акцента для виджетов.
    pub fn cyan() -> Hsla {
        Theme::secondary()
    }

    /// Тёплый янтарный: пауза, ожидание.
    pub fn amber() -> Hsla {
        gpui_kit::rgb(0xffb03a).into()
    }

    /// Успех.
    pub fn success() -> Hsla {
        gpui_kit::rgb(0x46e39b).into()
    }

    /// Ошибка.
    pub fn danger() -> Hsla {
        gpui_kit::rgb(0xff4d6a).into()
    }

    // --- Текст -----------------------------------------------------------

    /// Текст поверх сцены: чистый белый.
    pub fn on_scene() -> Hsla {
        gpui_kit::rgb(0xffffff).into()
    }

    /// Основной текст интерфейса.
    pub fn text() -> Hsla {
        Theme::on_scene()
    }

    /// Вторичный текст.
    pub fn text_dim() -> Hsla {
        gpui_kit::rgb(0x9a9aa6).into()
    }

    /// Приглушённый текст.
    pub fn text_muted() -> Hsla {
        gpui_kit::rgb(0x5c5c68).into()
    }

    /// Приглушённый текст поверх сцены.
    pub fn on_scene_muted() -> Hsla {
        Theme::on_scene().opacity(0.70)
    }

    /// Самый тихий текст.
    pub fn text_faint() -> Hsla {
        Theme::on_scene().opacity(0.38)
    }

    // --- Типографика -----------------------------------------------------

    /// Основной шрифт.
    pub const SANS: &'static str = "Avenir Next";
    /// Моноширинный шрифт.
    pub const MONO: &'static str = "JetBrainsMono NFM";

    // --- Радиусы ----------------------------------------------------------

    /// Мелкий радиус.
    pub const RADIUS_XS: f32 = 4.;
    /// Базовый радиус.
    pub const RADIUS_SM: f32 = 8.;
    /// Средний: карточки.
    pub const RADIUS_MD: f32 = 12.;
    /// Крупный: панели.
    pub const RADIUS_LG: f32 = 16.;
    /// Листы.
    pub const RADIUS_SHEET: f32 = 22.;
    /// Таблетка.
    pub const RADIUS_PILL: f32 = 999.;

    // --- Свечение и тени --------------------------------------------------

    /// Мягкое свечение акцентом.
    pub fn glow_magenta(alpha: f32) -> Vec<BoxShadow> {
        Theme::glow(Theme::accent(), alpha, 18.)
    }

    /// Мягкое свечение цианом.
    pub fn glow_cyan(alpha: f32) -> Vec<BoxShadow> {
        Theme::glow(Theme::secondary(), alpha, 18.)
    }

    /// Свечение произвольным цветом.
    pub fn glow(color: Hsla, alpha: f32, blur: f32) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: color.opacity(alpha),
            offset: point(px(0.), px(0.)),
            blur_radius: px(blur),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    /// Внутренняя подсветка стекла.
    pub fn inner_light(alpha: f32) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: Theme::on_scene().opacity(alpha),
            offset: point(px(0.), px(-1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: true,
        }]
    }

    /// Тень листа: глубокая, вверх.
    pub fn panel_shadow() -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: gpui_kit::black().opacity(0.55),
            offset: point(px(0.), px(-12.)),
            blur_radius: px(36.),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    /// Тень дока.
    pub fn dock_shadow() -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: gpui_kit::black().opacity(0.50),
            offset: point(px(0.), px(12.)),
            blur_radius: px(30.),
            spread_radius: px(-8.),
            inset: false,
        }]
    }

    /// Кольцо фокуса поля ввода.
    pub fn focus_ring(color: Hsla) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: color.opacity(0.30),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(3.),
            inset: false,
        }]
    }

    // --- Линейные цвета для рендера ---------------------------------------

    /// Hsla → линейный RGB (для core3d: свет и IBL красятся токенами).
    pub fn linear_rgb(color: Hsla) -> [f32; 3] {
        let rgb = color.to_rgb();
        let to_lin = |v: f32| {
            let v = v.clamp(0.0, 1.0);
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        [to_lin(rgb.r), to_lin(rgb.g), to_lin(rgb.b)]
    }
}

/// Палитра для gpui-kit: все встроенные компоненты получают наши цвета.
/// Единственная точка покраски темы — вызывать один раз при старте,
/// после `gpui_kit::init(cx)`.
pub fn apply(cx: &mut App) {
    KitTheme::update(cx, |theme| {
        let mut colors = *ThemeColor::dark();

        colors.background = Theme::base();
        colors.foreground = Theme::on_scene();
        colors.border = Theme::hairline();
        // Поля ввода — стекло: рамку и подложку рисует сам элемент.
        colors.input = Theme::glass();
        colors.ring = Theme::accent();
        colors.caret = Theme::accent();

        // Всплывающие слои: меню, диалог, тултип — приподнятое стекло.
        colors.popover = Theme::glass();
        colors.popover_foreground = Theme::on_scene();
        colors.overlay = gpui_kit::black().opacity(0.48);

        colors.muted = Theme::glass();
        colors.muted_foreground = Theme::on_scene_muted();

        // Основное действие — неоновая магента.
        colors.primary = Theme::accent();
        colors.primary_foreground = Theme::base();
        colors.primary_hover = Theme::accent_light();
        colors.primary_active = Theme::accent_dark();
        colors.button_primary = Theme::accent();
        colors.button_primary_foreground = Theme::base();
        colors.button_primary_hover = Theme::accent_light();
        colors.button_primary_active = Theme::accent_dark();

        colors.button = Theme::tint();
        colors.button_foreground = Theme::on_scene();
        colors.button_hover = Theme::accent().opacity(0.20);
        colors.button_active = Theme::accent().opacity(0.28);

        colors.secondary = Theme::tint();
        colors.secondary_foreground = Theme::on_scene();
        colors.secondary_hover = Theme::accent().opacity(0.18);
        colors.secondary_active = Theme::accent().opacity(0.26);

        colors.accent = Theme::tint();
        colors.accent_foreground = Theme::on_scene();

        colors.list = Theme::glass();
        colors.list_hover = Theme::accent().opacity(0.16);
        colors.list_active = Theme::accent().opacity(0.26);
        colors.list_active_border = Theme::accent().opacity(0.48);
        colors.list_even = Theme::overlay();
        colors.list_head = Theme::elevated();

        colors.selection = Theme::accent().opacity(0.30);

        colors.danger = Theme::danger();
        colors.danger_hover = shade(Theme::danger(), 1.2);
        colors.danger_active = shade(Theme::danger(), 0.8);
        colors.danger_foreground = Theme::on_scene();

        colors.success = Theme::success();
        colors.success_hover = shade(Theme::success(), 1.2);
        colors.success_active = shade(Theme::success(), 0.8);
        colors.success_foreground = Theme::base();

        colors.warning = Theme::amber();
        colors.warning_hover = shade(Theme::amber(), 1.2);
        colors.warning_active = shade(Theme::amber(), 0.8);
        colors.warning_foreground = Theme::base();

        colors.info = Theme::secondary();
        colors.info_hover = shade(Theme::secondary(), 1.2);
        colors.info_active = shade(Theme::secondary(), 0.8);
        colors.info_foreground = Theme::base();

        colors.link = Theme::secondary();
        colors.link_hover = Theme::accent_light();
        colors.link_active = Theme::accent();

        colors.scrollbar = Theme::glass();
        colors.scrollbar_thumb = Theme::accent().opacity(0.34);
        colors.scrollbar_thumb_hover = Theme::accent().opacity(0.52);

        // Свой заголовок: кнопки трафика и зона перетаскивания рисуются
        // поверх сцены, поэтому слой остаётся прозрачным.
        colors.title_bar = Theme::base().opacity(0.);
        colors.title_bar_border = Theme::base().opacity(0.);
        colors.sidebar = Theme::base();
        colors.sidebar_border = Theme::hairline();
        colors.sidebar_foreground = Theme::text();
        colors.sidebar_accent = Theme::tint();
        colors.sidebar_accent_foreground = Theme::text();
        colors.sidebar_primary = Theme::accent();
        colors.sidebar_primary_foreground = Theme::on_scene();

        colors.magenta = Theme::accent();
        colors.magenta_light = Theme::accent_light();
        colors.cyan = Theme::secondary();
        colors.cyan_light = shade(Theme::secondary(), 1.3);
        colors.red = Theme::danger();
        colors.green = Theme::success();
        colors.yellow = Theme::amber();
        colors.blue = Theme::secondary();

        colors.progress_bar = Theme::accent();
        colors.slider_bar = Theme::accent();
        colors.slider_thumb = Theme::on_scene();
        colors.switch = Theme::elevated();
        colors.switch_thumb = Theme::on_scene();
        colors.skeleton = Theme::elevated();
        colors.drop_target = Theme::accent().opacity(0.12);
        colors.drag_border = Theme::accent();

        colors.tab = Theme::base();
        colors.tab_active = Theme::overlay();
        colors.tab_active_foreground = Theme::text();
        colors.tab_foreground = Theme::text_dim();
        colors.tab_bar = Theme::base();
        colors.tab_bar_segmented = Theme::elevated();

        colors.table = Theme::base();
        colors.table_head = Theme::elevated();
        colors.table_head_foreground = Theme::text_dim();
        colors.table_active = Theme::tint();
        colors.table_active_border = Theme::accent().opacity(0.55);
        colors.table_hover = Theme::tint();
        colors.table_even = Theme::overlay();
        colors.table_row_border = Theme::hairline();

        colors.group_box = Theme::overlay();
        colors.group_box_foreground = Theme::text();
        colors.accordion = Theme::overlay();
        colors.window_border = Theme::hairline();

        theme.colors = colors;
        theme.radius = px(11.);
        theme.radius_lg = px(15.);
        theme.window_radius = px(12.);
        theme.font_size = px(13.);
        theme.font_family = Theme::SANS.into();
        theme.mono_font_family = Theme::MONO.into();
    });
    // Базовый слой (скроллбары, ресайз-ручки) должен увидеть новые цвета.
    KitTheme::sync_base(cx);
}

/// Изменить светлоту цвета.
fn shade(color: Hsla, factor: f32) -> Hsla {
    Hsla {
        h: color.h,
        s: color.s,
        l: (color.l * factor).clamp(0.0, 1.0),
        a: color.a,
    }
}

/// Семантические тона.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    /// Нейтральный.
    Muted,
    /// Магента: активные состояния.
    Primary,
    /// Циан: связь, микрофон.
    Secondary,
    /// Зелёный: успех.
    Success,
    /// Янтарный: пауза, ожидание.
    Warm,
    /// Красный: ошибка.
    Danger,
}

impl Tone {
    /// Цвет тона.
    pub fn color(self) -> Hsla {
        match self {
            Tone::Muted => Theme::text_dim(),
            Tone::Primary => Theme::accent(),
            Tone::Secondary => Theme::secondary(),
            Tone::Success => Theme::success(),
            Tone::Warm => Theme::amber(),
            Tone::Danger => Theme::danger(),
        }
    }

    /// Цвет тона с прозрачностью.
    pub fn at(self, alpha: f32) -> Hsla {
        self.color().opacity(alpha)
    }

    /// Мягкий фон пилюли статуса.
    pub fn soft_bg(self) -> Hsla {
        self.color().opacity(0.14)
    }

    /// Граница пилюли статуса.
    pub fn border(self) -> Hsla {
        self.color().opacity(0.45)
    }
}
