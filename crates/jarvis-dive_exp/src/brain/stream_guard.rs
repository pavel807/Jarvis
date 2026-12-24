//! Защита стриминга: отслеживает частичные строки, сбросы и обрывы.

/// Состояние стриминга: накапливает неполные строки.
pub struct StreamGuard {
    buf: String,
}

impl Default for StreamGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamGuard {
    pub fn new() -> Self {
        Self { buf: String::new() }
    }

    /// Скормить кусок текста. Возвращает завершённые строки (с \n).
    pub fn feed(&mut self, chunk: &str) -> Vec<String> {
        self.buf.push_str(chunk);
        let mut lines = Vec::new();
        let mut start = 0usize;
        while let Some(rel) = self.buf[start..].find('\n') {
            let end = start + rel;
            lines.push(self.buf[start..end].to_string());
            start = end + 1;
        }
        if start > 0 {
            self.buf.drain(..start);
        }
        lines
    }

    /// Оставшийся неполный буфер.
    pub fn remainder(&self) -> &str {
        &self.buf
    }

    /// Сброс (новый стрим).
    pub fn reset(&mut self) {
        self.buf.clear();
    }
}
