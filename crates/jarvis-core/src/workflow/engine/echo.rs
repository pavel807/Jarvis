//! Short-lived, per-engine reference of text sent to the audio player.
use super::AudioMessage;
use crate::core::text::word_similarity;
use std::collections::VecDeque;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

const TTL: Duration = Duration::from_secs(15);
const MAX_WORDS: usize = 512;

#[derive(Clone, Default)]
pub(crate) struct Echo(VecDeque<(Instant, String)>);

// Conservative local concept vocabulary. Never collapse opposites, names or numbers.
fn concept(word: &str) -> &str {
    match word {
        "теперь" | "ныне" => "сейчас",
        "льет" | "идет" => "идет",
        "мощный" => "сильный",
        "ливень" => "дождь",
        "ожидается" | "прогнозируется" => "будет",
        "сегодняшний" => "сегодня",
        "запущено" => "открыто",
        "программа" => "приложение",
        "запрос" => "просьба",
        "исполнено" => "выполнено",
        "отыскал" => "нашел",
        "информация" => "сведения",
        "рассказать" => "сообщить",
        _ => word,
    }
}

fn key(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ё' { 'е' } else { c })
        .collect()
}

fn similar(a: &str, b: &str) -> bool {
    a == b
        || concept(a) == concept(b)
        || (a.len().max(b.len()) <= 96
            && a.chars().count().min(b.chars().count()) >= 5
            && !a.chars().chain(b.chars()).any(char::is_numeric)
            && word_similarity(a, b)
                >= if a.chars().count().max(b.chars().count()) >= 9 {
                    0.66
                } else {
                    0.8
                })
}

/// Copies sent to LLM and batch workers live until those workers finish. Forward
/// even after a turn is superseded: a reminder can retain an audio sender.
pub(super) fn track_turn(
    player: Sender<AudioMessage>,
) -> (Sender<AudioMessage>, std::thread::JoinHandle<()>) {
    let (tx, rx) = channel();
    let worker = std::thread::spawn(move || {
        for message in rx {
            if player.send(message).is_err() {
                break;
            }
        }
    });
    (tx, worker)
}

// Confined to the STT worker. No model load, tensor operations or network
// requests on the microphone/player threads. Missing weights mean lexical only.
#[derive(Default)]
pub(crate) struct Semantic {
    model: Option<crate::embeddings::Index>,
}

impl Semantic {
    pub(crate) fn filter(&self, history: &mut Echo, text: &str, now: Instant) -> Option<String> {
        let clean = history.filter(text, now)?;
        // Preserve short residual commands even when the combined utterance
        // is semantically close to the assistant's answer.
        if clean != text && clean.split_whitespace().count() <= 2 {
            return Some(clean);
        }
        (!self.rejects(history, text, now)).then_some(clean)
    }

    fn rejects(&self, history: &Echo, text: &str, now: Instant) -> bool {
        let input = std::cell::OnceCell::new();
        history.is_paraphrase(text, now, |heard, spoken| {
            let Some(model) = self.model.as_ref().or_else(|| crate::embeddings::shared()) else {
                return false;
            };
            let Ok(query) = input.get_or_init(|| model.vector(&heard.to_lowercase())) else {
                return false;
            };
            let Ok(reference) = model.vector(spoken) else {
                return false;
            };
            // embed_document returns L2-normalized vectors.
            let score = crate::embeddings::similarity(query, &reference);
            // A reordering with several identical content words is stronger
            // evidence than topical similarity alone.
            let shared = heard
                .split_whitespace()
                .map(key)
                .filter(|w| w.chars().count() >= 4 && spoken.split_whitespace().any(|r| r == w))
                .take(3)
                .count();
            let threshold = if shared == 3 { 0.80 } else { 0.90 };
            (threshold..=1.001).contains(&score)
        })
    }
}

