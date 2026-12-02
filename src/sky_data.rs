//! Данные неба сцен: выписаны из прежних SVG-файлов, чтобы шейдер
//! рисовал ровно то же, что рисовали они. Файлы `scene-sky-*.svg`
//! после перехода на WGSL удалены; здесь лежат их числа.
//!
//! Палитра переведена в фосфорную (те же замены, что делал
//! `theme::Theme::phosphor_svg` для SVG).
//!
//! Файл сгенерирован: `tools/gen_sky_data.py` читает SVG-сцены из
//! истории git и раскладывает их геометрию по структурам ниже. Правь
//! генератор, а не этот файл.

/// Стоп градиента: цвет, прозрачность и смещение.
#[derive(Clone, Copy, Debug)]
pub struct Stop {
    pub rgb: [f32; 3],
    pub alpha: f32,
    pub offset: f32,
}

/// Мягкое пятно неба: эллипс с радиальным градиентом.
#[derive(Clone, Copy, Debug)]
pub struct Nebula {
    /// Центр пятна в координатах опорного кадра 1600x1000.
    pub center: [f32; 2],
    /// Радиусы пятна по осям.
    pub radius: [f32; 2],
    pub opacity: f32,
    pub stops: [Stop; 4],
}

/// Прямоугольная заливка поверх неба.
#[derive(Clone, Copy, Debug)]
pub struct Overlay {
    /// 0 — линейный сверху вниз, 1 — радиальный от центра.
    pub kind: u32,
    /// Область заливки (как в SVG): x, y, ширина, высота.
    pub rect: [f32; 4],
    /// Центр радиального градиента (для kind = 1).
    pub center: [f32; 2],
    /// Радиусы радиального градиента (для kind = 1).
    pub radius: [f32; 2],
    pub opacity: f32,
    pub stops: [Stop; 4],
}

/// Параметры звёздной пыли сцены.
///
/// Сами звёзды шейдер рисует процедурно: попиксельный цикл по сотням
/// точек стоил бы слишком дорого. В шейдер уходит только число звёзд,
/// остальное — измеренные характеристики для справки.
#[derive(Clone, Copy, Debug)]
pub struct StarStats {
    pub count: u32,
    pub radius: [f32; 2],
    pub opacity: [f32; 2],
    /// Доля тёплых (янтарных) звёзд.
    pub warm_fraction: f32,
}

/// Небо одной сцены.
#[derive(Clone, Copy, Debug)]
pub struct SceneSky {
    pub name: &'static str,
    pub base: [Stop; 4],
    pub overlays: [Overlay; 3],
    pub nebulae: [Nebula; 7],
    pub stars: StarStats,
    /// Гряды-волны поперёк кадра (как в SVG-сценах): 0 — нет, 1 — есть.
    pub ridges: u32,
}

