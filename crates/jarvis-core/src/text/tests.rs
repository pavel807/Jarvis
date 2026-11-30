//! Тесты текстовых помощников: разбор фраз, числа, даты и TTS.

use super::*;


    #[test]
    fn clean_text_strips_punctuation_and_case() {
        assert_eq!(clean_text("Привет, Джарвис!"), "привет джарвис");
        assert_eq!(clean_text("  много   пробелов "), "много пробелов");
    }

    #[test]
    fn levenshtein_basic() {
        assert_eq!(levenshtein_distance("", "abc"), 3);
        assert_eq!(levenshtein_distance("abc", "abc"), 0);
        assert_eq!(levenshtein_distance("кот", "код"), 1);
        assert_eq!(levenshtein_distance("kitten", "sitting"), 3);
    }

    #[test]
    fn word_similarity_bounds() {
        assert!((word_similarity("код", "код") - 1.0).abs() < 1e-6);
        assert_eq!(word_similarity("", ""), 1.0);
        assert!(word_similarity("кот", "код") > 0.6);
        assert!(word_similarity("кот", "алгоритм") < 0.3);
    }

    #[test]
    fn wake_words_are_stripped() {
        assert_eq!(
            clean_wakewords_and_prompt("Джарвис, какая погода"),
            "какая погода"
        );
        assert_eq!(
            clean_wakewords_and_prompt("эй привет джавиз открой ютуб"),
            "открой ютуб"
        );
        assert_eq!(
            clean_wakewords_and_prompt("джарвис джарвис"),
            "джарвис джарвис"
        );
    }

    #[test]
    fn bare_wake_word_is_detected() {
        // STT часто записывает «Джарвис» криво — «жарвис» это тоже wake word.
        assert!(is_wake_only("жарвис"));
        assert!(is_wake_only("джарвис"));
        assert!(is_wake_only("эй джарвис привет"));
        assert!(!is_wake_only("джарвис какая погода"));
        assert!(!is_wake_only("погода"));
        assert!(!is_wake_only(""));
    }

    #[test]
    fn fragments_of_filler_words_are_not_questions() {
        assert!(is_filler_only("а после"));
        assert!(is_filler_only("ну вот и всё"));
        assert!(is_filler_only("значит так"));
        assert!(!is_filler_only("а какая погода"));
        assert!(!is_filler_only("послезавтра"));
        assert!(!is_filler_only("да"));
        assert!(!is_filler_only(""));
    }

    #[test]
    fn repeat_text_extraction() {
        assert_eq!(
            extract_repeat_text("скажи привет мир"),
            Some("привет мир".into())
        );
        assert_eq!(extract_repeat_text("скажи"), None);
        assert_eq!(extract_repeat_text("открой youtube"), None);
    }

    #[test]
    fn validity_filters_short_and_noise() {
        assert!(!is_valid("да"));
        assert!(!is_valid("угу"));
        assert!(is_valid("открой ютуб"));
    }

    #[test]
    fn strong_resume_markers() {
        for phrase in [
            "о чём мы говорили",
            "о чем говорили",
            "что мы обсуждали",
            "на чём мы остановились",
            "вернись к теме",
            "продолжи то, что ты говорил",
        ] {
            assert_eq!(
                extract_topic_resume(phrase),
                Some(clean_text(phrase)),
                "{phrase} должен распознаваться как возврат к теме"
            );
        }
    }

    #[test]
    fn wake_words_are_stripped_from_resume() {
        assert_eq!(
            extract_topic_resume("Джарвис, слушай, о чём говорили"),
            Some("о чём говорили".into())
        );
    }

    #[test]
    fn short_weak_resume_markers() {
        assert_eq!(extract_topic_resume("забыли"), Some("забыли".into()));
        assert_eq!(
            extract_topic_resume("мы это забыли"),
            Some("мы это забыли".into())
        );
        assert_eq!(extract_topic_resume("вернись"), Some("вернись".into()));
    }

    #[test]
    fn forgotten_thing_is_not_a_resume() {
        // Новая просьба, а не возврат к теме.
        assert_eq!(extract_topic_resume("мы забыли купить хлеб"), None);
        assert_eq!(extract_topic_resume("забыл включить свет в спальне"), None);
        assert_eq!(
            extract_topic_resume("продолжи то что я говорил вчера про ремонт"),
            None
        );
    }

    #[test]
    fn ordinary_questions_are_not_resume() {
        assert_eq!(extract_topic_resume("что такое марс"), None);
        assert_eq!(extract_topic_resume("открой youtube"), None);
        assert_eq!(extract_topic_resume("расскажи про погоду"), None);
    }

    #[test]
    fn today_russian_sane() {
        let today = today_russian();
        // «24 октября 2026, четверг» — месяц и день недели на месте.
        assert!(MONTHS_GENITIVE.iter().any(|m| today.contains(m)));
        assert!(today.contains("202"));
        assert!(WEEKDAYS.iter().any(|w| today.contains(w)));
    }

    #[test]
    fn calendar_day_offset_is_deterministic() {
        let a = calendar_answer("какой день будет послезавтра").expect("ответ");
        assert!(a.starts_with("Послезавтра"), "получено: {a}");
        assert!(WEEKDAYS.iter().any(|w| a.contains(w)), "получено: {a}");
        assert!(a.contains("20"), "год не попал в ответ: {a}");
    }

    #[test]
    fn calendar_today_weekday() {
        let a = calendar_answer("а какой сегодня день недели").expect("ответ");
        assert!(a.starts_with("Сегодня"), "получено: {a}");
    }

    #[test]
    fn calendar_words_not_adjacent() {
        // «какой сейчас год»: слова вопроса не стоят подряд — раньше такой
        // вопрос проваливался в LLM и ловил выдуманный tool-блок.
        let a = calendar_answer("какой сейчас год").expect("ответ");
        assert!(a.contains("год"), "получено: {a}");
        let b = calendar_answer("какой сейчас месяц").expect("ответ");
        assert!(
            MONTHS_NOMINATIVE.iter().any(|m| b.contains(m)),
            "получено: {b}"
        );
        let c = calendar_answer("а какое сейчас число").expect("ответ");
        assert!(c.contains("года"), "получено: {c}");
    }

    #[test]
    fn parse_duration_word_numbers() {
        // STT пишет числа словами — «на двадцать секунд» раньше ловилось
        // как «открой таймер», а не постановка.
        assert_eq!(
            parse_duration("поставь таймер на двадцать секунд"),
            Some(20)
        );
        assert_eq!(parse_duration("поставь таймер на 5 минут"), Some(300));
        assert_eq!(parse_duration("таймер на полчаса"), Some(1800));
        assert_eq!(parse_duration("на полминуты"), Some(30));
        assert_eq!(
            parse_duration("поставь таймер на полтора часа"),
            None // полтора не поддерживаем — уйдёт в LLM
        );
        assert_eq!(parse_duration("расскажи про таймеры"), None);
    }

    #[test]
    fn percent_answer_computes_deterministically() {
        assert_eq!(
            percent_answer("сколько будет 15 процентов от 2400").as_deref(),
            Some("15 процентов от 2400 — это 360.")
        );
        assert_eq!(
            percent_answer("посчитай 20 процентов от 150").as_deref(),
            Some("20 процентов от 150 — это 30.")
        );
        // STT пишет числа словами: «двадцать секунд» ловится таймером,
        // «пятнадцать процентов от двух тысяч четырёхсот» — процентами.
        assert_eq!(
            percent_answer("сколько будет пятнадцать процентов от двух тысяч четырёхсот")
                .as_deref(),
            Some("15 процентов от 2400 — это 360.")
        );
        assert_eq!(
            percent_answer("двадцать пять процентов от 80").as_deref(),
            Some("25 процентов от 80 — это 20.")
        );
        // Не проценты — None (вопрос уходит в LLM).
        assert_eq!(percent_answer("расскажи про проценты в банке"), None);
    }

    #[test]
    fn calendar_number_tomorrow() {
        let a = calendar_answer("какое завтра число").expect("ответ");
        assert!(a.starts_with("Завтра будет"), "получено: {a}");
        assert!(
            MONTHS_GENITIVE.iter().any(|m| a.contains(m)),
            "получено: {a}"
        );
    }

    #[test]
    fn calendar_does_not_capture_a_search_prompt() {
        // Промпт с результатами поиска: «какой» из вопроса пользователя и
        // «год» из чужого текста — это не вопрос о календаре. Раньше ответ на
        // вопрос о принтере уходил в «Сейчас 2026 год».
        let prompt = "Результаты поиска в интернете по запросу «какой принтер самый лучший в категории 90 000 рублей»:\n\n[1] Лучший принтер 2024 года: HP LaserJet MFP\nСколько стоит хороший принтер для дома\n\nНа основе этих результатов ответь на вопрос пользователя. Кратко: 1-3 предложения, только суть, на русском языке.";
        assert!(calendar_answer(prompt).is_none());
        // И сам вопрос пользователя — не вопрос о дате.
        assert!(calendar_answer("какой принтер самый лучший в категории 90 000 рублей?").is_none());
        // Разнесённые по фразе «какой» и «год» тоже не про дату.
        assert!(calendar_answer("какой принтер лучше и в каком году он вышел").is_none());
    }

    #[test]
    fn non_calendar_questions_pass_through() {
        assert!(calendar_answer("какая сегодня погода").is_none());
        assert!(calendar_answer("кто такая лариса долина").is_none());
        assert!(calendar_answer("сколько будет дважды два").is_none());
        // Регрессия на подстроки: «год» внутри «город»/«погода», «день»
        // внутри «деньги» раньше выдавали «Сегодня 2026 год» не по теме.
        assert!(calendar_answer("какой город столица австралии").is_none());
        assert!(calendar_answer("какая погода в городе").is_none());
        assert!(calendar_answer("сколько денег нужно").is_none());
        assert!(calendar_answer("какой сегодня праздник").is_none());
        // Вопрос о событии, а не о текущей дате: «каком» + «году» раньше
        // перехватывались календарём и давали «Сейчас 2026 год».
        assert!(calendar_answer("в каком году родился дональд трамп").is_none());
        assert!(calendar_answer("в каком году умер пушкин").is_none());
        assert!(calendar_answer("в каком году основали москву").is_none());
        assert!(calendar_answer("какого года выпуска эта машина").is_none());
        // А обычные вопросы про «сейчас» по-прежнему считаются сами.
        assert!(calendar_answer("какой сейчас год").is_some());
        assert!(calendar_answer("какой сегодня день").is_some());
    }

    #[test]
    fn calendar_year_ignores_day_offset() {
        let this_year = civil_from_days(epoch_days()).0;
        let a = calendar_answer("какой завтра год").expect("ответ");
        // «Завтра 2026 год» — абсурд: завтра год тот же самый.
        assert_ne!(a, format!("Завтра {this_year} год."), "получено: {a}");
    }
