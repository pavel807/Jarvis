//! Локальный роутер: решает "это действие или разговор" и добавляет
//! подсказки. Не ограничивает набор инструментов — LLM сама выбирает
//! между специализированными и универсальным shell.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Intent {
    /// Пользователь просит что-то сделать (открыть, запустить, выполнить).
    Action,
    /// Обычный вопрос или болтовня.
    Chat,
}

/// Действие с указанием на конкретный объект на машине пользователя.
const UNAMBIGUOUS: &[&str] = &[
    "открой",
    "открыть",
    "запусти",
    "запустить",
    "включи",
    "включить",
    "выключи",
    "выключить",
    "закрой",
    "закрыть",
    "останови",
    "поставь",
    "поставить",
    "установи",
    "заведи",
    "завести",
    "вруби",
    "удали",
    "удалить",
    "перемести",
    "переименуй",
    "сохрани",
    "сохранить",
    "загрузи",
    "выполни",
    "выполнить",
    "терминал",
    "shell",
    "скрипт",
    "сверни",
    "разверни",
    "минимизируй",
    // Раскладка окон и столы: «перенеси окно на стол 2», «расположи окна
    // рядом». Раньше уезжали в разговорную ветку, где каталога инструментов
    // нет, и модель выдумывала несуществующий инструмент.
    "перенеси",
    "размести",
    "расположи",
    "заблокируй",
    "усыпи",
    "перезагрузи",
    "скриншот",
    "приглуши",
    "переключись",
    "переключи",
    "отправь",
    "сделай громче",
    "сделай тише",
    "сделай ярче",
    "сделай темнее",
    // Громкость/яркость бывают сформулированы через «убавь/прибавь»: на
    // живом стенде «убавь громкость на двадцать процентов» уходило в
    // разговорную ветку, и модель отказывалась («не имею доступа»).
    "убавь",
    "убавить",
    "прибавь",
    "прибавить",
    "понизь",
    "повысь",
    "поставь таймер",
    "поставь будильник",
    "заведи таймер",
    "заведи будильник",
    "добавь задачу",
    "выполни задачу",
    "что в задачнике",
    "почисти",
    "запомни",
    "прочитай буфер",
    "скопируй в буфер",
    "нажми",
    "нажать",
    "введи",
    "ввести",
    "напечатай",
    "напечатать",
    "набери",
    "вставь",
    "вставить",
    "выдели",
    "напиши текст",
    "кликни",
    "прокрути",
    "выключи компьютер",
    "отправь сообщение",
    "напиши сообщение",
    "запиши задачу",
    "поставь напоминание",
    "заведи напоминание",
];

/// Может быть и действием, и вопросом. Решает окружение.
const AMBIGUOUS_VERBS: &[&str] = &[
    "покажи",
    "показать",
    "напиши",
    "написать",
    "посмотри",
    "посмотреть",
    "найди",
    "найти",
    "проверь",
    "проверить",
    "посчитай",
    "посчитать",
    "вычисли",
    "переведи",
    "перевести",
    "сделай",
    "создай",
    "создать",
    "настрой",
    "настроить",
    "измени",
    "изменить",
    "поменяй",
    "поменять",
    "узнай",
    "определи",
    "запиши",
    "спой",
    "расскажи",
    "прочитай",
    "поищи",
    "глянь",
];

/// Действие, названное существительным: «поставь таймер», «выполни команду».
const ACTION_NOUNS: &[&str] = &[
    "таймер",
    "будильник",
    "напоминание",
    "напоминалку",
    "задачу",
    "задачник",
    "команду",
    "скрипт",
    "терминал",
    "файл",
    "папку",
    "буфер",
    "обмена",
    "скриншот",
    "снимок",
    "громкость",
    "яркость",
    "окно",
    "программу",
    "приложение",
    "сайт",
    "ссылку",
    "сообщение",
    "заметку",
    "событие",
    "встречу",
    "музыку",
    "трек",
    "плеер",
    "число",
    "время",
    "клавишу",
    "клавиатуру",
    "мышь",
    "курсор",
    "текст",
    "окна",
    "стол",
    "воркспейс",
];

/// Абстрактные понятия: с ними действие невозможно физически. Именно из-за
/// них «покажи смысл жизни» раньше превращалось в выдуманный tool-вызов.
const ABSTRACT_OBJECTS: &[&str] = &[
    "смысл",
    "смысла",
    "жизни",
    "жизнь",
    "любовь",
    "любви",
    "счастье",
    "счастья",
    "совесть",
    "совести",
    "идею",
    "идея",
    "идеи",
    "фразу",
    "фраза",
    "фразы",
    "стих",
    "стихотворение",
    "анекдот",
    "шутку",
    "сказку",
    "историю",
    "рассказ",
    "правду",
    "философию",
    "разницу",
    "разница",
    "причину",
    "причина",
    "теорию",
    "теория",
    "мнение",
    "совет",
    "ответ",
    "вопрос",
    "вопрос",
    "аналогию",
    "вывод",
    "итог",
];

/// Вопросительные зачины. Сильнее слабого глагола: «сколько у меня пенсия» —
/// это вопрос, а не просьба что-то выполнить.
const QUESTION_MARKERS: &[&str] = &[
    "сколько",
    "почему",
    "зачем",
    "отчего",
    "какой",
    "какая",
    "какое",
    "какие",
    "каком",
    "какую",
    "который",
    "которая",
    "кто",
    "кого",
    "кому",
    "чем",
    "чём",
    "что",
    "чего",
    "чему",
    "где",
    "куда",
    "когда",
    "как",
    "насколько",
    "правда ли",
    "верно ли",
    "можно ли",
    "стоит ли",
    "нужно ли",
    "есть ли",
    "ли",
];

