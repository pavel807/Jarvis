//! Кастомные SVG-иконки для Freefall-агента.
//!
//! Каждая иконка — функция, возвращающая SVG-строку. Иконки не зависят от
//! внешних файлов: они вкомпилированы в бинарник.
//!
//! Используем `r##"..."##` (двойной хэш), чтобы `"#` внутри hex-цветов
//! не закрывало сырой литерал раньше времени.

/// Основная иконка Freefall — стилизованный падающий человечек / точка
/// захвата экрана.
pub fn freefall_icon() -> &'static str {
    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" fill="none">
  <circle cx="32" cy="16" r="10" fill="#4A90D9" stroke="#2C5F8A" stroke-width="2"/>
  <path d="M32 26 L32 44 Q32 52 26 56" fill="none" stroke="#4A90D9" stroke-width="3" stroke-linecap="round"/>
  <circle cx="22" cy="58" r="4" fill="#4A90D9"/>
  <circle cx="38" cy="58" r="4" fill="#4A90D9"/>
  <path d="M18 34 l8 4 l-6 8" fill="none" stroke="#8B5CF6" stroke-width="2.5" stroke-linecap="round"/>
</svg>"##
}

/// Иконка мозга (brain) — планировщик.
pub fn brain_icon() -> &'static str {
    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" fill="none">
  <path d="M20 14 Q14 14 14 20 L14 44 Q14 50 20 50 L30 50 Q36 50 36 44 L36 38" fill="none" stroke="#8B5CF6" stroke-width="3" stroke-linecap="round"/>
  <path d="M44 14 Q50 14 50 20 L50 44 Q50 50 44 50 L34 50 Q28 50 28 44 L28 38" fill="none" stroke="#F472B6" stroke-width="3" stroke-linecap="round"/>
  <path d="M30 24 Q36 20 44 24" fill="none" stroke="#F472B6" stroke-width="2.5" stroke-linecap="round"/>
  <circle cx="32" cy="30" r="3" fill="#8B5CF6"/>
</svg>"##
}

/// Иконка захвата экрана (capture).
pub fn capture_icon() -> &'static str {
    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" fill="none">
  <rect x="8" y="12" width="48" height="36" rx="4" fill="#10B981" stroke="#059669" stroke-width="2"/>
  <circle cx="42" cy="30" r="5" fill="#FBBF24" stroke="#D97706" stroke-width="1.5"/>
  <line x1="22" y1="40" x2="34" y2="40" stroke="#059669" stroke-width="2.5" stroke-linecap="round"/>
  <line x1="22" y1="44" x2="30" y2="44" stroke="#059669" stroke-width="2.5" stroke-linecap="round"/>
</svg>"##
}

/// Иконка безопасности (safety / gate).
pub fn safety_icon() -> &'static str {
    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" fill="none">
  <rect x="12" y="12" width="40" height="40" rx="6" fill="#FEE2E2" stroke="#DC2626" stroke-width="2"/>
  <path d="M32 24 L38 32 L26 40 Z" fill="#DC2626"/>
  <path d="M20 50 L24 50 L26 48 L26 54 L24 54 L22 52 Z" fill="#DC2626"/>
</svg>"##
}

/// Иконка команды (command / verb).
pub fn command_icon() -> &'static str {
    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" fill="none">
  <rect x="10" y="14" width="44" height="36" rx="4" fill="#1E293B" stroke="#334155" stroke-width="1.5"/>
  <line x1="18" y1="28" x2="46" y2="28" stroke="#F8FAFC" stroke-width="2.5" stroke-linecap="round"/>
  <line x1="18" y1="36" x2="40" y2="36" stroke="#94A3B8" stroke-width="2.5" stroke-linecap="round"/>
  <line x1="18" y1="44" x2="34" y2="44" stroke="#64748B" stroke-width="2.5" stroke-linecap="round"/>
  <circle cx="46" cy="36" r="3" fill="#F472B6"/>
</svg>"##
}

/// Иконка рисования (draw).
pub fn draw_icon() -> &'static str {
    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" fill="none">
  <path d="M16 48 L24 32 L32 40 L44 24 L56 48" fill="none" stroke="#F472B6" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>
  <circle cx="22" cy="28" r="3" fill="#8B5CF6"/>
  <circle cx="50" cy="44" r="3" fill="#F472B6"/>
</svg>"##
}

/// Иконка провайдера моделей (jarvis-core).
pub fn provider_icon() -> &'static str {
    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" fill="none">
  <circle cx="32" cy="32" r="20" fill="#10B981" stroke="#059669" stroke-width="2"/>
  <path d="M24 32 L36 32 M32 24 L32 36" stroke="#F8FAFC" stroke-width="3" stroke-linecap="round"/>
  <circle cx="32" cy="32" r="8" fill="#059669"/>
</svg>"##
}

/// Все иконки в одном месте — для отрисовки в UI.
pub fn all_icons() -> Vec<(&'static str, &'static str)> {
    vec![
        ("freefall", freefall_icon()),
        ("brain", brain_icon()),
        ("capture", capture_icon()),
        ("safety", safety_icon()),
        ("command", command_icon()),
        ("draw", draw_icon()),
        ("provider", provider_icon()),
    ]
}
