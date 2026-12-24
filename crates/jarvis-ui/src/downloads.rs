//! Card state stays alive across navigation and asynchronous catalog scans.
use std::collections::HashMap;
use std::time::Instant;

#[derive(Default)]
pub struct Downloads(HashMap<String, State>);

pub enum State {
    Running { started: Instant, pct: Option<u8> },
    Failed(String),
}

impl Downloads {
    pub fn begin(&mut self, name: &str) -> bool {
        if matches!(self.get(name), Some(State::Running { .. })) {
            return false;
        }
        self.0.insert(
            name.into(),
            State::Running {
                started: Instant::now(),
                pct: None,
            },
        );
        true
    }
    pub fn get(&self, name: &str) -> Option<&State> {
        self.0.get(name)
    }
    pub fn busy(&self) -> bool {
        self.0.values().any(|s| matches!(s, State::Running { .. }))
    }
    pub fn update(&mut self, name: &str, percent: u8) {
        if let Some(State::Running { pct, .. }) = self.0.get_mut(name) {
            *pct = Some(percent.min(99));
        }
    }
    pub fn finish(&mut self, name: &str, result: Result<(), String>) {
        if let Err(message) = result {
            self.0.insert(name.into(), State::Failed(message));
        } else {
            self.0.remove(name);
        }
    }
    pub fn clear(&mut self, name: &str) {
        self.0.remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn double_click_cannot_start_a_second_copy() {
        let mut d = Downloads::default();
        assert!(d.begin("a"));
        d.update("a", 39);
        assert!(!d.begin("a"));
        assert!(matches!(
            d.get("a"),
            Some(State::Running { pct: Some(39), .. })
        ));
    }
    #[test]
    fn network_completion_is_not_an_install() {
        let mut d = Downloads::default();
        d.begin("a");
        d.update("a", 100);
        assert!(matches!(
            d.get("a"),
            Some(State::Running { pct: Some(99), .. })
        ));
        d.finish("a", Err("archive".into()));
        d.update("a", 100);
        assert!(matches!(d.get("a"),Some(State::Failed(s)) if s=="archive"));
        assert!(d.begin("a"));
        assert!(matches!(d.get("a"), Some(State::Running { pct: None, .. })));
        d.finish("a", Ok(()));
        assert!(d.get("a").is_none());
    }
    #[test]
    fn independent_models_do_not_clear_each_other() {
        let mut d = Downloads::default();
        d.begin("voice");
        d.begin("llm");
        d.finish("voice", Ok(()));
        assert!(d.busy());
        d.finish("llm", Err("network".into()));
        assert!(!d.busy());
    }
}
