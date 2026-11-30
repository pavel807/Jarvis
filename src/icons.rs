//! Иконки панели: фирменные SVG из assets/icons + набор Lucide.
//!
//! `Icon::view(size, color)` отдаёт готовый элемент одного цвета: GPUI
//! рисует SVG как альфа-маску и красит её цветом текста, поэтому одна
//! иконка работает в любом состоянии темы.
use gpui_kit::assets::IconName;
use gpui_kit::{Hsla, IntoElement, SharedString, Styled, px, svg};

/// Иконка: либо фирменный файл, либо Lucide из каталога gpui-kit-assets.
#[derive(Clone, Copy, Debug)]
pub enum Icon {
    /// Фирменный SVG по пути относительно корня ассетов.
    Custom(&'static str),
    /// Каталог Lucide.
    Lucide(IconName),
}

impl Icon {
    /// Часто используемые — короткие имена.
    pub const CHECK: Icon = Icon::Lucide(IconName::Check);
    pub const CHEVRON_DOWN: Icon = Icon::Lucide(IconName::ChevronDown);
    pub const CHEVRON_LEFT: Icon = Icon::Lucide(IconName::ChevronLeft);
    pub const CHEVRON_RIGHT: Icon = Icon::Lucide(IconName::ChevronRight);

    /// Путь к SVG для обоих семейств.
    pub fn path(self) -> SharedString {
        match self {
            Icon::Custom(path) => path.into(),
            Icon::Lucide(name) => name.path(),
        }
    }

    /// Отрисовать силуэт заданного размера и цвета.
    pub fn view(self, size: f32, color: Hsla) -> impl IntoElement {
        svg().path(self.path()).size(px(size)).text_color(color)
    }
}
