//! Дизайн-система J.A.R.V.I.S — «фосфорный терминал».
//!
//! Один файл — все токены интерфейса. Компоненты берут значения только отсюда.
//! `apply` красит глобальную тему gpui-kit через `Theme::update`, поэтому
//! встроенные кнопки/меню/скроллбары получают нашу палитру, а не дефолтную.
//!
//! Тема по умолчанию — хакерский пиксель-арт: чёрный экран, фосфорно-зелёный
//! текст, прямые углы, моноширинный шрифт и жёсткие тени без размытия.

use gpui_kit::component::{Theme as KitTheme, ThemeColor};
use gpui_kit::{App, BoxShadow, Hsla, point, px};

/// Токены цветов темы.
pub struct Theme;

impl Theme {
    // --- Поверхности -----------------------------------------------------

    /// База окна: чёрный экран терминала.
    pub fn base() -> Hsla {
        gpui_kit::rgb(0x030704).into()
    }

    /// Второй слой: карточки, панели, всплывающие блоки.
    pub fn overlay() -> Hsla {
        gpui_kit::rgb(0x071009).into()
    }

    /// Третий слой: подложки, вложенные карточки, поля ввода.
    pub fn elevated() -> Hsla {
        gpui_kit::rgb(0x0a1a0f).into()
    }

