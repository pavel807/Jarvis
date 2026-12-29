//! Classify read-only local requests before DuckDuckGo, planning, or chat.
pub fn tabs(s: &str) -> bool {
    // Only the native list/count operation needs its own route. Questions
    // about the contents of tabs belong to the ordinary model dialogue.
    if !s.contains("вклад") && !s.contains("табы") {
        return false;
    }
    let mut tabs = false;
    let mut listing = false;
    for word in s.split_whitespace() {
        if crate::core::router::command_word(word)
            || matches!(
                word,
                "как"
                    | "почему"
                    | "создать"
                    | "перейди"
                    | "закрыть"
                    | "открыть"
                    | "восстановить"
                    | "скопируй"
                    | "сохрани"
                    | "добавь"
                    | "вчера"
                    | "закрытые"
                    | "приватные"
                    | "чужие"
            )
        {
            return false;
        }
        tabs |= matches!(
            word,
            "вкладки" | "вкладок" | "вкладка" | "вкладочки" | "табы"
        );
        listing |= word.starts_with("посмотр")
            || matches!(
                word,
                "сколько"
                    | "какие"
                    | "какая"
                    | "перечисли"
                    | "покажи"
                    | "список"
                    | "названия"
                    | "назови"
                    | "видишь"
                    | "прочитай"
            );
    }
    tabs && (listing || matches!(s, "мои вкладки" | "открытые вкладки"))
}
// A source hint is useful before command dispatch and when sight is off.
// It is not a prerequisite for free-form dialogue with the selected window.
pub fn direct(s: &str) -> bool {
    let source = s.split_whitespace().any(|w| {
        matches!(
            w,
            "экране"
                | "экран"
                | "экрана"
                | "экрану"
                | "мониторе"
                | "дисплее"
                | "окне"
                | "видишь"
        )
    }) || [
        "в карточке",
        "на странице",
        "на скриншоте",
        "на картинке",
        "на фото",
        "это окно",
        "в этом приложении",
        "перед тобой",
        "что написано",
        "куда нажать",
        "что здесь",
        "что тут",
        "где кноп",
        "за ошибка",
    ]
    .iter()
    .any(|hint| s.contains(hint))
        || (s.contains("открыто")
            && s.split_whitespace()
                .all(|w| matches!(w, "что" | "сейчас" | "у" | "меня" | "открыто"))
            && s.contains("что"));
    source
        && !s.split_whitespace().any(|word| {
            crate::core::router::command_word(word)
                || matches!(
                    word,
                    "жми"
                        | "тыкни"
                        | "тапни"
                        | "ткни"
                        | "скопируй"
                        | "напиши"
                        | "позвони"
                        | "перешли"
                        | "выбери"
                        | "погас"
                        | "разбился"
                )
        })
}
pub fn capability(s: &str) -> bool {
    // Unknown nouns are the subject of a question, not a status check.
    let mut access = false;
    let mut window = false;
    for word in s.split_whitespace() {
        match word {
            "видишь" | "виден" | "видно" | "доступ" | "видеть" | "увидеть" => {
                access = true
            }
            "экран" | "монитор" | "дисплей" | "экрану" | "окно" | "экрана" => {
                window = true
            }
            "ты" | "у" | "тебя" | "тебе" | "есть" | "к" | "мой" | "моему" | "можешь" | "ли"
            | "сейчас" | "а" => (),
            _ => return false,
        }
    }
    access && window
}
pub fn denial(answer: &str) -> bool {
    let s = answer.to_lowercase().replace('ё', "е");
    [
        "не вижу экран",
        "экран я не вижу",
        "не вижу ваш",
        "не вижу твой",
        "у меня нет доступа",
        "нет доступа к экран",
        "не могу видеть",
        "не могу увидеть",
        "не могу посмотреть",
        "я не вижу",
        "не могу просматривать",
        "у меня нет возможности видеть",
        "не имею доступа",
        "доступа к вашему",
        "я не имею возможности",
        "нет доступа к вашему",
        "я всего лишь языковая",
        "я текстовая модель",
    ]
    .iter()
    .any(|p| s.contains(p))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_not_action() {
        for t in [
            "посмотри мои открытые вкладки в firefox",
            "сколько открыто вкладок",
            "какие вкладки у меня открыты",
            "ты видишь мои вкладки",
            "перечисли вкладки",
            "скажи какие у меня сейчас вкладки открыты в браузере firefox",
            "можешь посмотреть мои открытые вкладки в firefox",
            "что у меня открыто в браузере какие вкладки",
        ] {
            assert!(tabs(t), "{t}")
        }
        for t in [
            "создать вкладку",
            "как открыть вкладки",
            "закрой все открытые вкладки",
            "перейди во вкладку",
            "как восстановить открытые вкладки firefox",
            "отправь мои вкладки",
        ] {
            assert!(!tabs(t), "{t}")
        }
    }
    #[test]
    fn local_question() {
        assert!(direct("джарвис а ты видишь мой экран"));
        assert!(direct("у тебя есть доступ к моему экрану"));
        assert!(capability("ты мой экран видишь"));
        assert!(!capability("что ты видишь на экране"));
        assert!(denial("Экран я не вижу — у меня нет доступа ни к камере"));
        assert!(!direct("нажми на кнопку на экране"));
        assert!(!direct("открой в этом окне фото"));
        assert!(!direct("следи за окном"));
        assert!(direct("сравни этот скрипт с другим в окне"));
        assert!(!capability("видишь второй абзац внизу экрана"));
        assert!(!tabs("сравни цены на открытых вкладках"));
        assert!(!tabs("найди во вкладках адрес"));
    }
}