impl Echo {
    // Only compare complete utterances of comparable length. Semantic similarity
    // alone is not evidence that an extra command or a changed number is echo.
    fn is_paraphrase(
        &self,
        text: &str,
        now: Instant,
        mut same: impl FnMut(&str, &str) -> bool,
    ) -> bool {
        let n = text.split_whitespace().count();
        if !(4..=48).contains(&n)
            || text.contains('?')
            || text.chars().any(char::is_numeric)
            || text.split_whitespace().map(key).any(|w| {
                matches!(
                    w.as_str(),
                    "не" | "нет"
                        | "стоп"
                        | "замолчи"
                        | "хватит"
                        | "остановись"
                        | "отмена"
                        | "джарвис"
                        | "открой"
                        | "включи"
                        | "выключи"
                )
            })
        {
            return false;
        }
        let mut refs = self.0.iter().rev().peekable();
        for _ in 0..3 {
            let Some(&(at, _)) = refs.peek().copied() else {
                break;
            };
            if now.saturating_duration_since(at) >= TTL {
                break;
            }
            let mut words = Vec::new();
            while let Some((_, word)) = refs.next_if(|(time, _)| *time == at) {
                words.push(word.as_str());
            }
            if words.len().abs_diff(n) <= 1 && !words.contains(&"не") {
                words.reverse();
                if same(text, &words.join(" ")) {
                    return true;
                }
            }
        }
        false
    }

