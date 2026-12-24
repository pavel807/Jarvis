//! Общие помощники потоковой генерации для обоих бэкендов (candle и uzu):
//! резка текста на куски для TTS и вырезание блоков рассуждений.

/// Сколько символов копим, прежде чем отдать кусок в TTS, если предложение
/// всё не кончается. Декод ~15-20 мс/токен, поэтому длинное первое
/// предложение откладывало бы звук.
pub(crate) const MAX_SENTENCE_CHARS: usize = 80;
/// С какого места можно разорвать длинную фразу по запятой/тире, чтобы
/// звук появился раньше.
pub(crate) const MIN_CLAUSE_CHARS: usize = 22;

pub(crate) fn find_sentence_end(buf: &str) -> Option<usize> {
    buf.find(['.', '!', '?', '\n']).map(|i| i + 1)
}

/// Граница куска для TTS. Сначала пробуем конец предложения; если оно
/// затянулось — отдаём часть по запятой, двоеточию или тире.
pub(crate) fn find_chunk_end(buf: &str) -> Option<usize> {
    if let Some(pos) = find_sentence_end(buf) {
        return Some(pos);
    }
    let mut count = 0usize;
    for (i, c) in buf.char_indices() {
        count += 1;
        if count >= MIN_CLAUSE_CHARS && matches!(c, ',' | ';' | ':' | '—' | '–') {
            return Some(i + c.len_utf8());
        }
    }
    None
}

pub(crate) fn speakable(sentence: &str) -> bool {
    sentence.chars().filter(|c| c.is_alphanumeric()).count() >= 2
}

pub(crate) fn strip_think(piece: &str, suppress: &mut bool) -> String {
    const OPEN: &str = "<think>";
    const CLOSE: &str = "</think>";

    let mut out = String::new();
    let mut rest = piece;

    loop {
        if *suppress {
            match rest.find(CLOSE) {
                Some(i) => {
                    rest = &rest[i + CLOSE.len()..];
                    *suppress = false;
                }
                None => break,
            }
        } else {
            match rest.find(OPEN) {
                Some(i) => {
                    out.push_str(&rest[..i]);
                    rest = &rest[i + OPEN.len()..];
                    *suppress = true;
                }
                None => {
                    out.push_str(rest);
                    break;
                }
            }
        }
    }

    out
}

/// Split only the first long phrase earlier. Later phrases keep their normal
/// length to avoid a string of short TTS jobs. Each answer has its own buffer.
pub(crate) struct SpeechBuffer {
    text: String,
    early: bool,
}
impl SpeechBuffer {
    pub(crate) fn new() -> Self {
        Self {
            text: String::new(),
            early: crate::latency::fast(),
        }
    }
    pub(crate) fn clear(&mut self) {
        self.text.clear();
    }
    pub(crate) fn push(&mut self, delta: &str, mut emit: impl FnMut(&str)) {
        self.text.push_str(delta);
        loop {
            let buf = &self.text;
            if let Some(start) = buf.find("<tool>") {
                if start > 0 {
                    let before: String = self.text.drain(..start).collect();
                    if speakable(&before) {
                        self.early = false;
                        emit(&before);
                    }
                    continue;
                }
                let Some(end) = buf.find("</tool>") else {
                    break;
                };
                self.text.drain(..end + 7);
                continue;
            }
            let limit = if self.early { 48 } else { MAX_SENTENCE_CHARS };
            let boundary = find_chunk_end(buf).or_else(|| {
                if buf.chars().nth(limit).is_none() {
                    return None;
                }
                let pos = buf.rfind(' ')?;
                // Avoid isolated articles before a very long word or URL.
                (buf[..pos].trim().chars().count() >= MIN_CLAUSE_CHARS).then_some(pos + 1)
            });
            let Some(end) = boundary else { break };
            let part: String = self.text.drain(..end).collect();
            if !part.contains("</tool>") && speakable(&part) {
                self.early = false;
                emit(&part);
            }
        }
    }
    pub(crate) fn finish(self, mut emit: impl FnMut(&str)) {
        if !self.text.contains("<tool>") && !self.text.contains("</tool>") && speakable(&self.text)
        {
            emit(&self.text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentence_end_detection() {
        assert_eq!(find_sentence_end("Привет. Как дела"), Some(13));
        assert_eq!(find_sentence_end("Привет"), None);
        assert_eq!(find_sentence_end("Ваше\nВеличество"), Some(9));
    }

    #[test]
    fn chunks_split_at_clauses_for_early_speech() {
        assert_eq!(find_chunk_end("Привет"), None);
        assert_eq!(
            find_chunk_end("Привет, как дела?"),
            Some("Привет, как дела?".len())
        );
        let partial = "В Москве сегодня облачно, температура около минус трёх";
        let pos = find_chunk_end(partial).expect("должен найтись кусок");
        assert_eq!(&partial[..pos], "В Москве сегодня облачно,");
        let full = "В Москве сегодня облачно.";
        assert_eq!(find_chunk_end(full), Some(full.len()));
    }

    #[test]
    fn speakable_filter() {
        assert!(speakable("Стоп."));
        assert!(speakable("Да."));
        assert!(!speakable("..."));
        assert!(!speakable("—"));
    }

    #[test]
    fn think_block_stripping() {
        let mut suppress = false;
        assert_eq!(strip_think("Ответ.", &mut suppress), "Ответ.");
        assert_eq!(
            strip_think("<think>скрыто</think>Ответ.", &mut suppress),
            "Ответ."
        );

        let mut suppress = false;
        assert_eq!(strip_think("<think>часть", &mut suppress), "");
        assert!(suppress);
        assert_eq!(strip_think("1</think>Готово.", &mut suppress), "Готово.");
    }

    #[test]
    fn push_delta_emits_sentences() {
        let mut buf = SpeechBuffer::new();
        let mut out = Vec::new();
        buf.push("При", |s| out.push(s.to_string()));
        assert!(out.is_empty());
        buf.push("вет.", |s| out.push(s.to_string()));
        assert_eq!(out, vec!["Привет.".to_string()]);
    }

    #[test]
    fn faster_first_phrase_preserves_all_words() {
        let text = "Сегодня прекрасный день для небольшой прогулки по городу вместе с друзьями после окончания уроков и до ужина.";
        for early in [true, false] {
            let mut chunks = Vec::new();
            let mut buf = SpeechBuffer {
                text: String::new(),
                early,
            };
            for c in text.chars() {
                buf.push(&c.to_string(), |s| chunks.push(s.to_string()));
            }
            buf.finish(|s| chunks.push(s.to_string()));
            assert_eq!(chunks.concat(), text);
            assert_eq!(chunks[0].chars().count() < 60, early);
        }
    }
    #[test]
    fn never_say_tool_payload_even_across_chunks() {
        let mut buf = SpeechBuffer::new();
        let mut out = String::new();
        for token in [
            "<to",
            "ol>",
            "internal data. ",
            "hidden ".repeat(20).as_str(),
            "</to",
            "ol>Готово.",
            "<tool>omit",
        ] {
            buf.push(token, |s| out.push_str(s));
        }
        buf.finish(|s| out.push_str(s));
        assert_eq!(out, "Готово.");
    }
}
