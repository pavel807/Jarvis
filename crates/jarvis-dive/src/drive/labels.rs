//! Normalization and exact navigation aliases shared by policy and control matching.
pub(super) fn clean(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| c.is_whitespace() || "«»“”\"'.,!?:;".contains(c))
        .to_lowercase()
        .replace('ё', "е")
}

const NAMES: &[&[&str]] = &[
    &["назад", "back", "go back", "вернуться"],
    &["вперед", "forward", "go forward"],
    &["настройки", "settings", "preferences", "параметры"],
    &[
        "поиск",
        "search",
        "find",
        "искать",
        "open search",
        "показать поиск",
    ],
    &["чаты", "chats"],
    &["контакты", "contacts"],
    &["воспроизвести", "play", "начать воспроизведение"],
    &["пауза", "pause"],
    &["библиотека", "library", "медиатека"],
    &["главная", "home", "домой", "главное"],
    &["история", "history"],
    &["избранное", "favorites", "favourites"],
    &["профиль", "profile"],
    &["справка", "help"],
    &["меню", "menu", "main menu", "главное меню"],
    &["видео", "videos"],
    &["музыка", "music"],
    &["плейлисты", "playlists"],
    &["альбомы", "albums"],
    &["исполнители", "artists"],
    &["подкасты", "podcasts"],
    &["обзор", "browse", "overview"],
    &["песни", "songs", "треки", "tracks"],
    &["уведомления", "notifications"],
    &["сообщения", "messages"],
    &["закладки", "bookmarks"],
    &["фильтры", "filters"],
    &["очередь", "queue"],
    &["текст песни", "lyrics"],
    &["полный экран", "full screen", "fullscreen"],
    &["рекомендации", "recommendations"],
    &["сегодня", "today"],
    &["календарь", "calendar"],
    &["язык", "language"],
    &["внешний вид", "appearance"],
    &["тема", "theme"],
    &["список", "list"],
    &["вид", "view"],
    &["следующий трек", "next track"],
    &["предыдущий трек", "previous track"],
];
fn key(s: &str) -> String {
    clean(s).trim_end_matches('…').trim_end().to_owned()
}
pub(super) fn navigation_alias(label: &str) -> bool {
    let key = key(label);
    NAMES.iter().any(|g| g.contains(&key.as_str()))
}
pub(super) fn alias(want: &str, actual: &str) -> bool {
    let a = key(want);
    let b = key(actual);
    a == b
        || NAMES
            .iter()
            .any(|g| g.contains(&a.as_str()) && g.contains(&b.as_str()))
}