    // Synthesis and playback can outlast the tail window. Only keep the
    // current batch alive, not all earlier conversational turns.
    pub(super) fn advance(&mut self, now: Instant, playing: bool) {
        while self
            .0
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) >= TTL)
        {
            self.0.pop_front();
        }
        if !playing {
            return;
        }
        if let Some((latest, _)) = self.0.back() {
            let latest = *latest;
            for (at, _) in self.0.iter_mut().rev().take_while(|(at, _)| *at == latest) {
                *at = now;
            }
        }
    }

    pub(crate) fn record(&mut self, text: &str, now: Instant) {
        for word in text.split_whitespace().map(key).filter(|w| !w.is_empty()) {
            if self.0.len() == MAX_WORDS {
                self.0.pop_front();
            }
            self.0.push_back((now, word));
        }
    }

    pub(super) fn filter(&mut self, text: &str, now: Instant) -> Option<String> {
        self.advance(now, false);
        if self.0.is_empty() {
            return Some(text.to_owned());
        }
        let words: Vec<_> = text
            .split_whitespace()
            .map(|raw| (raw, key(raw)))
            .filter(|(_, w)| !w.is_empty())
            .collect();
        if let [(_, word)] = words.as_slice()
            && word.chars().count() >= 5
            && !matches!(
                word.as_str(),
                "замолчи" | "хватит" | "остановись" | "отмена"
            )
            && self.0.iter().any(|(_, w)| word == w)
        {
            return None;
        }
        let mut keep = Vec::new();
        let mut rest = words.as_slice();
        // Greedy longest matching n-gram. Do not drop an isolated shared word
        // from a command, or a short prepositional phrase like «в Москве».
        while let Some(((raw, word), tail)) = rest.split_first() {
            let n = self
                .0
                .iter()
                .enumerate()
                .filter(|(_, (_, w))| similar(word, w))
                .map(|(i, _)| {
                    rest.iter()
                        .zip(self.0.iter().skip(i))
                        .take_while(|((_, a), (_, b))| similar(a, b))
                        .count()
                })
                .max()
                .unwrap_or(0);
            let (prefix, remaining) = rest.split_at_checked(n)?;
            if n >= 3
                || (n == 2
                    && (words.len() == 2
                        || prefix.iter().flat_map(|(_, w)| w.chars()).count() >= 9))
            {
                rest = remaining;
            } else {
                keep.push(*raw);
                rest = tail;
            }
        }
        if keep.len() == words.len() || keep.last().is_some_and(|word| key(word) == "не") {
            Some(text.to_owned())
        } else if keep.is_empty() {
            None
        } else {
            Some(keep.join(" "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires local Giga Burnpack"]
    fn real_semantic_paraphrase_and_unrelated_command() -> anyhow::Result<()> {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/giga-embeddings");
        let semantic = Semantic {
            model: Some(crate::embeddings::Index::new(
                crate::embeddings::Embeddings::load(dir)?,
            )),
        };
        let now = Instant::now();
        let mut echo = Echo::default();
        echo.record("Москва является столицей Российской Федерации", now);
        assert!(!semantic.rejects(&echo, "Поставь таймер на десять минут", now));
        assert!(!semantic.rejects(&echo, "Париж является столицей Французской Республики", now));
        assert_eq!(
            semantic.filter(&mut echo, "Столица Российской Федерации это Москва", now),
            None
        );
        Ok(())
    }

    #[test]
    fn semantic_gate_does_not_erase_user_additions_or_stop() {
        let mut echo = Echo::default();
        let now = Instant::now();
        echo.record("Вечером будет идти дождь", now);
        let same = |_: &str, _: &str| true;
        assert!(echo.is_paraphrase("После заката ожидаются осадки", now, same));
        assert!(!echo.is_paraphrase("После заката ожидаются осадки стоп", now, same));
        assert!(!echo.is_paraphrase("Вечером будет идти дождь открой браузер", now, same));
        assert!(!echo.is_paraphrase("После заката ожидаются осадки", now + TTL, same));
    }

    #[test]
    fn queued_text_is_not_echo_until_playback() {
        let (player, rx) = channel();
        let player_state = crate::tts::SharedTtsState::new();
        let (tx, worker) = track_turn(player);
        let answer = "Завтра ожидается дождь";
        tx.send(AudioMessage::SynthesizeAndPlay(answer.into()))
            .unwrap();
        drop(tx);
        assert!(matches!(
            rx.recv().unwrap(),
            AudioMessage::SynthesizeAndPlay(_)
        ));
        assert!(
            player_state
                .history
                .lock()
                .unwrap()
                .filter(answer, Instant::now())
                .is_some()
        );
        player_state.record_playback(answer);
        assert_eq!(
            player_state
                .history
                .lock()
                .unwrap()
                .filter(answer, Instant::now()),
            None
        );
        worker.join().unwrap();
    }

    #[test]
    fn subtracts_noisy_fragments_and_preserves_user_words() {
        let now = Instant::now();
        let mut echo = Echo::default();
        echo.record("Сегодня в Москве ожидается сильный дождь", now);
        echo.record("Возьмите с собой зонт", now);
        assert_eq!(echo.filter("В Москве ожидаеца сильный дождь!", now), None);
        assert_eq!(
            echo.filter("сильный дождь СТОП возьмите с собой зонт", now)
                .as_deref(),
            Some("СТОП")
        );
        assert_eq!(
            echo.filter("Сегодня в Москве открой YouTube", now)
                .as_deref(),
            Some("открой YouTube")
        );
        assert_eq!(
            echo.filter("Какая погода в Москве завтра?", now).as_deref(),
            Some("Какая погода в Москве завтра?")
        );
    }

    #[test]
    fn short_reply_and_inserted_command_are_separated() {
        let mut echo = Echo::default();
        let now = Instant::now();
        echo.record("Доброе утро", now);
        assert_eq!(
            echo.filter("Доброе утро, замолчи!", now).as_deref(),
            Some("замолчи!")
        );
        echo.record("Сейчас в Москве идет дождь", now);
        assert_eq!(
            echo.filter("Сейчас в Москве стоп идет дождь", now)
                .as_deref(),
            Some("стоп")
        );
    }

    #[test]
    fn paraphrase_expires_and_negation_is_not_a_synonym() {
        let now = Instant::now();
        let mut echo = Echo::default();
        echo.record("Сейчас идёт сильный дождь", now);
        assert_eq!(echo.filter("Теперь льёт мощный ливень", now), None);
        assert_eq!(
            echo.filter("Сейчас не идёт сильный дождь", now).as_deref(),
            Some("Сейчас не идёт сильный дождь")
        );
        let later = now + TTL;
        echo.record("Другой ответ", later);
        assert!(echo.filter("Сейчас идет сильный дождь", later).is_some());
        assert_eq!(echo.filter("другой ответ", later), None);
    }
}