/// Вопрос о самих внутренностях машины — это настоящее действие (диагностика),
/// хотя по форме похоже на вопрос.
const SYSTEM_QUESTION_NOUNS: &[&str] = &[
    "заряд",
    "батарея",
    "батареи",
    "память",
    "озу",
    "свободного",
    "места",
    "диска",
    "процессор",
    "версия",
    "сборка",
    "система",
    "макос",
    "макоса",
    "macos",
    "uptime",
    "нагрузка",
    "температура",
    "процессора",
    "видеокарта",
    "айпи",
    "ip",
    "сеть",
    "подключение",
    "модель",
    "конфигурация",
];

/// Фразы, у которых действие очевидно по форме целиком.
const ACTION_PHRASES: &[&str] = &[
    "какая у меня версия",
    "какие у меня настройки",
    "что там с",
    "сделай погромче",
    "сделай потише",
    "что в задачнике",
    "что по задачам",
    "покажи список окон",
    "покажи окна",
    // Геометрия окна: глагола в этих фразах нет («во весь левый край»).
    "во весь левый край",
    "во весь правый край",
    "на левую половину",
    "на правую половину",
    "на левой половине",
    "на правой половине",
    "прочитай буфер",
    "что в буфере",
    "какой сегодня день",
    "какое сегодня число",
    "какой сейчас год",
    "что у меня на экране",
    "температура процессора",
    "температура видеокарты",
    "температура cpu",
    "температура gpu",
    "загрузка процессора",
    "загрузка памяти",
];

/// Просьбы, которые звучат как команда, но выполняются ответом, а не
/// инструментом: перевод, объяснение, пересказ.
const ANSWER_PHRASES: &[&str] = &[
    "переведи",
    "перевести",
    "перевод",
    "объясни",
    "объяснить",
    "как будет",
    "как переводится",
    "что значит",
    "растолкуй",
    "поясни",
];

/// Обороты, которые делают просьбу вопросом о человеке или о мире, а не о
/// машине. При них «температура», «загрузка», «версия» и подобные слова не
/// означают диагностику устройства.
const NON_SYSTEM_CONTEXT: &[&str] = &[
    "тела",
    "простуде",
    "болезни",
    "человека",
    "кипения",
    "плавления",
    "воздуха",
    "воды",
    "мозга",
    "сна",
    "печати",
    "английски",
    "английский",
    "английского",
    "немецкий",
    "французский",
];

fn normalize(text: &str) -> String {
    text.to_lowercase()
        .replace(['ё'], "е")
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn has_word(words: &[String], set: &[&str]) -> bool {
    words
        .iter()
        .any(|w| set.iter().any(|s| s.replace('ё', "е") == *w))
}

/// Классифицирует запрос как действие или разговор.
///
/// Раньше это был список префиксов с `starts_with`: «покажи мне смысл этой
/// фразы», «сколько у меня будет пенсия», «температура кипения воды» и ещё
/// десять живых фраз уезжали в action-ветку. А там включается принудительный
/// prefill `<tool>{"name":"` — модель лишена возможности ответить текстом и
/// обязана выдумать инструмент. Отсюда «галлюцинирует» и «отвечает не по делу».
///
/// Теперь решает скоринг: вопросительный зачин и абстрактный объект гасят
/// действие, явный объект на машине — включают.
pub fn classify(text: &str) -> Intent {
    classify_detailed(text).intent
}

/// Подробный вердикт: интент и уверенность в нём (0.0..=1.0).
/// Неуверенный `Action` — повод не форсировать tool-блок.
pub fn classify_detailed(text: &str) -> Verdict {
    let compact = normalize(text);
    if compact.is_empty() {
        return Verdict::chat();
    }
    let normalized_phrases: Vec<String> = ACTION_PHRASES.iter().map(|p| normalize(p)).collect();
    let words: Vec<String> = compact.split_whitespace().map(str::to_string).collect();

    // Оборот про человека или про мир, а не про машину: «температура тела»,
    // «загрузка мозга» — это не диагностика устройства.
    let non_system = NON_SYSTEM_CONTEXT
        .iter()
        .any(|p| compact.contains(&normalize(p)));

    // 0. Чтение состояния среды — цель для агента, у которого есть
    // наблюдение и ui_read: «прочитай непрочитанные в телеграме» — это
    // задача, а не болтовня, каким бы ни был глагол.
    if reads_state(text) {
        return Verdict::action(0.9);
    }

    // 1. Явное действие целиком — до всякой аналитики. Короткие фразы
    // («температура тела») уступают контексту: они слишком общие.
    if normalized_phrases
        .iter()
        .any(|p| compact.contains(p.as_str()) && (p.split_whitespace().count() > 2 || !non_system))
    {
        return Verdict::action(1.0);
    }

    // 2. Просьба, которая выполняется ответом, а не инструментом:
    // «переведи это на английский», «объясни, как работает TCP».
    if words.first().is_some_and(|first| {
        ANSWER_PHRASES
            .iter()
            .any(|p| normalize(p).split_whitespace().next() == Some(first.as_str()))
    }) {
        return Verdict::chat();
    }

    // 3. Явный объект на машине плюс слабый глагол — действие.
    let explicit_object = has_word(&words, ACTION_NOUNS);
    let system_question = has_word(&words, SYSTEM_QUESTION_NOUNS) && !non_system;
    let question = has_word(&words, QUESTION_MARKERS);
    let abstract_object = has_word(&words, ABSTRACT_OBJECTS);
    let unambiguous = has_word(&words, UNAMBIGUOUS);
    let ambiguous = has_word(&words, AMBIGUOUS_VERBS);

    // Диагностика машины вопросом: «сколько у меня свободного места».
    // Важнее абстрактных слов: «места» попадает и туда, и сюда.
    if system_question {
        return Verdict::action(0.8);
    }
    // Однозначный глагол — это действие: «открой хром», «поставь таймер»,
    // «выключи музыку». Абстрактный объект его не отменяет.
    if unambiguous {
        return Verdict::action(if explicit_object { 0.95 } else { 0.85 });
    }
    if ambiguous && explicit_object && !non_system {
        return Verdict::action(0.75);
    }
    // С абстрактным объектом действие невозможно физически: «найди смысл жизни».
    if abstract_object {
        return Verdict::chat();
    }
    // Слабый глагол без объекта и с вопросом — это разговор.
    if question {
        return Verdict::chat();
    }
    if ambiguous {
        return Verdict::action(0.5);
    }

    Verdict::chat()
}

/// Вердикт роутера.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Verdict {
    pub intent: Intent,
    /// Насколько роутер уверен. Для `Action` ниже 0.6 — не форсировать
    /// tool-блок: пусть модель может ответить текстом.
    pub confidence: f32,
}

