//! Клавиша-кнопка: собственный элемент с тактильным нажатием.
//!
//! gpui-kit `Button` умеет менять цвет в нажатом состоянии, но не геометрию:
//! состояние «нажато» живёт в одном слоте, который кит перезаписывает
//! сам, и добраться до него из пользовательского стиля нельзя. Поэтому
//! клавиша собрана здесь — тем же видом, но лицо уходит вниз на глубину
//! фаски, цветной торец съедается, а свет меняется местами. Получается
//! физическая клавиша, а не подсветка.
//!
//! Поверхность совпадает с gpui-kit `Button`: `label`, `icon`, `small`,
//! `disabled`, `accessibility_label`, `on_click` — поэтому места вызова
//! меняются только именем конструктора.

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    ViewElement, Window, div, px,
};

use crate::theme::Theme as Tokens;
use crate::ui::Skin;

/// Насколько глубоко уходит лицо клавиши при нажатии.
const PRESS_DEPTH: f32 = 4.;

/// Вид клавиши.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Variant {
    /// Нейтральная клавиша: тёмное лицо, волосяная рамка.
    Ghost,
    /// Главное действие: заливка акцентом, тёмный текст.
    Accent,
    /// Опасное действие: красная рамка, без заливки.
    Danger,
}

/// Обработчик нажатия клавиши.
type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Собранная клавиша.
pub struct KeyButton {
    id: SharedString,
    variant: Variant,
    skin: Skin,
    label: Option<SharedString>,
    icon: Option<AnyElement>,
    small: bool,
    disabled: bool,
    accessibility_label: Option<SharedString>,
    on_click: Option<ClickHandler>,
}

impl KeyButton {
    /// Новая клавиша.
    pub fn new(id: impl Into<SharedString>, variant: Variant, skin: Skin) -> Self {
        Self {
            id: id.into(),
            variant,
            skin,
            label: None,
            icon: None,
            small: false,
            disabled: false,
            accessibility_label: None,
            on_click: None,
        }
    }

    /// Компактный размер.
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// Текст на клавише.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Иконка на клавише.
    pub fn icon(mut self, icon: AnyElement) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Клавиша неактивна.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Подпись для скринридера.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.accessibility_label = Some(label.into());
        self
    }

    /// Обработчик нажатия.
    pub fn on_click(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(listener));
        self
    }
}

/// Цвета клавиши по виду: лицо, текст, рамка, торец фаски.
fn palette(variant: Variant, s: &Skin) -> (Hsla, Hsla, Hsla, Hsla) {
    match variant {
        Variant::Ghost => (
            s.bg.opacity(0.72),
            s.fg,
            s.hairline_strong,
            Tokens::accent_dark(),
        ),
        Variant::Accent => (
            s.accent,
            s.bg,
            s.accent_light.opacity(0.9),
            Tokens::accent_dark(),
        ),
        Variant::Danger => (
            s.danger.opacity(0.16),
            s.danger,
            s.danger.opacity(0.65),
            s.danger.opacity(0.55),
        ),
    }
}

// Клавиша — переиспользуемый компонент, поэтому она должна быть элементом
// сама по себе: без этого `.child(клавиша)` не собирается.
impl IntoElement for KeyButton {
    type Element = ViewElement<KeyButton>;

    fn into_element(self) -> Self::Element {
        ViewElement::new(self)
    }
}

impl RenderOnce for KeyButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let KeyButton {
            id,
            variant,
            skin,
            label,
            icon,
            small,
            disabled,
            accessibility_label,
            on_click,
        } = self;

        let (face, foreground, border, edge) = palette(variant, &skin);
        let s = skin;
        let size = if small { 8. } else { 9. };

        // Фокус: ручка живёт столько, сколько элемент на экране, — так же,
        // как у gpui-kit Button.
        let focus = window
            .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let focused = focus.is_focused(window);

        let label = label.map(|text| {
            div()
                .font_family(Tokens::MONO)
                .text_size(px(size))
                .font_weight(FontWeight::BOLD)
                .text_color(foreground)
                .child(text)
        });

        let shadow = Tokens::key_3d(edge, 0.0);
        let pressed_shadow = Tokens::key_3d_pressed(edge, 0.0);
        let hover_face = match variant {
            Variant::Ghost => s.accent.opacity(0.16),
            Variant::Accent => s.accent_light,
            Variant::Danger => s.danger.opacity(0.26),
        };
        let active_face = match variant {
            Variant::Ghost => s.accent.opacity(0.26),
            Variant::Accent => Tokens::accent_dark(),
            Variant::Danger => s.danger.opacity(0.36),
        };

        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .h(px(size + 12.))
            .px(px(size + 8.))
            .rounded(px(0.))
            .bg(face)
            .border_2()
            .border_color(if focused {
                s.accent_light.opacity(0.95)
            } else {
                border
            })
            .shadow(shadow)
            .when(!disabled, |this| {
                this.hover(move |style| style.bg(hover_face))
                    .active(move |style| {
                        // Продавливание: лицо уходит вниз на глубину фаски,
                        // тень становится утопленной, свет гаснет.
                        style
                            .bg(active_face)
                            .mt(px(PRESS_DEPTH))
                            .shadow(pressed_shadow.clone())
                    })
            })
            .when_some(accessibility_label, |this, label| this.aria_label(label))
            .role(gpui_kit::Role::Button)
            // Неактивная клавиша не должна попадать в табуляцию.
            .tab_stop(!disabled)
            .track_focus(&focus)
            .when(!disabled, |this| {
                this.on_click(move |event, window, cx| {
                    if let Some(handler) = on_click.as_ref() {
                        handler(event, window, cx);
                    }
                })
            })
            .when_some(label, |this, label| this.child(label))
            .when_some(icon, |this, icon| this.child(icon))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn нажатое_состояние_отличается_от_обычного() {
        let edge = Tokens::accent_dark();
        assert_ne!(
            Tokens::key_3d(edge, 0.0),
            Tokens::key_3d_pressed(edge, 0.0),
            "нажатая клавиша выглядит так же, как обычная"
        );
    }

    #[test]
    fn клавиша_уходит_вниз_на_фаску() {
        assert!(PRESS_DEPTH > 0., "клавиша не продавливается");
    }

    #[test]
    fn виды_клавиш_различаются_лицом() {
        let skin = crate::ui::Skin {
            bg: gpui_kit::black(),
            fg: gpui_kit::white(),
            muted: gpui_kit::white(),
            faint: gpui_kit::white(),
            accent: gpui_kit::white(),
            accent_light: gpui_kit::white(),
            secondary: gpui_kit::white(),
            success: gpui_kit::white(),
            amber: gpui_kit::white(),
            danger: gpui_kit::white(),
            glass: gpui_kit::white(),
            elevated: gpui_kit::white(),
            hairline: gpui_kit::white(),
            hairline_strong: gpui_kit::white(),
            scrim: gpui_kit::black(),
        };
        let ghost = palette(Variant::Ghost, &skin);
        let accent = palette(Variant::Accent, &skin);
        let danger = palette(Variant::Danger, &skin);
        assert_ne!(ghost.0, accent.0, "клавиши одного вида неразличимы");
        assert_ne!(ghost.0, danger.0, "клавиши одного вида неразличимы");
    }
}
