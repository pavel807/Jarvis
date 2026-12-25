//! No timer decides whether text is final. A backend must reach its protocol
//! terminator before this module may publish any text or return a tool call.
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) fn check_end(reason: Option<&str>, done: bool) -> Result<(), &'static str> {
    match reason {
        Some("stop" | "end_turn" | "eos" | "eos_token" | "completed") => Ok(()),
        None if done => Ok(()),
        _ => Err("Модель не завершила ответ. Черновик отброшен."),
    }
}

// Backends using snapshots (Uzu) replace the entire previous reply. A tool
// is a snapshot too and can disappear before the stream actually ends.
#[derive(Default)]
pub(crate) struct Latest(String);
impl Latest {
    pub fn replace(&mut self, snapshot: String) {
        self.0 = snapshot;
    }
    pub fn take(self) -> String {
        self.0
    }
}

pub(crate) fn visible(raw: &str) -> Result<String, &'static str> {
    // All chunks have been collected. This also handles tags split across
    // deltas, and a closing tag whose opening tag was in the template.
    let mut rest = raw.trim();
    const MARKERS: [(&str, &str); 4] = [
        ("<think>", "</think>"),
        ("<thinking>", "</thinking>"),
        ("<reasoning>", "</reasoning>"),
        ("<analysis>", "</analysis>"),
    ];
    loop {
        let lower = rest.to_ascii_lowercase();
        let Some((pos, tag, closing)) = MARKERS
            .iter()
            .flat_map(|(a, b)| [(*a, false), (*b, true)])
            .filter_map(|(t, c)| lower.find(t).map(|pos| (pos, t, c)))
            .min_by_key(|x| x.0)
        else {
            break;
        };
        let suffix = &rest[pos + tag.len()..];
        if closing {
            rest = suffix.trim_start();
        } else {
            let end = MARKERS.iter().find(|(t, _)| *t == tag).unwrap().1;
            let i = suffix
                .to_ascii_lowercase()
                .find(end)
                .ok_or("Модель не закончила рассуждение.")?;
            rest = suffix[i + end.len()..].trim_start();
        }
    }
    if let Some((_, tail)) = rest.rsplit_once("<final>") {
        rest = tail
            .strip_suffix("</final>")
            .ok_or("Нет конца ответа модели.")?
            .trim();
    }
    // Never transform structured calls, lists, source code or individual words.
    if rest.contains(['<', '{', '[', '`']) {
        return Ok(rest.to_owned());
    }
    // Collapse only an exact repetition of a whole sentence/paragraph in
    // the same turn. Two separate user questions can have identical answers.
    let mut out = String::new();
    let mut previous = "";
    let mut start = 0;
    for (i, c) in rest.char_indices() {
        let end = i + c.len_utf8();
        if (matches!(c, '.' | '!' | '?' | '…')
            && (end == rest.len() || rest[end..].starts_with(char::is_whitespace)))
            || c == '\n'
        {
            let unit = rest[start..end].trim();
            if !unit.is_empty() {
                if unit != previous || unit.split_whitespace().count() < 2 {
                    out.push_str(&rest[start..end]);
                } else if c == '\n' {
                    out.push('\n');
                }
                previous = unit;
            } else {
                out.push_str(&rest[start..end]);
            }
            start = end;
        }
    }
    let tail = &rest[start..];
    if tail.trim() != previous || previous.split_whitespace().count() < 2 {
        out.push_str(tail);
    }
    Ok(out.trim().to_owned())
}

pub(crate) fn finish(
    raw: &str,
    cancel: &AtomicBool,
    mut sentence: impl FnMut(&str),
    mut progress: impl FnMut(&str),
) -> Result<String, &'static str> {
    if cancel.load(Ordering::Acquire) {
        return Err("Отменено.");
    }
    let text = visible(raw)?;
    if cancel.load(Ordering::Acquire) {
        return Err("Отменено.");
    }
    if !text.is_empty() && !text.contains("<tool") && !text.starts_with(['{', '[']) {
        progress(&text);
        if !cancel.load(Ordering::Acquire) {
            sentence(&text);
        }
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_last_snapshot() {
        let mut s = Latest::default();
        for draft in [
            "Сейчас проверю.",
            "<tool>{}</tool>",
            "<think>мысль</think>Старое",
            "Новый ответ.",
        ] {
            s.replace(draft.into());
        }
        let (mut audio, mut ui) = (vec![], vec![]);
        let x = finish(
            &s.take(),
            &false.into(),
            |t| audio.push(t.to_owned()),
            |t| ui.push(t.to_owned()),
        )
        .unwrap();
        assert_eq!(audio, ["Новый ответ."]);
        assert_eq!(audio, ui);
        assert_eq!(x, audio[0]);
    }
    #[test]
    fn no_partial() {
        for s in ["<think>думаю", "<reasoning>почти", "<final>не готов"] {
            assert!(finish(s, &false.into(), |_| panic!(), |_| panic!()).is_err())
        }
        assert!(finish("результат", &true.into(), |_| panic!(), |_| panic!()).is_err());
        assert_eq!(visible("старое</think>новое").unwrap(), "новое");
        assert_eq!(
            visible("черновик<think>текст</think> <final>Готово.</final>").unwrap(),
            "Готово."
        );
    }
    #[test]
    fn no_tools_in_voice() {
        let s = "<think><tool>черновик</tool></think><tool>{}</tool>";
        assert_eq!(
            finish(s, &false.into(), |_| panic!(), |_| panic!()).unwrap(),
            "<tool>{}</tool>"
        );
    }
    #[test]
    fn exact_sentence_only() {
        assert_eq!(
            visible("Готово к запуску. Готово к запуску. Всё работает.").unwrap(),
            "Готово к запуску. Всё работает."
        );
        for s in [
            "Да! Да!",
            "Цена 2.5. Цена 3.5.",
            "`это код. это код.`",
            "Снова здесь.",
        ] {
            for _ in 0..2 {
                assert_eq!(visible(s).unwrap(), s);
            }
        }
    }
    #[test]
    fn end_of_stream() {
        assert!(check_end(None, true).is_ok());
        assert!(check_end(Some("stop"), false).is_ok());
        assert!(check_end(None, false).is_err());
        for v in ["length", "error", "content_filter", "cancelled"] {
            assert!(check_end(Some(v), true).is_err())
        }
    }
}
