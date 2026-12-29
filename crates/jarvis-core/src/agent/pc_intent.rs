//! Closed vocabulary for local desktop input. The first alias of every row
//! also drives the on-device reference. Never interpret text as shell input.
use crate::desktop_intent::percent;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    Mute(bool),
    Toggle,
    Read,
    Set(u8),
    Step(i16),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Wifi,
    Bluetooth,
    Theme,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    Audio(Sound),
    SoundHelp,
    Brightness(u8),
    Change(Setting, Option<bool>),
    SwitchKeyboard,
    Player(&'static str),
    Window(&'static str),
    App(&'static str, &'static str),
    Folder(&'static str),
    Site(&'static str),
    Panel(&'static str),
    Scroll(bool),
    Stats,
    Battery,
    Frontmost,
    Clock,
    Date,
    Screenshot,
    Lock,
    Sleep,
    Help,
    InvalidLevel,
}
use Intent::*;
use Setting::*;
use Sound::*;

pub type Group = (&'static str, &'static [(&'static str, Intent)]);
pub const GROUPS: &[Group] = &[
    (
        "Звук",
        &[
            (
                "выключи звук|отключи звук|выруби звук|выключи системный звук|убери звук|выключи звук на маке|выключи звук на компьютере|выключи звук системы|заглуши звук|заглуши компьютер|заглуши динамики|заглуши систему|отключи системный звук|поставь на мьют|мьютни систему|отключи звук на компьютере|отключи динамики|убрать звук|выключить звук|без звука|режим без звука|включи беззвучный режим|замьюти|замьюти звук|замуть звук|включи мьют|мьют|мют|мьют звук|мьютни|мьютни звук|мут|mute|mute sound|mute audio|mute volume|mute system|sound off|volume mute|volume_mute|sound_mute",
                Audio(Mute(true)),
            ),
            (
                "верни звук|включи звук|вруби звук|верни системный звук|убери мут|сними мут|сними с мьюта|верни громкость|включи системный звук|включи звук на компьютере|включи звук на маке|включи динамики|включить звук|сними заглушение|убери беззвучный режим|отключи беззвучный режим|выключи беззвучный режим|отключи мьют|сними мьют|убери мьют|размьюти|размуть|размьюти звук|анмьют|анмют|анмут|unmute|unmute sound|unmute audio|unmute volume|unmute system|sound on|volume_unmute|sound_unmute",
                Audio(Mute(false)),
            ),
            (
                "переключи звук|переключи мьют|toggle mute|toggle_mute|mute toggle",
                Audio(Toggle),
            ),
            (
                "на сколько процентов стоит громкость|какой уровень громкости|проверь громкость|какая громкость|громкость|уровень громкости|скажи громкость|какая сейчас громкость|какая громкость сейчас|покажи громкость|звук включен|включен ли звук|проверь звук|volume|volume status|sound_read",
                Audio(Read),
            ),
            (
                "повысь звук|подними громкость|сделай музыку погромче|сделай звук погромче|увеличь звук|повысь громкость|громче|погромче|сделай громче|сделай погромче|прибавь звук|прибавь громкость|добавь громкость|увеличь громкость|прибавь громкости|сделай музыку громче|сделай звук громче|volume up|volume_up|sound_up",
                Audio(Step(5)),
            ),
            (
                "понизь громкость|понизь звук|уменьши звук|сделай звук потише|сделай музыку потише|тише|потише|сделай тише|сделай потише|убавь звук|убавь громкость|уменьши громкость|сделай музыку тише|сделай звук тише|volume down|volume_down|sound_down",
                Audio(Step(-5)),
            ),
            (
                "ты можешь управлять звуком|умеешь менять громкость|ты умеешь менять громкость|можешь ли ты управлять звуком|ты можешь менять громкость|можешь ли ты менять громкость|ты умеешь управлять звуком|почему ты не можешь менять громкость|почему ты не можешь управлять звуком|у тебя есть инструмент для звука|управлять звуком|управлять громкостью|менять громкость",
                SoundHelp,
            ),
            ("громкость на 40 процентов", Audio(Set(40))),
            ("прибавь громкость на 10", Audio(Step(10))),
            ("убавь громкость на 15", Audio(Step(-15))),
            (
                "громкость наполовину|громкость на половину|половина громкости|громкость на половину мощности",
                Audio(Set(50)),
            ),
            (
                "громкость на максимум|максимальная громкость|звук на максимум|поставь громкость на максимум",
                Audio(Set(100)),
            ),
            (
                "громкость на минимум|минимальная громкость|звук на минимум|поставь громкость на минимум",
                Audio(Set(1)),
            ),
        ],
    ),
    (
        "Плеер",
        &[
            (
                "поставь музыку на паузу|поставь песню на паузу|поставь трек на паузу|поставь на паузу музыку|приостанови музыку|останови музыку|останови трек|пауза музыки|пауза плеера|выключи музыку|пауза трека|pause music|pause player|media_pause",
                Player("pause"),
            ),
            (
                "продолжи музыку|продолжай музыку|возобнови музыку|сними музыку с паузы|включи музыку|запусти музыку|продолжи воспроизведение|включи плеер|play music|resume music|media_play",
                Player("play"),
            ),
            (
                "следующий трек|следующую песню|следующая песня|другая песня|включи следующий трек|включи следующую песню|переключи трек|переключи музыку|пропусти трек|next track|media_next",
                Player("next"),
            ),
            (
                "предыдущий трек|прошлый трек|включи предыдущий трек|предыдущая песня|прошлая песня|previous track|media_previous",
                Player("previous"),
            ),
            (
                "что сейчас играет|что играет|что за песня|какая песня играет|назови трек|какой трек играет|now playing",
                Player("identify"),
            ),
            (
                "перемотай на 10 секунд вперед|на 10 секунд вперед|на десять секунд вперед|перемотай на десять секунд вперед|перемотай вперед на 10 секунд|перемотай вперед на десять секунд",
                Player("forward"),
            ),
            (
                "перемотай на 10 секунд назад|на 10 секунд назад|на десять секунд назад|перемотай на десять секунд назад|перемотай назад на 10 секунд|перемотай назад на десять секунд",
                Player("back"),
            ),
        ],
    ),
    (
        "Экран и система",
        &[
            ("яркость на 60 процентов", Brightness(60)),
            (
                "включи темную тему|темная тема|включи темный режим|темный режим|включи темное оформление|dark mode",
                Change(Theme, Some(true)),
            ),
            (
                "включи светлую тему|светлая тема|выключи темную тему|отключи темный режим|светлый режим|light mode",
                Change(Theme, Some(false)),
            ),
            (
                "какая тема включена|какая тема|проверь тему",
                Change(Theme, None),
            ),
            (
                "смени раскладку|переключи раскладку|поменяй раскладку|переключи язык клавиатуры|смени язык ввода|поменяй язык клавиатуры|switch keyboard",
                SwitchKeyboard,
            ),
            (
                "сделай скриншот|скриншот|сделай снимок экрана|снимок экрана|сфотографируй экран|screenshot",
                Screenshot,
            ),
            (
                "заблокируй экран|заблокируй компьютер|заблокируй мак|заблокируй пк|lock screen",
                Lock,
            ),
            (
                "переведи компьютер в спящий режим|усыпи компьютер|усыпь компьютер|усыпи мак|усыпь мак|режим сна компьютера|переведи мак в спящий режим|sleep computer",
                Sleep,
            ),
            (
                "какой заряд батареи|заряд батареи|сколько заряда|сколько осталось заряда|какой заряд|уровень заряда|заряд аккумулятора|сколько процентов батареи|сколько еще заряда осталось|сколько заряда осталось|сколько процентов осталось на батарее|какой сейчас заряд аккумулятора|какой заряд аккумулятора|какой сейчас заряд батареи|battery",
                Battery,
            ),
            (
                "информация о системе|расскажи о компьютере|какая система|какая версия системы|какая версия macos|какая версия windows|покажи информацию о системе|сведения о системе|system info",
                Stats,
            ),
            (
                "который час|который сейчас час|сколько времени|сколько сейчас времени|сколько время|сколько сейчас время|время|точное время|текущее время|какое сейчас время|сколько времени сейчас|который час сейчас|сколько на часах|сколько сейчас на часах|time",
                Clock,
            ),
            (
                "какое сегодня число|какая сегодня дата|сегодняшняя дата|какая дата|дата|какое число сегодня|сегодняшнюю дату|какой сегодня день месяца|date",
                Date,
            ),
        ],
    ),
    (
        "Связь",
        &[
            (
                "включи wi-fi|включить wi-fi|вруби wi-fi|wi-fi on",
                Change(Wifi, Some(true)),
            ),
            (
                "выключи wi-fi|отключи wi-fi|выключить wi-fi|wi-fi off",
                Change(Wifi, Some(false)),
            ),
            (
                "проверь wi-fi|включен ли wi-fi|wi-fi включен|статус wi-fi|статус сети wi-fi|wi-fi status",
                Change(Wifi, None),
            ),
            (
                "включи bluetooth|включить bluetooth|bluetooth on",
                Change(Bluetooth, Some(true)),
            ),
            (
                "отключи bluetooth|выключи bluetooth|выключить bluetooth|bluetooth off",
                Change(Bluetooth, Some(false)),
            ),
            (
                "проверь bluetooth|bluetooth включен|включен ли bluetooth|статус bluetooth|bluetooth status",
                Change(Bluetooth, None),
            ),
        ],
    ),
    (
        "Окна и вкладки",
        &[
            (
                "какое окно активно|какое окно открыто|что за окно|какое приложение открыто|активное окно|active window",
                Frontmost,
            ),
            (
                "покажи список окон|список окон|какие окна открыты|покажи все окна|list windows",
                Window("list"),
            ),
            (
                "сверни активное окно|сверни текущее окно|сверни это окно|minimize window",
                Window("minimize"),
            ),
            (
                "разверни активное окно|разверни текущее окно|разверни это окно|maximize window",
                Window("maximize"),
            ),
            (
                "активное окно на весь экран|переключи полноэкранный режим|разверни активное окно на весь экран|fullscreen",
                Window("fullscreen"),
            ),
            (
                "новая вкладка|новую вкладку|создай новую вкладку|открой новую вкладку|открой вкладку|new tab",
                Window("tab_new"),
            ),
            (
                "закрой вкладку|закрой активную вкладку|закрой текущую вкладку|close tab",
                Window("tab_close"),
            ),
            (
                "верни вкладку|верни закрытую вкладку|восстанови вкладку|восстанови закрытую вкладку|reopen tab",
                Window("tab_restore"),
            ),
            (
                "следующая вкладка|перейди на следующую вкладку|переключи вкладку|next tab",
                Window("tab_next"),
            ),
            (
                "предыдущая вкладка|перейди на предыдущую вкладку|прошлая вкладка|previous tab",
                Window("tab_prev"),
            ),
            (
                "прокрути вниз|пролистай вниз|листай вниз|скролл вниз|scroll down",
                Scroll(false),
            ),
            (
                "прокрути вверх|пролистай вверх|листай вверх|скролл вверх|scroll up",
                Scroll(true),
            ),
        ],
    ),
    (
        "Программы и папки",
        &[
            (
                "открой браузер|запусти браузер|open browser",
                App("браузер", "браузер"),
            ),
            (
                "открой калькулятор|калькулятор|запусти калькулятор|calculator",
                App("Calculator", "calc"),
            ),
            (
                "открой файловый менеджер|открой проводник|открой файндер|открой finder|открой файндер мак",
                App("Finder", "explorer"),
            ),
            (
                "открой текстовый редактор|открой блокнот|запусти блокнот",
                App("TextEdit", "notepad"),
            ),
            (
                "открой мониторинг системы|открой диспетчер задач|запусти мониторинг системы|диспетчер задач",
                App("Activity Monitor", "taskmgr"),
            ),
            (
                "открой системные настройки|открой настройки системы|открой настройки компьютера|открой настройки мака",
                App("System Settings", "ms-settings:"),
            ),
            (
                "открой загрузки|открой папку загрузок|покажи загрузки|downloads",
                Folder("Downloads"),
            ),
            (
                "открой документы|открой папку документы|покажи документы",
                Folder("Documents"),
            ),
            (
                "открой папку рабочего стола|открой папку рабочий стол",
                Folder("Desktop"),
            ),
            (
                "открой домашнюю папку|открой домашний каталог|домашняя папка",
                Folder(""),
            ),
            ("открой папку музыки|открой папку музыка", Folder("Music")),
            (
                "открой папку изображений|открой папку картинки|открой папку изображения",
                Folder("Pictures"),
            ),
        ],
    ),
    (
        "Сайты",
        &[
            (
                "открой ютуб|открой ютюб|открой youtube|запусти ютуб",
                Site("https://www.youtube.com/"),
            ),
            (
                "открой гитхаб|открой github|открой гит хаб",
                Site("https://github.com/"),
            ),
            ("открой гугл|открой google", Site("https://www.google.com/")),
            ("открой яндекс|открой yandex", Site("https://ya.ru/")),
            (
                "открой яндекс музыку|открой яндекс музыка",
                Site("https://music.yandex.ru/"),
            ),
            (
                "открой википедию|открой wikipedia",
                Site("https://ru.wikipedia.org/"),
            ),
            ("открой хабр|открой habr", Site("https://habr.com/")),
            ("открой твич|открой twitch", Site("https://www.twitch.tv/")),
        ],
    ),
    (
        "Jarvis",
        &[
            (
                "покажи команды пк|покажи команды|команды пк|список команд|покажи список команд|локальные команды|что ты умеешь без нейросети|что ты умеешь без модели|команды без llm|команды компьютера|pc commands",
                Help,
            ),
            (
                "открой остров|раскрой остров|покажи остров|открой динамический остров",
                Panel("island"),
            ),
            (
                "сверни остров|закрой остров|убери остров",
                Panel("collapse"),
            ),
            (
                "покажи пульт|открой пульт|открой плеер на острове",
                Panel("remote"),
            ),
            (
                "открой задачи|покажи задачи|открой список задач",
                Panel("tasks"),
            ),
            ("запусти секундомер|включи секундомер", Panel("watch_start")),
            (
                "останови секундомер|поставь секундомер на паузу",
                Panel("watch_stop"),
            ),
            ("сбрось секундомер", Panel("watch_reset")),
            (
                "запусти фокус|начни фокус|начни фокус на 25 минут",
                Panel("focus"),
            ),
            (
                "открой настройки джарвиса|открой настройки jarvis|покажи настройки джарвиса",
                Panel("open_settings"),
            ),
            (
                "покажи историю команд|открой историю команд|покажи историю",
                Panel("pc_history"),
            ),
            (
                "открой модели|покажи модели|открой список моделей",
                Panel("pc_models"),
            ),
            ("открой дайв|открой dive|покажи дайв", Panel("dive")),
            ("включи озвучку|включи озвучку ответов", Panel("tts_on")),
            (
                "отключи озвучку|выключи озвучку|выключи озвучку ответов",
                Panel("tts_off"),
            ),
            (
                "включи мини режим|включи мини-режим|мини режим|мини-режим",
                Panel("mini_on"),
            ),
            (
                "выключи мини режим|выключи мини-режим|обычный режим",
                Panel("mini_off"),
            ),
        ],
    ),
];

fn clean(text: &str) -> String {
    let key = text
        .trim()
        .trim_end_matches(['.', '!', '?', ',', ';'])
        .to_lowercase()
        .replace('ё', "е")
        .replace(['‑', '–'], "-")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut s = key.as_str();
    for _ in 0..4 {
        if let Some(after) = [
            "джарвис",
            "jarvis",
            "пожалуйста",
            "будь добр",
            "можешь ли ты",
            "не мог бы ты",
            "можешь мне",
            "можешь сейчас",
            "можешь",
            "давай",
            "команда",
            "выполни команду",
            "please",
        ]
        .iter()
        .find_map(|p| s.strip_prefix(p).filter(|r| r.starts_with([' ', ',', ':'])))
        {
            s = after.trim_start_matches([' ', ',', ':']);
        } else {
            break;
        }
    }
    let s = s
        .strip_suffix(" пожалуйста")
        .or_else(|| s.strip_suffix(", пожалуйста"))
        .or_else(|| s.strip_suffix(" please"))
        .unwrap_or(s);
    let mut result = s.trim_end_matches([',', ' ']).to_owned();
    for (from, to) in [
        ("вай фай", "wi-fi"),
        ("вай-фай", "wi-fi"),
        ("вайфай", "wi-fi"),
        ("wifi", "wi-fi"),
        ("wi fi", "wi-fi"),
        ("блютуз", "bluetooth"),
        ("блютус", "bluetooth"),
        ("сделай мне ", "сделай "),
        ("поставь мне ", "поставь "),
        ("громкость звука", "громкость"),
        ("системную громкость", "громкость"),
        ("системная громкость", "громкость"),
        ("системный звук", "звук"),
        ("громкость на компьютере", "громкость"),
        ("громкость моего компьютера", "громкость"),
        ("громкость компьютера", "громкость"),
        ("громкость на пк", "громкость"),
        ("громкость на маке", "громкость"),
        ("громкость windows", "громкость"),
        ("громкость системы", "громкость"),
        ("звук на компьютере", "звук"),
        ("звук на маке", "звук"),
        ("звук на пк", "звук"),
        ("звук системы", "звук"),
    ] {
        if result.contains(from) {
            result = result.replace(from, to);
        }
    }
    result
}

fn level(key: &str) -> Option<Intent> {
    for (kind, prefixes) in [
        (
            1,
            &[
                "громче на ",
                "громче ",
                "добавь громкости на ",
                "сделай погромче на ",
                "повысь громкость на ",
                "подними громкость на ",
                "повысь звук на ",
                "прибавь громкость на ",
                "увеличь громкость на ",
                "сделай громче на ",
                "прибавь звук на ",
                "увеличь звук на ",
                "погромче на ",
                "volume up ",
            ][..],
        ),
        (
            -1,
            &[
                "тише на ",
                "тише ",
                "сделай потише на ",
                "убавь громкости на ",
                "понизь громкость на ",
                "понизь звук на ",
                "убавь громкость на ",
                "уменьши громкость на ",
                "сделай тише на ",
                "убавь звук на ",
                "уменьши звук на ",
                "потише на ",
                "volume down ",
            ],
        ),
        (
            2,
            &[
                "яркость экрана ",
                "сделай яркость экрана ",
                "яркость ",
                "сделай яркость ",
                "установи яркость ",
                "поставь яркость ",
                "поставь яркость экрана ",
                "установи яркость экрана ",
                "выставь яркость экрана ",
                "выставь яркость ",
                "set brightness ",
                "brightness ",
            ],
        ),
        (
            0,
            &[
                "громкость системы ",
                "звук компьютера на ",
                "поставь громкость на уровне ",
                "установи уровень громкости ",
                "выстави громкость ",
                "сделай громкость на уровне ",
                "поставь уровень громкости ",
                "выставь звук ",
                "выставить звук ",
                "сделай музыку на ",
                "set volume to ",
                "измени громкость ",
                "выставь громкость ",
                "увеличь громкость до ",
                "уменьши громкость до ",
                "подними громкость до ",
                "повысь громкость до ",
                "понизь громкость до ",
                "убавь громкость до ",
                "увеличь звук до ",
                "уменьши звук до ",
                "убавь звук до ",
                "звук до ",
                "громкость ",
                "звук на ",
                "сделай громкость ",
                "поставь громкость ",
                "установи громкость ",
                "сделай звук ",
                "поставь звук ",
                "установи звук ",
                "уровень громкости ",
                "громкость звука ",
                "volume ",
                "set volume ",
            ],
        ),
    ] {
        let Some(rest) = prefixes
            .iter()
            .filter_map(|p| key.strip_prefix(p))
            .min_by_key(|s| s.len())
        else {
            continue;
        };
        let raw = rest
            .strip_prefix("на ")
            .or_else(|| rest.strip_prefix("до "))
            .unwrap_or(rest)
            .trim();
        let raw = [" процентов", " процента", " процент", "%", " percent"]
            .iter()
            .find_map(|p| raw.strip_suffix(p))
            .unwrap_or(raw)
            .trim();
        let n = match raw {
            "половина" | "половину" | "половине" | "половину мощности" | "наполовину" => {
                Some(50)
            }
            "четверть" | "четверти" => Some(25),
            "три четверти" => Some(75),
            "максимум" => Some(100),
            "минимум" => Some(1),
            "одна" => Some(1),
            "две" => Some(2),
            _ => percent(raw),
        };
        if let Some(v) = n {
            return Some(match kind {
                2 => Brightness(v),
                0 => Audio(Set(v)),
                _ => Audio(Step(kind * i16::from(v))),
            });
        }
        // Reject out-of-range/negative inputs; never salvage a fragment as a different level.
        if raw
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '−'))
            || raw.starts_with("минус ")
        {
            return Some(InvalidLevel);
        }
    }
    None
}

// One-entry speculative classification. Only literal matches of the final
// utterance can reuse it. Do not retain free-form transcripts or contact names.
static PREVIEW: std::sync::Mutex<Option<(std::time::Instant, String, Intent)>> =
    std::sync::Mutex::new(None);
pub(crate) fn prepare(s: &str) {
    let matched = parse_uncached(s).filter(|i| agent_shortcut(*i));
    *PREVIEW.lock().unwrap_or_else(|e| e.into_inner()) =
        matched.map(|i| (std::time::Instant::now(), s.to_owned(), i));
}
pub fn parse(text: &str) -> Option<Intent> {
    if let Some((at, raw, i)) = PREVIEW.lock().unwrap_or_else(|e| e.into_inner()).take()
        && at.elapsed() < std::time::Duration::from_secs(3)
        && raw == text
    {
        return Some(i);
    }
    parse_uncached(text)
}
fn parse_uncached(text: &str) -> Option<Intent> {
    if text.len() > 512 || text.contains(['«', '»', '"', '“', '”', '\n', '\r', '`']) {
        return None;
    }
    let key = clean(text);
    if key.is_empty() {
        return None;
    }
    let prefix = [
        "режим агента",
        "агент",
        "дайв",
        "dive",
        "автопилот",
        "сделай сам",
        "выполни сам",
        "в фоне",
    ]
    .iter()
    .find_map(|p| {
        key.strip_prefix(p)
            .filter(|s| s.starts_with([' ', ',', ':']))
    });
    if let Some(after) = prefix {
        return parse_basic(&clean(after.trim_start_matches([' ', ',', ':'])))
            .filter(|i| agent_shortcut(*i));
    }
    for prefix in [
        "скажи мне ",
        "скажи ",
        "скажи, ",
        "подскажи ",
        "подскажи, ",
        "не подскажешь, ",
        "не подскажешь ",
        "назови ",
        "озвучь ",
        "покажи ",
    ] {
        if let Some(rest) = key.strip_prefix(prefix)
            && let Some(intent @ (Clock | Date | Battery | Player("identify"))) = parse_basic(rest)
        {
            return Some(intent);
        }
    }
    parse_basic(&key)
}
/// Only self-contained device operations are safe to lift out of a planner goal.
/// Launches, UI input, locks and power operations retain their original routes.
pub fn agent_shortcut(i: Intent) -> bool {
    matches!(
        i,
        Audio(_)
            | Player(_)
            | InvalidLevel
            | SoundHelp
            | Brightness(_)
            | Stats
            | Battery
            | Frontmost
            | Clock
            | Date
            | Help
            | Window("list")
    )
}
fn parse_basic(key: &str) -> Option<Intent> {
    use std::{collections::HashMap, sync::OnceLock};
    static INDEX: OnceLock<HashMap<&'static str, Intent>> = OnceLock::new();
    let index = INDEX.get_or_init(|| {
        let mut map = HashMap::with_capacity(640);
        for (_, group) in GROUPS {
            for &(names, intent) in *group {
                for name in names.split('|') {
                    map.entry(name).or_insert(intent);
                }
            }
        }
        map
    });
    index
        .get(key)
        .copied()
        .or_else(|| playback(key))
        .or_else(|| level(key))
}

// Consume exactly one media object and match the entire remaining request.
// Extra context (negation, title, room, app, delay) must not trigger transport.
fn playback(key: &str) -> Option<Intent> {
    if !key.contains([' ', ',', '—', '-', '‑']) {
        return None;
    }
    let normalized = key.replace([',', '—', '-', '‑'], " ");
    let mut object = false;
    let mut request = Vec::new();
    for word in normalized.split_whitespace() {
        match word {
            "музыка"
            | "музыку"
            | "музыки"
            | "музон"
            | "плеер"
            | "плеера"
            | "трек"
            | "трека"
            | "треку"
            | "песня"
            | "песню"
            | "песни"
            | "композиция"
            | "композицию"
            | "мелодию"
            | "воспроизведение"
            | "проигрывание"
            | "music"
            | "playback"
            | "song"
            | "track" => {
                if object {
                    return None;
                }
                object = true;
            }
            "этот" | "эту" | "текущую" | "текущий" | "сейчас" | "пожалуйста" | "the" | "ка" =>
            {
                continue;
            }
            _ => request.push(word),
        }
    }
    if !object {
        return None;
    }
    let request = request.join(" ");
    let action = match request.as_str() {
        "стоп"
        | "stop"
        | "pause"
        | "останови"
        | "остановить"
        | "пока останови"
        | "останови пока"
        | "приостанови"
        | "приостановить"
        | "выключи"
        | "выруби"
        | "отключи"
        | "на паузу"
        | "поставь на паузу"
        | "поставить на паузу"
        | "поставь пока на паузу" => "pause",
        "сними с паузы"
        | "снять с паузы"
        | "продолжи"
        | "продолжай"
        | "возобнови"
        | "возобновить"
        | "обратно включи"
        | "включи обратно"
        | "пусть играет дальше"
        | "resume"
        | "play" => "play",
        "скипни" | "пропусти" | "пропустить" | "next" | "переключи" => {
            "next"
        }
        "переключи на назад" | "previous" | "вернись к предыдущему" => {
            "previous"
        }
        "как называется"
        | "что за"
        | "что за звучит"
        | "что за играет"
        | "какая играет"
        | "какой играет"
        | "какая звучит"
        | "какой звучит" => "identify",
        other => {
            let direction = ["включи ", "можно ", "переключи на ", "поставь ", "верни "]
                .iter()
                .find_map(|prefix| other.strip_prefix(prefix))
                .unwrap_or(other);
            match direction {
                "следующий" | "следующая" | "следующую" => "next",
                "предыдущий" | "предыдущая" | "предыдущую" | "прошлый" | "прошлая" | "прошлую" => {
                    "previous"
                }
                _ => return None,
            }
        }
    };
    Some(Player(action))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_alias_and_help_row_works() {
        let mut unique = std::collections::BTreeSet::new();
        let mut rows = 0;
        for (_, entries) in GROUPS {
            for (names, intent) in *entries {
                rows += 1;
                for name in names.split('|') {
                    assert!(unique.insert(name), "{name}");
                    assert_eq!(parse(name), Some(*intent), "{name}");
                    assert_eq!(
                        parse(&format!("Джарвис, {name}, пожалуйста!")),
                        Some(*intent),
                        "{name}"
                    );
                }
            }
        }
        println!("{} entries, {} phrases", rows, unique.len());
    }
    #[test]
    fn avoid_false_actions() {
        for s in [
            "не выключай звук",
            "расскажи про mute",
            "как работает mute",
            "что значит mute",
            "почему выключился звук",
            "mute microphone",
            "почему громкость 20",
            "что будет если включить wi-fi",
            "Скажи «mute»",
            "открой ютуб и найди космос",
            "переключи звук в наушники",
            "отправь сообщение выключи звук",
            "включи звук и музыку",
            "выключи будильник",
            "не заблокируй компьютер",
            "открой файл",
            "удали всё",
            "выключи компьютер",
        ] {
            assert_eq!(parse(s), None, "{s}");
        }
    }
    #[test]
    fn spoken_clock_is_not_a_duration_or_foreign_time() {
        for request in [
            "Джарвис, скажи, который сейчас час?",
            "Сколько сейчас времени?",
            "Подскажи время",
            "Скажи мне время",
        ] {
            assert_eq!(parse(request), Some(Intent::Clock), "{request}");
        }
        for request in [
            "Сколько времени до поезда?",
            "Который час в Токио?",
            "Сколько времени осталось на таймере?",
        ] {
            assert_ne!(parse(request), Some(Intent::Clock), "{request}");
        }
    }
    #[test]
    fn numbers_and_stt() {
        for v in 0..=100 {
            assert_eq!(
                parse(&format!("поставь громкость на {v}%")),
                Some(Audio(Set(v)))
            );
        }
        for s in [
            "громкость -30",
            "громкость 105",
            "volume 200",
            "яркость 45.7",
            "громкость минус десять",
        ] {
            assert_eq!(parse(s), Some(InvalidLevel), "{s}");
        }
        assert_eq!(
            parse("Громкость на сорок пять процентов!"),
            Some(Audio(Set(45)))
        );
        assert_eq!(
            parse("прибавь громкость на двадцать"),
            Some(Audio(Step(20)))
        );
        assert_eq!(parse("тише на девять"), Some(Audio(Step(-9))));
        assert_eq!(parse("включи вай фай"), Some(Change(Wifi, Some(true))));
        assert_eq!(parse("включи блютус"), Some(Change(Bluetooth, Some(true))));
        assert_eq!(parse("МЬЮТ!"), Some(Audio(Mute(true))));
    }
}

#[cfg(test)]
#[test]
fn desktop_audio_phrases() {
    for (input, expected) in [
        (
            "Джарвис, агент, поставь мне громкость на компьютере на сорок процентов",
            Audio(Set(40)),
        ),
        ("Уменьши громкость до 25%", Audio(Set(25))),
        ("Уменьши громкость на 25%", Audio(Step(-25))),
        ("Дайв, выключи системный звук", Audio(Mute(true))),
        ("Агент сделай звук потише", Audio(Step(-5))),
        ("Ты можешь управлять звуком?", SoundHelp),
        ("какая сейчас громкость системы?", Audio(Read)),
    ] {
        assert_eq!(parse(input), Some(expected), "{input}");
    }
    for input in [
        "Подскажи куда нажать выключи звук",
        "Не выключай звук",
        "Наблюдай за окном поставь звук на 10",
        "скажи агент выключи звук",
        "Агент заблокируй компьютер",
    ] {
        assert_eq!(parse(input), None, "{input}");
    }
}

#[test]
fn direct_agent_excludes_power_and_composed_goals() {
    assert_eq!(
        parse("Агент, поставь яркость экрана на три четверти"),
        Some(Brightness(75))
    );
    assert_eq!(
        parse("можешь мне выставить звук на 30 процентов"),
        Some(Audio(Set(30)))
    );
    assert_eq!(
        parse("сделай потише на 15 процентов"),
        Some(Audio(Step(-15)))
    );
    assert_eq!(parse("set volume to 64%"), Some(Audio(Set(64))));
    assert_eq!(parse("Агент, заблокируй экран"), None);
    assert_eq!(parse("Агент, сделай потише и отправь сообщение"), None);
    assert_eq!(parse("Ты знаешь, как сделать звук потише?"), None);
}

#[test]
fn no_execution_on_revised_voice() {
    prepare("выключи звук");
    assert_eq!(parse("не выключай звук"), None);
    prepare("громкость на 30 процентов");
    assert_eq!(parse("громкость на 35 процентов"), Some(Audio(Set(35))));
    prepare("громкость на 60 процентов");
    assert_eq!(parse("громкость на 60 процентов"), Some(Audio(Set(60))));
}