impl Verdict {
    fn action(confidence: f32) -> Self {
        Self {
            intent: Intent::Action,
            confidence,
        }
    }

    fn chat() -> Self {
        Self {
            intent: Intent::Chat,
            confidence: 0.0,
        }
    }
}

/// Явная просьба поискать в интернете. Сильнее эвристик про свежесть:
/// «да посмотри в интернете» не должно снова упираться в ответ из головы.
pub fn explicit_web_request(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    // «Кто такой X» / «что такое X» — вопрос о человеке/сущности: у 2B-модели
    // на незнакомые имена гарантированная галлюцинация, отвечать из весов
    // нельзя — только по выдаче поиска. Проверяем по началу фразы, чтобы не
    // задевать «расскажи другу, кто такой хоккеист» в середине мысли.
    const WHO_PREFIXES: &[&str] = &[
        "кто такой",
        "кто такая",
        "кто такие",
        "что за человек",
        "расскажи про",
        "расскажи о",
    ];
    if WHO_PREFIXES.iter().any(|p| t.starts_with(p)) {
        return true;
    }
    [
        "интернет",
        "погугли",
        "загугли",
        "в гугле",
        "в яндексе",
        "в сети",
    ]
    .iter()
    .any(|k| t.contains(k))
}

/// Слова-обёртки интернет-просьбы. Сам запрос — то, что от них осталось.
const WEB_FILLERS: &[&str] = &[
    "да",
    "ну",
    "а",
    "давай",
    "пожалуйста",
    "быстро",
    "сэр",
    "джарвис",
    "посмотри",
    "посмотреть",
    "поищи",
    "поискать",
    "поискай",
    "найди",
    "найти",
    "погугли",
    "загугли",
    "чекни",
    "гляни",
    "в",
    "во",
    "на",
    "интернете",
    "интернет",
    "инете",
    "гугле",
    "гугл",
    "яндексе",
    "сети",
    "скажи",
    "расскажи",
    "что",
    "там",
    "про",
    "об",
    "чё",
    "че",
];

/// Предмет интернет-просьбы: «да посмотри в интернете кто выиграл матч» →
/// «кто выиграл матч». `None` — предмета во фразе нет («да посмотри
/// в интернете»): движок возьмёт последнюю тему из памяти.
pub fn web_query_from(text: &str) -> Option<String> {
    let subject: Vec<&str> = text
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .filter(|w| !WEB_FILLERS.contains(&w.to_lowercase().as_str()))
        .collect();
    (!subject.is_empty()).then(|| subject.join(" "))
}

/// Вопрос про календарь («какой сегодня день недели»): ответ вычисляется из
/// даты, которая уже в системном промпте, — веб-поиск тут трата времени.
pub fn calendar_question(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    [
        "день недели",
        "какое число",
        "сегодня число",
        "какой день",
        "какой год",
        "сейчас год",
        "какой месяц",
    ]
    .iter()
    .any(|k| t.contains(k))
}

