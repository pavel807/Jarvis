#![forbid(unsafe_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    pub id: String,
    pub name: String,
    #[cfg(windows)]
    pub muted: bool,
    pub processes: Vec<u32>,
}

pub fn same_app(a: &str, b: &str) -> bool {
    !a.is_empty()
        && !b.is_empty()
        && (a == b
            || a.strip_prefix(b).is_some_and(|s| s.starts_with('.'))
            || b.strip_prefix(a).is_some_and(|s| s.starts_with('.')))
}
