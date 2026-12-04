//! Сборка промпта по chat-шаблону Qwen3.5.
//!
//! Модель использует ChatML-подобный формат с маркерами
//! `<|im_start|>role\n...<|im_end|>`. Специальные токены добавляет сам
//! шаблон, поэтому кодирование выполняется с `add_special_tokens=false`.

/// Пара «вопрос → ответ» из предыдущих обменов.
pub type ChatTurn = (String, String);

/// Префикс ответа ассистента Qwen3.5: шаблон не-thinking режима принудительно
/// закрывает блок рассуждений, чтобы модель не тратила токены на `<think>`.
pub const QWEN_ASSISTANT_PREFIX: &str = "<think>\n\n</think>\n\n";

/// Разворачивает диалог system + история + новый вопрос в готовую строку
/// для токенизатора. Специальные токены добавляет сам шаблон, поэтому
/// кодирование выполняется с `add_special_tokens=false`.
///
/// `assistant_prefix` дописывается сразу после заголовка `assistant`:
/// у Qwen3.5 — [`QWEN_ASSISTANT_PREFIX`].
pub fn build_chat_prompt(
    system: &str,
    history: &[ChatTurn],
    user: &str,
    assistant_prefix: &str,
) -> String {
    let mut out = String::new();
    // System
    out.push_str(&format!("<|im_start|>system\n{system}<|im_end|>\n"));
    // История: в ответах ассистента повторяем assistant_prefix — ровно так
    // выглядел реальный контекст при генерации. Без этого токены прошлых
    // ходов не совпадают с уже посчитанным префиксным KV-кэшем, и каждый
    // ход/шаг агента префиллится с нуля (секунды на ровном месте).
    for (q, a) in history {
        out.push_str(&format!(
            "<|im_start|>user\n{q}<|im_end|>\n\
             <|im_start|>assistant\n{assistant_prefix}{a}<|im_end|>\n"
        ));
    }
    // Новый вопрос и открытый заголовок ассистента
    out.push_str(&format!(
        "<|im_start|>user\n{user}<|im_end|>\n\
         <|im_start|>assistant\n{assistant_prefix}"
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qwen_prompt_closes_think() {
        let prompt = build_chat_prompt("Ты ассистент.", &[], "привет", QWEN_ASSISTANT_PREFIX);
        assert!(prompt.ends_with("<|im_start|>assistant\n<think>\n\n</think>\n\n"));
    }

    #[test]
    fn qwen_history_turns_keep_assistant_prefix() {
        // Префикс должен стоять и в исторических ответах: иначе токены
        // прошлого хода не совпадают с префиксным KV-кэшем, и кэш теряется
        // на каждом шаге (полный префилл заново).
        let history = vec![(
            "открой сайт".to_string(),
            "<tool>{\"name\":\"open_url\"}</tool>".to_string(),
        )];
        let prompt = build_chat_prompt("sys", &history, "дальше", QWEN_ASSISTANT_PREFIX);
        assert!(
            prompt.contains(
                "<|im_start|>assistant\n<think>\n\n</think>\n\n<tool>{\"name\":\"open_url\"}</tool><|im_end|>"
            ),
            "{prompt}"
        );
        // Второй ход начинается ровно с первого — префикс для кэша совпадает.
        let first = build_chat_prompt("sys", &[], "открой сайт", QWEN_ASSISTANT_PREFIX);
        assert!(prompt.starts_with(&first));
    }
}