/// Сцены неба в порядке генератора: journal, reactor, tasks, utils,
/// settings. Сцену шейдер ищет по имени, поэтому порядок ничего не значит.
pub const SKIES: [SceneSky; 5] = [
    SceneSky {
        name: "journal",
        base: [Stop { rgb: [0.011765, 0.043137, 0.027451], alpha: 1.0, offset: 0.0 }, Stop { rgb: [0.023529, 0.109804, 0.086275], alpha: 1.0, offset: 0.52 }, Stop { rgb: [0.043137, 0.2, 0.141176], alpha: 1.0, offset: 0.86 }, Stop { rgb: [0.043137, 0.2, 0.141176], alpha: 1.0, offset: 1.0 }],
        overlays: [
            Overlay {
                kind: 1,
                rect: [0.0, 0.0, 1600.0, 1000.0],
                center: [800.0, 620.0],
                radius: [992.0, 620.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.42, offset: 0.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.12, offset: 0.5 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }],
            },
            Overlay {
                kind: 0,
                rect: [0.0, 340.0, 1600.0, 660.0],
                center: [0.0, 0.0],
                radius: [1.0, 1.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.011765, 0.043137, 0.027451], alpha: 0.0, offset: 0.0 }, Stop { rgb: [0.011765, 0.043137, 0.027451], alpha: 0.26, offset: 0.55 }, Stop { rgb: [0.011765, 0.043137, 0.027451], alpha: 0.7, offset: 1.0 }, Stop { rgb: [0.011765, 0.043137, 0.027451], alpha: 0.7, offset: 1.0 }],
            },
            Overlay {
                kind: 1,
                rect: [0.0, 0.0, 1600.0, 1000.0],
                center: [800.0, 420.0],
                radius: [1248.0, 780.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.0, offset: 0.0 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.0, offset: 0.55 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.45, offset: 1.0 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.45, offset: 1.0 }],
            },
        ],
        nebulae: [
            Nebula {
                center: [1378.0, 573.0],
                radius: [530.0, 174.0],
                opacity: 0.15,
                stops: [Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [841.0, 148.0],
                radius: [334.0, 236.0],
                opacity: 0.15,
                stops: [Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [154.0, 125.0],
                radius: [479.0, 232.0],
                opacity: 0.19,
                stops: [Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [608.0, 110.0],
                radius: [499.0, 260.0],
                opacity: 0.17,
                stops: [Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [1440.0, 269.0],
                radius: [493.0, 223.0],
                opacity: 0.18,
                stops: [Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [800.0, 600.0],
                radius: [330.0, 300.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.913725, 1.0, 0.941176], alpha: 0.32, offset: 0.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.2, offset: 0.34 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.06, offset: 0.68 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [800.0, 930.0],
                radius: [640.0, 250.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.22, offset: 0.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.07, offset: 0.55 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }],
            },
        ],
        stars: StarStats {
            count: 235,
            radius: [0.6, 2.2],
            opacity: [0.08, 0.9],
            warm_fraction: 0.161702,
        },
        ridges: 1,
    },
    SceneSky {
        name: "reactor",
        base: [Stop { rgb: [0.011765, 0.039216, 0.019608], alpha: 1.0, offset: 0.0 }, Stop { rgb: [0.039216, 0.109804, 0.062745], alpha: 1.0, offset: 0.52 }, Stop { rgb: [0.070588, 0.227451, 0.113725], alpha: 1.0, offset: 0.86 }, Stop { rgb: [0.070588, 0.227451, 0.113725], alpha: 1.0, offset: 1.0 }],
        overlays: [
            Overlay {
                kind: 1,
                rect: [0.0, 0.0, 1600.0, 1000.0],
                center: [800.0, 620.0],
                radius: [992.0, 620.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.42, offset: 0.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.12, offset: 0.5 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }],
            },
            Overlay {
                kind: 0,
                rect: [0.0, 340.0, 1600.0, 660.0],
                center: [0.0, 0.0],
                radius: [1.0, 1.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.011765, 0.039216, 0.019608], alpha: 0.0, offset: 0.0 }, Stop { rgb: [0.011765, 0.039216, 0.019608], alpha: 0.26, offset: 0.55 }, Stop { rgb: [0.011765, 0.039216, 0.019608], alpha: 0.7, offset: 1.0 }, Stop { rgb: [0.011765, 0.039216, 0.019608], alpha: 0.7, offset: 1.0 }],
            },
            Overlay {
                kind: 1,
                rect: [0.0, 4.0, 1600.0, 1000.0],
                center: [800.0, 424.0],
                radius: [1248.0, 780.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.0, offset: 0.0 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.0, offset: 0.55 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.45, offset: 1.0 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.45, offset: 1.0 }],
            },
        ],
        nebulae: [
            Nebula {
                center: [735.0, 371.0],
                radius: [539.0, 238.777],
                opacity: 0.17,
                stops: [Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [371.0, 346.0],
                radius: [456.0, 295.032],
                opacity: 0.14,
                stops: [Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [243.0, 501.0],
                radius: [474.0, 166.848],
                opacity: 0.22,
                stops: [Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [1009.0, 400.0],
                radius: [324.0, 162.972],
                opacity: 0.11,
                stops: [Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [379.0, 206.0],
                radius: [288.0, 239.04],
                opacity: 0.2,
                stops: [Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [800.0, 600.0],
                radius: [330.0, 299.97],
                opacity: 1.0,
                stops: [Stop { rgb: [0.913725, 1.0, 0.941176], alpha: 0.32, offset: 0.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.2, offset: 0.34 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.06, offset: 0.68 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [800.0, 930.0],
                radius: [640.0, 250.24],
                opacity: 1.0,
                stops: [Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.22, offset: 0.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.07, offset: 0.55 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }],
            },
        ],
        stars: StarStats {
            count: 235,
            radius: [0.6, 2.2],
            opacity: [0.08, 0.9],
            warm_fraction: 0.161702,
        },
        ridges: 0,
    },
    SceneSky {
        name: "tasks",
        base: [Stop { rgb: [0.019608, 0.043137, 0.027451], alpha: 1.0, offset: 0.0 }, Stop { rgb: [0.05098, 0.141176, 0.082353], alpha: 1.0, offset: 0.52 }, Stop { rgb: [0.168627, 0.109804, 0.05098], alpha: 1.0, offset: 0.86 }, Stop { rgb: [0.168627, 0.109804, 0.05098], alpha: 1.0, offset: 1.0 }],
        overlays: [
            Overlay {
                kind: 1,
                rect: [0.0, 0.0, 1600.0, 1000.0],
                center: [800.0, 620.0],
                radius: [992.0, 620.0],
                opacity: 1.0,
                stops: [Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.42, offset: 0.0 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.12, offset: 0.5 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.0, offset: 1.0 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.0, offset: 1.0 }],
            },
            Overlay {
                kind: 0,
                rect: [0.0, 340.0, 1600.0, 660.0],
                center: [0.0, 0.0],
                radius: [1.0, 1.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.019608, 0.043137, 0.027451], alpha: 0.0, offset: 0.0 }, Stop { rgb: [0.019608, 0.043137, 0.027451], alpha: 0.26, offset: 0.55 }, Stop { rgb: [0.019608, 0.043137, 0.027451], alpha: 0.7, offset: 1.0 }, Stop { rgb: [0.019608, 0.043137, 0.027451], alpha: 0.7, offset: 1.0 }],
            },
            Overlay {
                kind: 1,
                rect: [0.0, 0.0, 1600.0, 1000.0],
                center: [800.0, 420.0],
                radius: [1248.0, 780.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.0, offset: 0.0 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.0, offset: 0.55 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.45, offset: 1.0 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.45, offset: 1.0 }],
            },
        ],
        nebulae: [
            Nebula {
                center: [1048.0, 128.0],
                radius: [453.0, 303.057],
                opacity: 0.16,
                stops: [Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.55, offset: 0.0 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.16, offset: 0.55 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.0, offset: 1.0 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [978.0, 272.0],
                radius: [428.0, 178.048],
                opacity: 0.17,
                stops: [Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.55, offset: 0.0 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.16, offset: 0.55 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.0, offset: 1.0 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [503.0, 277.0],
                radius: [486.0, 235.224],
                opacity: 0.22,
                stops: [Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.55, offset: 0.0 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.16, offset: 0.55 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.0, offset: 1.0 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [1260.0, 127.0],
                radius: [301.0, 208.894],
                opacity: 0.18,
                stops: [Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.55, offset: 0.0 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.16, offset: 0.55 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.0, offset: 1.0 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [1245.0, 373.0],
                radius: [459.0, 257.04],
                opacity: 0.16,
                stops: [Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.55, offset: 0.0 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.16, offset: 0.55 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.0, offset: 1.0 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [800.0, 600.0],
                radius: [330.0, 299.97],
                opacity: 1.0,
                stops: [Stop { rgb: [0.913725, 1.0, 0.941176], alpha: 0.32, offset: 0.0 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.2, offset: 0.34 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.06, offset: 0.68 }, Stop { rgb: [1.0, 0.760784, 0.278431], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [800.0, 930.0],
                radius: [640.0, 250.24],
                opacity: 1.0,
                stops: [Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.22, offset: 0.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.07, offset: 0.55 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }],
            },
        ],
        stars: StarStats {
            count: 235,
            radius: [0.6, 2.2],
            opacity: [0.08, 0.9],
            warm_fraction: 0.161702,
        },
        ridges: 1,
    },
    SceneSky {
        name: "utils",
        base: [Stop { rgb: [0.007843, 0.039216, 0.019608], alpha: 1.0, offset: 0.0 }, Stop { rgb: [0.023529, 0.101961, 0.133333], alpha: 1.0, offset: 0.52 }, Stop { rgb: [0.039216, 0.184314, 0.192157], alpha: 1.0, offset: 0.86 }, Stop { rgb: [0.039216, 0.184314, 0.192157], alpha: 1.0, offset: 1.0 }],
        overlays: [
            Overlay {
                kind: 1,
                rect: [0.0, 0.0, 1600.0, 1000.0],
                center: [800.0, 620.0],
                radius: [992.0, 620.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.42, offset: 0.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.12, offset: 0.5 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }],
            },
            Overlay {
                kind: 0,
                rect: [0.0, 340.0, 1600.0, 660.0],
                center: [0.0, 0.0],
                radius: [1.0, 1.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.007843, 0.039216, 0.019608], alpha: 0.0, offset: 0.0 }, Stop { rgb: [0.007843, 0.039216, 0.019608], alpha: 0.26, offset: 0.55 }, Stop { rgb: [0.007843, 0.039216, 0.019608], alpha: 0.7, offset: 1.0 }, Stop { rgb: [0.007843, 0.039216, 0.019608], alpha: 0.7, offset: 1.0 }],
            },
            Overlay {
                kind: 1,
                rect: [0.0, 0.0, 1600.0, 1000.0],
                center: [800.0, 420.0],
                radius: [1248.0, 780.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.0, offset: 0.0 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.0, offset: 0.55 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.45, offset: 1.0 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.45, offset: 1.0 }],
            },
        ],
        nebulae: [
            Nebula {
                center: [451.0, 341.0],
                radius: [325.0, 299.975],
                opacity: 0.17,
                stops: [Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [1380.0, 287.0],
                radius: [551.0, 283.765],
                opacity: 0.18,
                stops: [Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [917.0, 267.0],
                radius: [559.0, 229.19],
                opacity: 0.2,
                stops: [Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [159.0, 214.0],
                radius: [414.0, 298.08],
                opacity: 0.17,
                stops: [Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [619.0, 489.0],
                radius: [539.0, 289.982],
                opacity: 0.19,
                stops: [Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [800.0, 600.0],
                radius: [330.0, 299.97],
                opacity: 1.0,
                stops: [Stop { rgb: [0.913725, 1.0, 0.941176], alpha: 0.32, offset: 0.0 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.2, offset: 0.34 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.06, offset: 0.68 }, Stop { rgb: [0.078431, 0.878431, 0.639216], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [800.0, 930.0],
                radius: [640.0, 250.24],
                opacity: 1.0,
                stops: [Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.22, offset: 0.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.07, offset: 0.55 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.490196, 1.0, 0.658824], alpha: 0.0, offset: 1.0 }],
            },
        ],
        stars: StarStats {
            count: 235,
            radius: [0.6, 2.2],
            opacity: [0.08, 0.9],
            warm_fraction: 0.161702,
        },
        ridges: 0,
    },
    SceneSky {
        name: "settings",
        base: [Stop { rgb: [0.015686, 0.039216, 0.023529], alpha: 1.0, offset: 0.0 }, Stop { rgb: [0.101961, 0.078431, 0.188235], alpha: 1.0, offset: 0.52 }, Stop { rgb: [0.047059, 0.164706, 0.082353], alpha: 1.0, offset: 0.86 }, Stop { rgb: [0.047059, 0.164706, 0.082353], alpha: 1.0, offset: 1.0 }],
        overlays: [
            Overlay {
                kind: 1,
                rect: [0.0, 0.0, 1600.0, 1000.0],
                center: [800.0, 620.0],
                radius: [992.0, 620.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.42, offset: 0.0 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.12, offset: 0.5 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.0, offset: 1.0 }],
            },
            Overlay {
                kind: 0,
                rect: [0.0, 340.0, 1600.0, 660.0],
                center: [0.0, 0.0],
                radius: [1.0, 1.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.015686, 0.039216, 0.023529], alpha: 0.0, offset: 0.0 }, Stop { rgb: [0.015686, 0.039216, 0.023529], alpha: 0.26, offset: 0.55 }, Stop { rgb: [0.015686, 0.039216, 0.023529], alpha: 0.7, offset: 1.0 }, Stop { rgb: [0.015686, 0.039216, 0.023529], alpha: 0.7, offset: 1.0 }],
            },
            Overlay {
                kind: 1,
                rect: [0.0, 0.0, 1600.0, 1000.0],
                center: [800.0, 420.0],
                radius: [1248.0, 780.0],
                opacity: 1.0,
                stops: [Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.0, offset: 0.0 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.0, offset: 0.55 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.45, offset: 1.0 }, Stop { rgb: [0.0, 0.0, 0.0], alpha: 0.45, offset: 1.0 }],
            },
        ],
        nebulae: [
            Nebula {
                center: [222.0, 478.0],
                radius: [552.0, 230.736],
                opacity: 0.15,
                stops: [Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [965.0, 558.0],
                radius: [337.0, 167.152],
                opacity: 0.1,
                stops: [Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [718.0, 144.0],
                radius: [307.0, 212.137],
                opacity: 0.21,
                stops: [Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [137.0, 418.0],
                radius: [534.0, 285.156],
                opacity: 0.12,
                stops: [Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [624.0, 83.0],
                radius: [551.0, 289.826],
                opacity: 0.18,
                stops: [Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.55, offset: 0.0 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.16, offset: 0.55 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [800.0, 600.0],
                radius: [330.0, 299.97],
                opacity: 1.0,
                stops: [Stop { rgb: [0.913725, 1.0, 0.941176], alpha: 0.32, offset: 0.0 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.2, offset: 0.34 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.06, offset: 0.68 }, Stop { rgb: [0.121569, 0.682353, 0.333333], alpha: 0.0, offset: 1.0 }],
            },
            Nebula {
                center: [800.0, 930.0],
                radius: [640.0, 250.24],
                opacity: 1.0,
                stops: [Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.22, offset: 0.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.07, offset: 0.55 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }, Stop { rgb: [0.2, 1.0, 0.4], alpha: 0.0, offset: 1.0 }],
            },
        ],
        stars: StarStats {
            count: 235,
            radius: [0.6, 2.2],
            opacity: [0.08, 0.9],
            warm_fraction: 0.161702,
        },
        ridges: 1,
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Scene;

    #[test]
    fn у_каждого_раздела_есть_своё_небо() {
        // Порядок не важен: сцену шейдер ищет по имени. Важно, что у каждого
        // раздела есть ровно одно небо и лишних сцен нет.
        for scene in Scene::ALL {
            let matches = SKIES.iter().filter(|sky| sky.name == scene.name()).count();
            assert_eq!(matches, 1, "у раздела {} не своё небо", scene.name());
        }
        assert_eq!(SKIES.len(), Scene::ALL.len(), "лишние сцены неба");
    }

    #[test]
    fn у_каждой_сцены_полный_набор_слоёв() {
        for sky in SKIES.iter() {
            assert_eq!(sky.base.len(), 4, "{}: стопов базы", sky.name);
            assert_eq!(sky.overlays.len(), 3, "{}: заливок", sky.name);
            assert_eq!(sky.nebulae.len(), 7, "{}: туманностей", sky.name);
        }
    }

    #[test]
    fn стопы_градиентов_идут_по_порядку_от_нуля_до_единицы() {
        for sky in SKIES.iter() {
            let check = |stops: &[Stop], what: &str| {
                assert!(
                    (stops[0].offset - 0.0).abs() < 1e-4,
                    "{}: первый стоп не в нуле ({})",
                    what,
                    stops[0].offset
                );
                assert!(
                    (stops[3].offset - 1.0).abs() < 1e-4,
                    "{}: последний стоп не в единице ({})",
                    what,
                    stops[3].offset
                );
                for pair in stops.windows(2) {
                    assert!(
                        pair[0].offset <= pair[1].offset,
                        "{}: стопы идут не по порядку",
                        what
                    );
                }
            };
            check(&sky.base, &format!("{}: база", sky.name));
            for (index, overlay) in sky.overlays.iter().enumerate() {
                check(&overlay.stops, &format!("{}: заливка {}", sky.name, index));
            }
            for (index, nebula) in sky.nebulae.iter().enumerate() {
                check(&nebula.stops, &format!("{}: туманность {}", sky.name, index));
            }
        }
    }

    #[test]
    fn заливки_и_туманности_помещаются_в_опорный_кадр() {
        for sky in SKIES.iter() {
            for overlay in sky.overlays.iter() {
                if overlay.kind == 1 {
                    assert!(
                        overlay.radius[0] > 0.0 && overlay.radius[1] > 0.0,
                        "{}: у радиальной заливки нулевой радиус",
                        sky.name
                    );
                }
            }
            for nebula in sky.nebulae.iter() {
                assert!(
                    nebula.radius[0] > 0.0 && nebula.radius[1] > 0.0,
                    "{}: у туманности нулевой радиус",
                    sky.name
                );
            }
        }
    }
}
