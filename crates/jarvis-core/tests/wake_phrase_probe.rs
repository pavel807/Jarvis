//! Временная проверка сопоставления фразы-активации.
use jarvis_core::wake_ctc::{CtcScratch, match_word_text, normalize_word};

#[test]
fn probe() {
    let mut s = CtcScratch::default();
    for (decoded, phrase) in [
        ("Компьютер", "компьютер"),
        ("Компьютер.", "компьютер"),
        ("компьютер включи свет", "компьютер"),
        ("Эй, компьютер", "компьютер"),
        ("Джарвис", "джарвис"),
        ("Jarvis.", "джарвис"),
    ] {
        let w = normalize_word(phrase);
        let m = match_word_text(decoded, &mut s, &w);
        eprintln!(
            "decoded={decoded:?} phrase={phrase:?} norm={w:?} match={:?}",
            m.as_ref()
                .map(|x| (x.score, x.edits, x.phonetic, x.first_ok))
        );
    }
}
