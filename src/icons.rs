//! Иконки панели: собственные WGSL-глифы.
//!
//! Раньше здесь был каталог Lucide, который GPUI растрировал через usvg и
//! красил как альфа-маску. Теперь глиф рисует шейдер: он резче на Retina,
//! не зависит от usvg и не тащит за собой файл ассетов.

use gpui_kit::{AnyElement, Hsla};

use crate::shader_sprite::{self, IconId};

/// Иконка панели.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    /// Фирменный знак реактора.
    Core,
    Mic,
    MicOff,
    /// Рамка терминала с приглашением.
    Terminal,
    TaskList,
    /// Гексагон-ядро с узлами графа.
    NeuralCore,
    /// Шестигранная гайка-диск.
    Config,
    BracketLeft,
    BracketRight,
    BracketDown,
    /// Столбики энергии.
    Signal,
    /// Осциллограмма.
    Waveform,
    OkMark,
    /// Крест в угловых скобках.
    Close,
}

impl Icon {
    /// Глиф шейдера, которым рисуется эта иконка.
    pub fn id(self) -> IconId {
        match self {
            Icon::Core => IconId::Core,
            Icon::Mic => IconId::Mic,
            Icon::MicOff => IconId::MicOff,
            Icon::Terminal => IconId::Terminal,
            Icon::TaskList => IconId::TaskList,
            Icon::NeuralCore => IconId::NeuralCore,
            Icon::Config => IconId::Config,
            Icon::BracketLeft => IconId::BracketLeft,
            Icon::BracketRight => IconId::BracketRight,
            Icon::BracketDown => IconId::BracketDown,
            Icon::Signal => IconId::Signal,
            Icon::Waveform => IconId::Waveform,
            Icon::OkMark => IconId::OkMark,
            Icon::Close => IconId::Close,
        }
    }

    /// Отрисовать глиф заданного размера и цвета.
    pub fn view(self, size: f32, color: Hsla) -> AnyElement {
        shader_sprite::icon(self.id(), color, size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn каждый_значок_ведёт_к_своему_глифу() {
        let icons = [
            Icon::Core,
            Icon::Mic,
            Icon::MicOff,
            Icon::Terminal,
            Icon::TaskList,
            Icon::NeuralCore,
            Icon::Config,
            Icon::BracketLeft,
            Icon::BracketRight,
            Icon::BracketDown,
            Icon::Signal,
            Icon::Waveform,
            Icon::OkMark,
            Icon::Close,
        ];
        let mut seen = std::collections::HashSet::new();
        for icon in icons {
            assert!(seen.insert(icon.id()), "{} повторяется", icon.id().name());
        }
        assert_eq!(icons.len(), IconId::ALL.len());
    }
}