    /// Стекло: база, приподнятая фосфорным светом.
    pub fn glass() -> Hsla {
        Theme::base().blend(Theme::on_scene().opacity(0.06))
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

    /// Primary: фосфорно-зелёный терминала.
    pub fn accent() -> Hsla {
        gpui_kit::rgb(0x33ff66).into()
    }

    /// Светлый оттенок акцента.
    pub fn accent_light() -> Hsla {
        shade(Theme::accent(), 1.34)
    }

    /// Тёмный оттенок акцента.
    pub fn accent_dark() -> Hsla {
        shade(Theme::accent(), 0.56)
    }

    /// Secondary: мятный «канал связи».
    pub fn secondary() -> Hsla {
        gpui_kit::rgb(0x14e0a3).into()
    }

    /// Имя акцента для виджетов: держим имя, чтобы виджеты не знали о смене
    /// палитры (раньше акцент был магентой).
    pub fn magenta() -> Hsla {
        Theme::accent()
    }

    /// Имя второго акцента для виджетов.
    pub fn cyan() -> Hsla {
        Theme::secondary()
    }

    /// Тёплый янтарный: пауза, ожидание.
    pub fn amber() -> Hsla {
        gpui_kit::rgb(0xffc247).into()
    }

    /// Успех.
    pub fn success() -> Hsla {
        gpui_kit::rgb(0x63ff9c).into()
    }

    /// Ошибка.
    pub fn danger() -> Hsla {
        gpui_kit::rgb(0xff5a5f).into()
    }

    // --- Текст -----------------------------------------------------------

    /// Текст поверх сцены: фосфорный белый.
    pub fn on_scene() -> Hsla {
        gpui_kit::rgb(0xd9ffe4).into()
    }

    /// Основной текст интерфейса.
    pub fn text() -> Hsla {
        Theme::on_scene()
    }

    /// Вторичный текст.
    pub fn text_dim() -> Hsla {
        gpui_kit::rgb(0x8fb79a).into()
    }

    /// Приглушённый текст.
    pub fn text_muted() -> Hsla {
        gpui_kit::rgb(0x5d7f66).into()
    }

    /// Приглушённый текст поверх сцены.
    pub fn on_scene_muted() -> Hsla {
        Theme::on_scene().opacity(0.72)
    }

    /// Самый тихий текст.
    pub fn text_faint() -> Hsla {
        Theme::on_scene().opacity(0.42)
    }

    // --- Типографика -----------------------------------------------------

    /// Основной шрифт: терминал моноширинный везде.
    pub const SANS: &'static str = "JetBrainsMono NFM";
    /// Моноширинный шрифт.
    pub const MONO: &'static str = "JetBrainsMono NFM";

    // --- Радиусы ----------------------------------------------------------

    /// Пиксель-арт: прямые углы. Радиусы оставлены как токены, чтобы
    /// компоненты не хардкодили скругления, но все равны нулю.
    pub const RADIUS_XS: f32 = 0.;
    /// Базовый радиус.
    pub const RADIUS_SM: f32 = 0.;
    /// Средний: карточки.
    pub const RADIUS_MD: f32 = 0.;
    /// Крупный: панели.
    pub const RADIUS_LG: f32 = 0.;
    /// Листы.
    pub const RADIUS_SHEET: f32 = 0.;
    /// Таблетка.
    pub const RADIUS_PILL: f32 = 0.;

    // --- Свечение и тени --------------------------------------------------

    /// Жёсткое «пиксельное» свечение: вместо размытия — смещённый блок.
    pub fn glow_magenta(alpha: f32) -> Vec<BoxShadow> {
        Theme::glow(Theme::accent(), alpha, 18.)
    }

    /// Жёсткое свечение мяты.
    pub fn glow_cyan(alpha: f32) -> Vec<BoxShadow> {
        Theme::glow(Theme::secondary(), alpha, 18.)
    }

    /// Свечение произвольным цветом.
    ///
    /// Параметр `blur` сохранён ради вызовов, но в пиксель-арте размытия нет:
    /// цветной блок просто сдвинут на два пикселя вправо-вниз.
    pub fn glow(color: Hsla, alpha: f32, _blur: f32) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: color.opacity(alpha),
            offset: point(px(2.), px(2.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    /// Жёсткая тень блока: чёрный квадрат со сдвигом, без размытия.
    pub fn pixel_shadow(alpha: f32) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: gpui_kit::black().opacity(alpha),
            offset: point(px(3.), px(3.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    /// Тень пиксельной клавиши: цветная подложка-«подставка» со сдвигом.
    ///
    /// Так кнопка выглядит как выступающая клавиша, а не как подсвеченный
    /// текст: под ней виден тёмный слой того же тона.
    pub fn key_shadow(edge: Hsla) -> Vec<BoxShadow> {
        Theme::key_3d(edge, 0.0)
    }

    /// Объёмная клавиша: скошенные грани сверху и снизу, жёсткая подставка
    /// и, если `glow > 0`, неоновая кромка вокруг.
    ///
    /// GPUI рисует тени без размытия, поэтому объём строится честными
    /// смещёнными прямоугольниками: верхняя грань ловит свет, нижняя уходит
    /// в тень, а под клавишей виден её цветной торец.
    pub fn key_3d(edge: Hsla, glow: f32) -> Vec<BoxShadow> {
        let mut layers = vec![
            // Глубокая тень под всей клавишей.
            BoxShadow {
                color: gpui_kit::black().opacity(0.85),
                offset: point(px(0.), px(7.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: false,
            },
            // Цветной торец клавиши: виден на 4 px ниже лицевой панели.
            BoxShadow {
                color: edge.opacity(0.92),
                offset: point(px(0.), px(4.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: false,
            },
            // Верхняя грань: свет сверху.
            BoxShadow {
                color: Theme::on_scene().opacity(0.20),
                offset: point(px(0.), px(2.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            // Нижняя грань: тень под лицевой панелью.
            BoxShadow {
                color: gpui_kit::black().opacity(0.62),
                offset: point(px(0.), px(-3.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            // Левая грань ловит свет, правая уходит в тень.
            BoxShadow {
                color: Theme::on_scene().opacity(0.07),
                offset: point(px(2.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            BoxShadow {
                color: gpui_kit::black().opacity(0.40),
                offset: point(px(-2.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
        ];
        if glow > 0.001 {
            // Неоновая кромка: жёсткое свечение на 2 px вокруг клавиши.
            layers.push(BoxShadow {
                color: edge.opacity(glow),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(2.),
                inset: false,
            });
        }
        layers
    }

    /// Утопленная клавиша: торец съеден, верхняя грань ушла в тень,
    /// свет поймал низ. Лицо при этом смещается вниз на глубину фаски —
    /// вместе с тенью это читается как настоящее нажатие.
    pub fn key_3d_pressed(edge: Hsla, glow: f32) -> Vec<BoxShadow> {
        let mut layers = vec![
            // Глубокая тень стала короче: клавиша ушла вниз.
            BoxShadow {
                color: gpui_kit::black().opacity(0.85),
                offset: point(px(0.), px(3.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: false,
            },
            // Цветной торец почти съеден — он ушёл под лицевую панель.
            BoxShadow {
                color: edge.opacity(0.30),
                offset: point(px(0.), px(1.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: false,
            },
            // Верхняя грань теперь в тени.
            BoxShadow {
                color: gpui_kit::black().opacity(0.38),
                offset: point(px(0.), px(2.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            // Низ ловит свет.
            BoxShadow {
                color: Theme::on_scene().opacity(0.12),
                offset: point(px(0.), px(-2.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            // Боковые грани меняются местами.
            BoxShadow {
                color: Theme::on_scene().opacity(0.05),
                offset: point(px(-2.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            BoxShadow {
                color: gpui_kit::black().opacity(0.30),
                offset: point(px(2.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
        ];
        if glow > 0.001 {
            layers.push(BoxShadow {
                color: edge.opacity(glow * 0.6),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(1.),
                inset: false,
            });
        }
        layers
    }

    /// Внутренняя подсветка стекла.
    pub fn inner_light(alpha: f32) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: Theme::on_scene().opacity(alpha),
            offset: point(px(0.), px(-1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        }]
    }

    /// Тень листа: жёсткая полоса вверх, как у панели терминала.
    pub fn panel_shadow() -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: gpui_kit::black().opacity(0.72),
            offset: point(px(0.), px(-4.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    /// Тень дока.
    pub fn dock_shadow() -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: gpui_kit::black().opacity(0.72),
            offset: point(px(0.), px(4.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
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

        // Основное действие — фосфорная клавиша: зелёная заливка, чёрный текст.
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
        // Пиксель-арт: ни одного скругления, кроме системных углов окна.
        theme.radius = px(0.);
        theme.radius_lg = px(0.);
        theme.window_radius = px(0.);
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