/// Инструменты, которые есть в промпте всегда: это «руки» ассистента и его
/// страховка. Даже если срез интента не угадан, сделать работу будет чем.
const CORE_TOOLS: &str = "\
  open_app {\"name\":\"Chrome\"} — запустить приложение; quit_app {\"name\":\"Telegram\"} — закрыть приложение
  open_url {\"url\":\"wikipedia.org\",\"browser\":\"Safari\"} — открыть сайт; open_path {\"path\":\"~/Downloads\"} — папку/файл
  file_read {\"path\":\"src/main.rs\",\"offset\":1,\"limit\":80} — прочитать файл строками
  file_write {\"path\":\"note.txt\",\"content\":\"текст\"} — создать; file_append {\"path\":\"note.txt\",\"content\":\"строка\"} — дописать
  file_edit {\"path\":\"src/main.rs\",\"old\":\"было\",\"new\":\"стало\"} — заменить фрагмент; old бери из file_read
  file_list {\"path\":\".\"} / file_search {\"query\":\"текст\",\"path\":\".\"} / file_glob {\"pattern\":\"*.rs\",\"path\":\".\"} — файлы
  web_search {\"query\":\"курс доллара\"} — найти в интернете
  read_page {\"url\":\"…\"} — прочитать страницу: что там написано
  calc {\"expr\":\"23400*0.17\"} — точная арифметика: проценты, крупные числа, скобки
  system_info — система; notify {\"title\":\"..\",\"body\":\"..\"} — уведомление; clipboard_write {\"text\":\"..\"} — буфер
  desktop_input {\"action\":\"type_text\",\"text\":\"Привет\"} — клавиатура/мышь: type_text | press_key | hotkey | click | move | scroll
  ui_read — прочитать экран: приложение, окна, кнопки, поля, меню
  ui_click {\"role\":\"button\",\"name\":\"Продолжить\",\"app\":\"Имя\"} — нажать элемент по имени (роли: button, checkbox, radio button, pop up button, link)
  ui_type {\"name\":\"Поиск\",\"text\":\"запрос\",\"submit\":true} — вписать текст в поле по имени
  ui_menu {\"app\":\"TextEdit\",\"path\":[\"Файл\",\"Сохранить\"]} — пункт меню
  wait {\"seconds\":2} — пауза между шагами";

/// Строка с описанием терминала. Показывается модели ТОЛЬКО когда команды
/// терминала разрешены настройкой: упоминать инструмент, который запрещён,
/// бессмысленно — модель будет пытаться его вызвать и получать отказ.
const SHELL_TOOL_LINE: &str =
    "  shell {\"cmd\":\"ls ~/Downloads\"} — терминал: всё, для чего нет своего инструмента\n";

/// Срезы инструментов: в промпт попадают только те, что нужны по интенту.
/// Полный список из 32 инструментов стоил 940 токенов и был для модели 0.8B
/// шумом — она выбирала инструмент хуже, чем из короткого списка.
const TOOL_SLICES: &[(&str, &[&str], &str)] = &[
    (
        "память и расписание",
        &[
            "запомни",
            "запомнить",
            "помни",
            "занеси в память",
            "я предпочита",
            "расписан",
            "каждое утро",
            "каждый день",
            "каждый час",
            "каждые",
            "напоминай",
            "по расписанию",
            "повторяй",
        ],
        "  remember {\"text\":\"факт о пользователе\"} — долговременная память (предпочтения, проекты, близкие)
  schedule_add {\"prompt\":\"что делать\",\"daily_at\":\"ЧЧ:ММ\"} — каждый день; {\"prompt\":\"…\",\"every_minutes\":N} — каждые N минут
  schedule_list — показать расписание; schedule_remove {\"id\":3} — убрать задачу
  mcp_call {\"server\":\"имя\",\"tool\":\"имя\",\"args\":{…}} — внешние MCP-инструменты, если перечислены ниже",
    ),
    (
        "окна и экран",
        &[
            "сверни",
            "разверни",
            "закрой окно",
            "полный экран",
            "во весь экран",
            "переключись",
            "активное окно",
            "список окон",
            "свернуть",
            "развернуть",
            "громче",
            "тише",
            "громкость",
            "ярче",
            "темнее",
            "яркость",
            "скриншот",
            "снимок экрана",
            "заблокируй",
            "усыпи",
            "спящий режим",
            "утилит",
            "анимаци",
            "реактор",
            "застав",
            "клавиатур",
            "клавиш",
            "сочетание клавиш",
            "горячие клавиши",
            "введи текст",
            "напечатай",
            "набери",
            "вставь",
            "выдели",
            "мышь",
            "мышкой",
            "курсор",
            "прокрути",
            "прокрутка",
            "что на экране",
            "текст с экрана",
            "прочитай экран",
            "считай экран",
            "кликни",
            "нажми",
        ],
        "  window {\"action\":\"minimize\",\"app\":\"имя\"} — окна: minimize/maximize/fullscreen/close/focus/list; без app — Джарвис, «активное» — передний план\n  window: {\"action\":\"desktop\",\"desktop\":\"3\"} — стол 3; movetodesktop {app,desktop} — окно на стол; minimizeall — свернуть все окна; half_left/half_right {app} — окно на половину экрана («рядом» = два вызова); вкладки браузера: tab_new (новая), tab_close, tab_close_all, tab_restore (вернуть закрытую), tab_next/tab_prev {app: браузер или активное}; соседний стол: desktop_next/desktop_prev; переключить окно: window_next\n  window: столы, раскладка, вкладки — только window; desktop_input — мышь и клавиатура\n  open_utils {\"tab\":\"timer\"} — открыть окно утилит; tab: timer | stopwatch | calendar (без tab — таймер)\n  close_utils — закрыть окно утилит\n  play_reactor_intro — показать сборку реактора ещё раз (анимация интерфейса)\n  set_volume {\"percent\":50} / set_brightness {\"percent\":70}\n  desktop_input {\"action\":\"type_text\",\"text\":\"текст\"} — ввод текста\n  screen_read — считать текст с экрана через OCR (строки с координатами: клик по надписи через desktop_input click)\n  desktop_input {\"action\":\"press_key\",\"key\":\"ENTER\"} — клавиша\n  desktop_input {\"action\":\"hotkey\",\"keys\":[\"CTRL\",\"S\"]} — сочетание\n  desktop_input {\"action\":\"scroll\",\"direction\":\"down\",\"amount\":3} — прокрутка\n  screenshot / lock_screen / sleep",
    ),
    (
        "таймеры",
        &[
            "таймер",
            "будильник",
            "напомни",
            "напоминание",
            "через час",
            "через минут",
            "выключи будильник",
            "останови будильник",
        ],
        "  set_timer {\"seconds\":600,\"label\":\"чай\"} / set_alarm {…} — встроенный таймер с окном; timer_stop — остановить; alarm_stop — выключить звонящий будильник; НЕ shell sleep",
    ),
    (
        "сообщения и календарь",
        &[
            "сообщение",
            "напиши маме",
            "отправь",
            "imessage",
            "смс",
            "заметку",
            "заметка",
            "календар",
            "встреч",
            "событи",
            "напомни в",
        ],
        "  send_message {\"to\":\"мама\",\"text\":\"..\"} — iMessage\n  add_note {\"title\":\"..\",\"body\":\"..\"} — Заметки\n  create_event {\"title\":\"..\",\"date\":\"ГГГГ-ММ-ДД\",\"time\":\"ЧЧ:ММ\"} — Календарь",
    ),
    (
        "музыка",
        &[
            "музык",
            "плеер",
            "трек",
            "песн",
            "играет",
            "плейлист",
            "переключи трек",
            "пауза",
            "паузу",
            "pause",
            "продолжи",
            "поставь на паузу",
            "останови музыку",
            "выключи музыку",
            "стоп музыку",
            "следующий трек",
            "предыдущий трек",
        ],
        "  music_control {\"action\":\"play|pause|stop|next|previous\"} — музыка: сначала «Музыка», а если она пустая — играющая вкладка браузера (Яндекс Музыка, YouTube)",
    ),
    (
        "задачник",
        &["задач", "задачник", "to-do", "туду", "чеклист"],
        "  task_add {\"text\":\"..\"} / task_list / task_run {\"id\":N} / task_done {\"id\":N} / task_remove {\"id\":N} / task_open — задачник",
    ),
    (
        "экран: элементы и действия",
        &[
            "что на экране",
            "что открыто",
            "что видишь",
            "посмотри на экран",
            "найди на экране",
            "прочитай с экрана",
            "проверь экран",
            "что написано на экране",
            "сделай на экране",
            "на экране",
            "кнопк",
            "флажок",
            "чекбокс",
            "галочку",
            "поле",
            "заполни",
            "впиши",
            "элемент",
            "меню",
            "нажми",
            "нажать",
            "клик",
            "кликни",
            "клацни",
        ],
        "  ui_read / ui_click / ui_type / ui_menu — сперва прочитай экран, затем кликай, вписывай и выбирай меню ПО ИМЕНИ элемента (см. ядро)\n  desktop_input {\"action\":\"click\",\"x\":500,\"y\":300} — клик мышью ТОЛЬКО по точным координатам от пользователя; координаты наугад запрещены\n  desktop_input {\"action\":\"hotkey\",\"keys\":[\"CTRL\",\"S\"]} — сочетание клавиш",
    ),
    (
        "сообщения и каналы",
        &[
            "напиши",
            "написать",
            "отправь",
            "отправить",
            "сообщение",
            "сообщи",
            "телеграм",
            "telegram",
            "канал",
            "новости",
            "пост",
            "мессенджер",
            "sms",
        ],
        "  send_message {\"to\":\"Имя\",\"text\":\"текст\",\"channel\":\"telegram|messages\"} — отправить сообщение; пустые поля спросят голосом
  read_telegram_channel {\"channel\":\"имя_канала\",\"query\":\"что нужно\"} — последние посты публичного канала Telegram",
    ),
];

/// Собирает список инструментов под конкретную просьбу: ядро всегда, плюс
/// только те срезы, чьи слова действительно встретились.
fn tool_block_for(prompt: &str) -> String {
    let compact = normalize(prompt);
    let mut out = String::new();
    if crate::tools::shell_allowed() {
        out.push_str(SHELL_TOOL_LINE);
    }
    out.push_str(CORE_TOOLS);
    for (_name, keywords, body) in TOOL_SLICES {
        if keywords.iter().any(|k| compact.contains(&normalize(k))) {
            out.push('\n');
            out.push_str(body);
        }
    }
    if crate::tools::is_macos() {
        out.push_str("\n  applescript {\"script\":\"..\"} — для прочего в нативных приложениях");
    }
    out
}

/// Компактный системный промпт для режима действий под конкретную просьбу.
///
/// Каждый токен здесь оплачивается префиллом на каждом шаге цикла, а модель
/// маленькая: подробные инструкции её только путают. Поэтому — одна строка на
/// инструмент, примеры аргументов вместо JSON-схем, и только те инструменты,
/// которые нужны по интенту.
/// Просьба о глубоком исследовании (мульти-хоп поисков): «исследуй»,
/// «собери информацию», «проведи расследование». Список узкий намеренно:
/// широкий зацепил бы обычные «найди», которые живут одним web_search.
pub fn is_research_request(prompt: &str) -> bool {
    let t = prompt.to_lowercase();
    [
        "исследуй",
        "исследовать",
        "проведи расследование",
        "проведи исследование",
        "глубокий разбор",
        "глубоко разберись",
        "собери информацию",
        "собери всё про",
        "разберись во",
        "изучи вопрос",
        "мульти-хоп",
    ]
    .iter()
    .any(|k| t.contains(k))
}

#[cfg(test)]
mod tests;

pub fn action_prompt_for(prompt: &str) -> String {
    let os = crate::tools::os_name();
    let tools = tool_block_for(prompt);
    // Каталог пользовательских команд: блок попадает в промпт только если
    // команды есть — иначе модель зря ищет совпадения с пустым списком.
    let catalog = crate::commands::prompt_catalog();
    let commands_block = if catalog.is_empty() {
        String::new()
    } else {
        format!(
            "\nКОМАНДЫ ПОЛЬЗОВАТЕЛЯ (совпало по смыслу — вызывай run_command):\n{catalog}\n  run_command {{\"name\":\"имя\",\"args\":{{\"параметр\":\"значение\"}}}}"
        )
    };
    // Внешние MCP-инструменты: блок появляется, только если серверы
    // настроены в settings.toml и отдали список инструментов.
    crate::mcp::ensure_connected();
    let mcp_block = crate::mcp::prompt_block();

    // Каталог установленных приложений: модель выбирает open_app из
    // реального списка, а не выдумывает имена («Finder» на Linux). Это
    // универсальная сеть для любой формулировки, которую не поймал
    // нечёткий сопоставитель.
    let catalog = crate::platform::app_catalog();
    let apps_block = if catalog.is_empty() {
        String::new()
    } else {
        // «Терминал» — категория, а не имя в списке: без подсказки модель
        // не свяжет «Foot» с «открой терминал» и возьмёт правдоподобный
        // мусор (реальный случай: Docker вместо терминала).
        let hint = crate::platform::terminal_app_name(
            &catalog,
            &crate::platform::terminal_category_names(),
        )
        .map(|t| format!("\nПОДСКАЗКА: «терминал» = {t}"))
        .unwrap_or_default();
        format!(
            "\nУСТАНОВЛЕННЫЕ ПРИЛОЖЕНИЯ (open_app — только эти имена):\n{}{hint}\n",
            catalog.join(", ")
        )
    };

    // Плагины-автоматизации на Spark: динамические инструменты из
    // внешних .sk-файлов; блок появляется, только если что-то загрузилось.
    // iOS: плагинов нет.
    #[cfg(target_os = "ios")]
    let plugins_block = String::new();
    #[cfg(not(target_os = "ios"))]
    let plugins_block = crate::plugins::prompt_block();
    let plugins_block = if plugins_block.is_empty() {
        String::new()
    } else {
        format!("\n{plugins_block}\n")
    };

    format!(
        r#"Ты — агент на компьютере пользователя ({os}). Сегодня {today}. Рабочая папка: {cwd}; относительные пути — от неё.
Просьба — цель, а не имя инструмента. Состояние системы приходит в сообщении «ОБСТАНОВКА» — опирайся на него, не догадывайся.
Действие — ровно один блок без слов вокруг: <tool>{{"name":"ИМЯ","args":{{...}}}}</tool>; имя — только из списка. Ответить — текст без блока, коротко и в мужском роде.
Всё, что пользователь уже назвал в просьбе, известно: имя, текст, время, адрес. Бери это как есть и НЕ спрашивай заново — уточняй только то, чего в просьбе действительно нет.

ИНСТРУМЕНТЫ:
{tools}{commands_block}{mcp_block}{apps_block}{plugins_block}
После каждого шага придёт свежая «ОБСТАНОВКА»: сверяй её с целью и продолжай, пока цель не подтверждена наблюдением.
Успех — только подтверждённое наблюдением; не подтвердилось — скажи, на чём остановился и почему.
Покупки, отправка наружу, удаление — только после явного подтверждения пользователя текстом."#,
        today = crate::text::today_russian(),
        cwd = crate::tools::cwd(),
    )
}

/// Промпт действий без конкретной просьбы: ядро инструментов плюс каталог.
pub fn action_prompt() -> String {
    action_prompt_for("")
}

// =========================================================================
// Детерминированный план системных команд
// =========================================================================

/// Глаголы, с которых начинается просьба открыть/запустить. Проверяем только
/// первое значимое слово: «что открой ютуб значит» — вопрос, а не команда.
const PLAN_OPEN_TRIGGERS: &[&str] = &[
    "открой",
    "откройте",
    "открыть",
    "открывай",
    "запусти",
    "запустите",
    "запустить",
    "запускай",
    "включи",
    "включите",
    "включить",
    "open",
    "launch",
    "start",
    "run",
];

const PLAN_QUIT_TRIGGERS: &[&str] = &[
    "закрой",
    "закройте",
    "закрыть",
    "закрывай",
    "заверши",
    "завершить",
    "выйди",
    "выйти",
    "выходи",
    "quit",
    "close",
    "exit",
];

/// Обращения и вежливые слова в начале фразы. Не трогаем «да»/«ну»: они
/// тоже могут быть частью вопроса, а команда и без них начинается с глагола.
const PLAN_LEADING_NOISE: &[&str] = &[
    "джарвис",
    "джарвиз",
    "джавиз",
    "джарис",
    "жарвис",
    "ярвис",
    "jarvis",
    "ассистент",
    "эй",
    "слушай",
    "привет",
    "пожалуйста",
    "плиз",
    "сэр",
];

/// Слова, которые не являются частью имени приложения/файла, — общий
/// словарь обвязки живёт в [`crate::request::FILLERS`].

/// Токены с сохранением символов пути/URL: обычный `clean_text` вырезает
/// точки и слэши, после чего «example.com» и «~/Downloads» уже не отличить.
fn plan_tokens(prompt: &str) -> Vec<String> {
    let mut tokens: Vec<String> = prompt
        .split_whitespace()
        .filter_map(|raw| {
            let mut word = raw
                .trim_matches(|c: char| {
                    !c.is_alphanumeric() && !matches!(c, '/' | '\\' | '~' | '.' | '-' | '_' | ':')
                })
                .to_string();
            // Точка в конце фразы — пунктуация, а не часть домена/файла.
            if !word.contains('/') && !word.contains('\\') {
                while word.ends_with('.') && !word.starts_with('.') && !word.ends_with("..") {
                    word.pop();
                }
            }
            (!word.is_empty()).then_some(word)
        })
        .collect();
    let mut start = 0;
    while start < tokens.len()
        && PLAN_LEADING_NOISE.contains(&tokens[start].to_lowercase().as_str())
    {
        start += 1;
    }
    tokens.drain(..start);
    tokens
}

fn plan_target(tokens: &[String]) -> String {
    // Общий словарь обвязки: служебные слова убираются одинаково везде.
    crate::request::clean_value(&tokens.join(" "))
}

/// Вопрос, а не команда: «как свернуть окно», «почему закрылось окно».
/// Без этого окно-парсер исполнял бы вопросительные фразы.
fn plan_is_question(prompt: &str) -> bool {
    let text = prompt.trim();
    if text.ends_with('?') {
        return true;
    }
    let first = text
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    matches!(
        first.as_str(),
        "как"
            | "что"
            | "почему"
            | "зачем"
            | "отчего"
            | "где"
            | "куда"
            | "когда"
            | "какой"
            | "какая"
            | "какое"
            | "какие"
            | "который"
            | "которая"
            | "сколько"
            | "кто"
            | "кого"
            | "чем"
            | "можно"
            | "можешь"
            | "нельзя"
            | "стоит"
            | "правда"
    )
}

/// Частые папки: «открой папку загрузки» должно открыть ~/Downloads,
/// а не искать приложение с именем «загрузки».
fn plan_folder_path(target: &str) -> Option<String> {
    let compact = crate::text::compact_name(target);
    let path = match compact.as_str() {
        "загрузки" | "загрузок" | "загрузка" | "downloads" | "download" => {
            "~/Downloads"
        }
        "документы" | "документов" | "documents" | "document" => "~/Documents",
        "рабочийстол" | "рабочемстоле" | "рабочегостола" | "desktop" => {
            "~/Desktop"
        }
        "картинки" | "изображения" | "фотографии" | "pictures" => {
            "~/Pictures"
        }
        "видео" | "фильмы" | "movies" => "~/Movies",
        "музыка" | "музыку" | "music" => "~/Music",
        "домашняяпапка" | "домашнююпапку" | "домашнийкаталог" | "home" => {
            "~"
        }
        _ => return None,
    };
    Some(path.to_string())
}

fn plan_explicit_url(target: &str) -> Option<String> {
    let t = target.trim();
    let lower = t.to_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("www.") {
        return Some(t.to_string());
    }
    None
}

/// Домен с известным TLD. Без списка «README.md» и «main.rs» выглядели бы
/// сайтами, хотя это файлы.
fn plan_domain(target: &str) -> Option<String> {
    let t = target.trim();
    if t.is_empty()
        || t.contains(char::is_whitespace)
        || t.starts_with('~')
        || t.starts_with('/')
        || t.starts_with('.')
    {
        return None;
    }
    let host = t.split('/').next().unwrap_or("").trim();
    let (name, tld) = host.rsplit_once('.')?;
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '.')
    {
        return None;
    }
    const TLDS: &[&str] = &[
        "com", "ru", "org", "net", "io", "ai", "dev", "app", "me", "co", "uk", "de", "fr", "info",
        "edu", "gov", "xyz", "tech", "online", "site", "store", "shop", "moscow", "su", "by", "kz",
        "ua",
    ];
    TLDS.contains(&tld.to_lowercase().as_str())
        .then(|| t.to_string())
}

fn plan_path_like(target: &str) -> bool {
    target.contains('/')
        || target.contains('\\')
        || target.starts_with('~')
        || target.starts_with('.')
}

fn plan_existing_path(target: &str) -> Option<String> {
    let resolved = crate::tools::resolve_path(target);
    std::path::Path::new(&resolved)
        .exists()
        .then(|| target.to_string())
}

/// Музыка/плеер — не запуск приложения: «включи музыку» управляет
/// плеером, а не открывает Music.app.
fn media_words(lower: &[String]) -> bool {
    lower.iter().any(|w| {
        w.starts_with("музык")
            || w.starts_with("плеер")
            || w.starts_with("трек")
            || w.starts_with("песн")
    })
}

/// Файл или папка — не приложение.
fn path_words(lower: &[String]) -> bool {
    lower.iter().any(|w| {
        w.starts_with("файл")
            || w.starts_with("папк")
            || w.starts_with("каталог")
            || matches!(w.as_str(), "file" | "folder" | "document" | "documents")
    })
}

/// Сайт или ссылка — не приложение.
fn site_words(lower: &[String]) -> bool {
    lower.iter().any(|w| {
        w.starts_with("сайт")
            || w.starts_with("страниц")
            || w.starts_with("ссылк")
            || matches!(w.as_str(), "site" | "website" | "url")
    })
}

/// Просьба про музыку или файл-папку (по строке).
///
/// Команда пользователя из commands.toml такие фразы перехватывать не
/// должна: «включи музыку» — это плеер, «открой папку документы» — папка.
/// Их разбирают план и модель.
pub fn request_is_media_or_path(text: &str) -> bool {
    let lower: Vec<String> = text.split_whitespace().map(|w| w.to_lowercase()).collect();
    media_words(&lower) || path_words(&lower)
}

/// Просьба про музыку (по строке).
pub fn request_is_media(text: &str) -> bool {
    let lower: Vec<String> = text.split_whitespace().map(|w| w.to_lowercase()).collect();
    media_words(&lower)
}

/// Просьба про файл-папку (по строке).
pub fn request_is_path(text: &str) -> bool {
    let lower: Vec<String> = text.split_whitespace().map(|w| w.to_lowercase()).collect();
    path_words(&lower)
}

/// Просьба про сайт или ссылку (по строке).
pub fn request_is_site(text: &str) -> bool {
    let lower: Vec<String> = text.split_whitespace().map(|w| w.to_lowercase()).collect();
    site_words(&lower)
}

fn plan_open(
    tokens: &[String],
    lookup: &impl Fn(&str) -> Option<String>,
) -> Option<crate::tools::ToolCall> {
    // «открой aviasales.ru в сафари»: «в сафари» — не часть цели, а браузер.
    let (without_browser, browser) = crate::tool_guard::strip_browser_phrase(&tokens.join(" "));
    let stripped: Vec<String>;
    let tokens: &[String] = if browser.is_some() {
        stripped = without_browser
            .split_whitespace()
            .map(String::from)
            .collect();
        &stripped
    } else {
        tokens
    };
    let target = plan_target(&tokens[1..]);
    if target.is_empty() {
        return None;
    }
    let lower: Vec<String> = tokens.iter().map(|w| w.to_lowercase()).collect();
    // «открой браузер файт фокс» = «открой Firefox»: слово «браузер» —
    // указание категории, а не часть имени. Один «браузер» — браузер
    // по умолчанию (platform::app_open знает этот случай).
    let rest_of_target: Vec<String> = tokens[2..].to_vec();
    if rest_of_target.is_empty()
        && lower
            .get(1)
            .is_some_and(|w| w.starts_with("браузер") || w.starts_with("browser"))
    {
        return Some(crate::tools::ToolCall::OpenApp {
            name: "браузер".to_string(),
        });
    }
    let target = if lower
        .get(1)
        .is_some_and(|w| w.starts_with("браузер") || w.starts_with("browser"))
    {
        plan_target(&rest_of_target)
    } else {
        target
    };
    if target.is_empty() {
        return None;
    }
    // Музыка/плеер — не запуск приложения: «включи музыку» управляет
    // плеером, а не открывает Music.app. Пусть решает LLM со срезом music.
    if media_words(&lower) {
        return None;
    }
    let path_marker = path_words(&lower);
    let site_marker = site_words(&lower);

    if let Some(url) = plan_explicit_url(&target) {
        return Some(crate::tools::ToolCall::OpenUrl {
            url,
            browser: browser.clone(),
        });
    }
    if let Some(url) = plan_domain(&target) {
        return Some(crate::tools::ToolCall::OpenUrl {
            url,
            browser: browser.clone(),
        });
    }
    // Браузер назван, а адреса нет: приложение/папку не угадываем, решает
    // разрешение сайта (кэш, выдача поиска) в цикле действий.
    if browser.is_some() {
        return None;
    }
    // «Открой загрузки/документы» — это папка, даже без слова «папка».
    if let Some(path) = plan_folder_path(&target) {
        return Some(crate::tools::ToolCall::OpenPath { path });
    }
    if path_marker || plan_path_like(&target) {
        return Some(crate::tools::ToolCall::OpenPath { path: target });
    }
    // «Открой сайт X» без домена — не повод запускать случайное приложение:
    // пусть решает обучаемый кэш сайтов или LLM.
    if site_marker {
        return None;
    }
    if let Some(app) = lookup(&target) {
        return Some(crate::tools::ToolCall::OpenApp { name: app });
    }
    // Приложение не нашлось, но такой файл/папка реально есть —
    // открываем файл, а не выдумываем запуск.
    if let Some(path) = plan_existing_path(&target) {
        return Some(crate::tools::ToolCall::OpenPath { path });
    }
    None
}

fn plan_quit(
    tokens: &[String],
    lookup: &impl Fn(&str) -> Option<String>,
) -> Option<crate::tools::ToolCall> {
    let target = plan_target(&tokens[1..]);
    if target.is_empty() {
        return None;
    }
    // Закрытие окна/файла/сайта — не выход приложения.
    let wrong_kind = tokens.iter().any(|w| {
        let w = w.to_lowercase();
        w.starts_with("окн")
            || w == "окон"
            || w.starts_with("окошк")
            || w.starts_with("файл")
            || w.starts_with("папк")
            || w.starts_with("сайт")
            || w.starts_with("страниц")
    });
    if wrong_kind {
        return None;
    }
    if crate::platform::is_self_window_target(&target) {
        // Не убиваем сами себя голосовой командой; выход — отдельная команда.
        return None;
    }
    lookup(&target).map(|name| crate::tools::ToolCall::QuitApp { name })
}

/// Однозначная системная команда без LLM. `None` — фраза неоднозначна или
/// это не системное действие: дальше решают каталог команд, кэш сайтов и LLM.
/// Фраза просит ЧИТАТЬ состояние (непрочитанные, содержимое, счётчики),
/// а не выполнить действие запуска/закрытия. Такие фразы не перехватываются
/// детерминированным планом: «прочитай непрочитанные в телеграме» — это не
/// «открой телеграм», агент должен увидеть состояние и ответить числом.
/// Проверка по смыслу всей фразы, а не по первому слову.
pub fn reads_state(prompt: &str) -> bool {
    let t = normalize(prompt);
    let read_verbs = [
        "прочитай",
        "прочитать",
        "почитай",
        "проверь",
        "проверить",
        "посмотри",
        "посмотреть",
        "скажи",
        "сколько",
        "какие",
        "что там",
        "покажи",
        "показать",
        "зачитай",
        "объяви",
        "перечисли",
        "напиши что",
        "есть ли",
    ];
    let read_objects = [
        "непрочитан",
        "сообщени",
        "письм",
        "писем",
        "почт",
        "уведомлен",
        "чат",
        "диалог",
        "пропущен",
        "входящ",
    ];
    let has_verb = read_verbs.iter().any(|v| t.contains(v));
    let has_object = read_objects.iter().any(|o| t.contains(o));
    // «Сколько времени» / «какая погода» — не про состояние приложений.
    let not_about_apps = ["времени", "погода", "погоду", "дата", "день"]
        .iter()
        .any(|w| t.contains(w));
    has_verb
        && (has_object || (t.contains("непрочитан") || t.contains("уведомлен")))
        && !not_about_apps
}

pub fn plan_system_command(prompt: &str) -> Option<crate::tools::ToolCall> {
    plan_system_command_with(prompt, crate::platform::app_lookup)
}

/// [`plan_system_command`] с подменяемым поиском приложений — для тестов на
/// любой ОС и без реально установленных программ.
pub fn plan_system_command_with(
    prompt: &str,
    lookup: impl Fn(&str) -> Option<String>,
) -> Option<crate::tools::ToolCall> {
    // Смысл раньше глагола: «прочитай непрочитанные в телеграме» содержит
    // слово «телеграм», но это чтение состояния, а не «открой телеграм».
    if reads_state(prompt) {
        return None;
    }

    let tokens = plan_tokens(prompt);
    let first = tokens.first()?.to_lowercase();
    if tokens.len() < 2 {
        return None;
    }

    // Окна — раньше выхода приложения: «закрой окно X» и «закрой X» различаются.
    // Вопросительные обороты («как свернуть окно») сюда не пускаем, кроме
    // просьбы перечислить окна: «какие окна открыты» — это команда list.
    // Столы и «свернуть всё» — раньше разбора окон: без этого «сверни все
    // окна» опознавалось как «сверни моё окно».
    if !plan_is_question(prompt) {
        if let Some(action) = crate::tools::minimize_all_from_prompt(prompt) {
            return Some(crate::tools::ToolCall::Window {
                action,
                app: None,
                desktop: None,
            });
        }
        if let Some(number) = crate::tools::desktop_number_from_prompt(prompt) {
            return Some(crate::tools::ToolCall::Window {
                action: "desktop".to_string(),
                app: None,
                desktop: Some(number),
            });
        }
        if let Some(call) = crate::tools::window_half_from_prompt(prompt, &lookup) {
            return Some(call);
        }
        if let Some(call) = crate::tools::tab_request_from_prompt(prompt, &lookup) {
            return Some(call);
        }
    }
    if let Some((action, app)) = crate::tools::window_request_from_prompt(prompt)
        && (action == "list" || !plan_is_question(prompt))
    {
        let app = app.map(|name| {
            if name == "активное" {
                name
            } else {
                lookup(&name).unwrap_or(name)
            }
        });
        return Some(crate::tools::ToolCall::Window {
            action,
            app,
            desktop: None,
        });
    }

    // Отправка сообщения — детерминированно, без модели: «напиши Ивану что
    // завтра в десять» разбирается здесь, иначе маленькая модель теряет
    // шаг «кому» и выдумывает имя.
    if let Some(req) = crate::messaging::parse_send_request(prompt) {
        return Some(crate::tools::ToolCall::SendMessage {
            to: req.contact.unwrap_or_default(),
            text: req.text.unwrap_or_default(),
            channel: req.channel.map(|c| match c {
                crate::messaging::Channel::Telegram => "telegram".to_string(),
                crate::messaging::Channel::Messages => "messages".to_string(),
            }),
        });
    }

    if PLAN_QUIT_TRIGGERS.contains(&first.as_str()) {
        return plan_quit(&tokens, &lookup);
    }
    if PLAN_OPEN_TRIGGERS.contains(&first.as_str()) {
        return plan_open(&tokens, &lookup);
    }
    None
}

