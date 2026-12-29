//! Shared policy for quick navigation, Live and the one-step panel.
//! It supplements the OS/window checks. A label is not an OS sandbox.
pub const PROTECTED: &str = "Файлы доступны только для чтения. Это действие может изменить данные, поэтому я его не выполнил.";

pub fn file_action(name: &str) -> bool {
    let name = name.to_lowercase().replace(
        ['\u{200b}', '\u{200c}', '\u{200d}', '\u{feff}', '&', '_'],
        "",
    );
    let name = name.replace('ё', "е");
    let word = name.split(|c: char| !c.is_alphanumeric()).any(|s| {
        [
            "save",
            "edit",
            "overwrite",
            "write",
            "delete",
            "delet",
            "remove",
            "trash",
            "erase",
            "rename",
            "move",
            "replace",
            "restore",
            "discard",
            "export",
            "import",
            "extract",
            "unzip",
            "cut",
            "paste",
            "format",
            "duplicate",
            "download",
            "upload",
            "install",
            "uninstall",
            "merge",
            "destroy",
            "truncate",
            "compress",
            "emptytrash",
            "append",
            "сохран",
            "измен",
            "редакт",
            "удал",
            "переимен",
            "перемест",
            "корзин",
            "стереть",
            "сотри",
            "записать",
            "перезапис",
            "замен",
            "вырез",
            "встав",
            "форматир",
            "распаков",
            "экспорт",
            "импорт",
            "очист",
            "скач",
            "установ",
            "восстанов",
            "дублиров",
            "прикреп",
            "загрузить",
            "обновить файл",
            "правка",
            "выполнить",
        ]
        .iter()
        .any(|prefix| s.starts_with(prefix))
    });
    word || name.contains("🗑") || name.contains("💾") || name.contains("сохранить как")
}

pub fn search_label(label: &str) -> bool {
    let key = label.to_lowercase();
    !file_action(&key)
        && key.split(|c: char| !c.is_alphanumeric()).any(|w| {
            matches!(
                w,
                "поиск"
                    | "искать"
                    | "найти"
                    | "поиска"
                    | "фильтр"
                    | "фильтровать"
                    | "search"
                    | "searchbox"
                    | "find"
                    | "filter"
                    | "searchfield"
            )
        })
}

pub fn navigation(label: &str) -> bool {
    let s = label.trim().to_lowercase();
    !file_action(&s)
        && (super::labels::navigation_alias(&s)
            || search_label(&s)
            || matches!(
                s.as_str(),
                "назад"
                    | "настройки"
                    | "settings"
                    | "preferences"
                    | "go back"
                    | "чаты"
                    | "chats"
                    | "библиотека"
                    | "library"
                    | "избранное"
                    | "favorites"
                    | "favourites"
                    | "профиль"
                    | "profile"
                    | "поиск"
                    | "вперёд"
                    | "вперед"
                    | "вверх"
                    | "ниже"
                    | "далее"
                    | "предыдущая"
                    | "следующая"
                    | "главная"
                    | "главное"
                    | "домой"
                    | "список"
                    | "вид"
                    | "история"
                    | "отмена"
                    | "справка"
                    | "контакты"
                    | "воспроизвести"
                    | "пауза"
                    | "следующий трек"
                    | "предыдущий трек"
                    | "музыка"
                    | "видео"
                    | "плейлисты"
                    | "альбомы"
                    | "back"
                    | "forward"
                    | "up"
                    | "next"
                    | "previous"
                    | "home"
                    | "view"
                    | "list"
                    | "history"
                    | "cancel"
                    | "help"
                    | "contacts"
                    | "play"
                    | "pause"
                    | "previous track"
                    | "next track"
                    | "music"
                    | "videos"
                    | "playlists"
                    | "albums"
            ))
}

pub fn safe_key(keys: &[String]) -> bool {
    let k = keys
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect::<Vec<_>>();
    match k.as_slice() {
        [s] => matches!(s.as_str(), "escape" | "esc" | "tab" | "pageup" | "pagedown"),
        [m, s] if matches!(m.as_str(), "cmd" | "command" | "meta" | "ctrl" | "control") => {
            matches!(s.as_str(), "c" | "f" | "l" | "tab")
        }
        [m, s] => m == "shift" && s == "tab",
        _ => false,
    }
}

pub fn process_blocked(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    let n = n.trim_end_matches(".exe");
    matches!(
        n,
        "finder"
            | "explorer"
            | "проводник"
            | "nautilus"
            | "dolphin"
            | "textedit"
            | "notepad"
            | "notepad++"
            | "wordpad"
            | "microsoft word"
            | "winword"
            | "pages"
            | "numbers"
            | "excel"
            | "microsoft excel"
            | "powerpnt"
            | "keynote"
            | "vim"
            | "nvim"
            | "emacs"
            | "sublime text"
            | "automator"
            | "script editor"
            | "shortcuts"
            | "powershell"
            | "cmd"
            | "pwsh"
            | "iterm2"
            | "iterm"
            | "code"
            | "cursor"
            | "xcode"
            | "bash"
            | "fish"
            | "zsh"
            | "python"
            | "node"
            | "wscript"
            | "cscript"
            | "regedit"
            | "wsl"
            | "sh"
            | "wt"
            | "terminal"
            | "терминал"
            | "windowsterminal"
            | "warp"
            | "ghostty"
            | "alacritty"
            | "wezterm"
            | "kitty"
            | "konsole"
            | "gnome-terminal"
            | "cmd.exe"
    ) || [
        "terminal",
        "powershell",
        "script editor",
        "visual studio",
        "редактор скриптов",
    ]
    .iter()
    .any(|s| n.contains(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_actions_denied() {
        for n in [
            "Save As…",
            "Отправить в корзину",
            "Переименовать…",
            "Удалить",
            "Replace existing",
            "Переместить",
            "Файл → Сохранить",
            "de\u{200b}lete",
            "🗑",
            "П&равка",
            "SaveChanges",
        ] {
            assert!(file_action(n), "{n}");
        }
        assert!(process_blocked("Explorer.EXE"));
        assert!(process_blocked("Finder"));
        for k in ["s", "delete", "backspace", "v", "x", "z"] {
            assert!(!safe_key(&["cmd".into(), k.into()]))
        }
        assert!(safe_key(&["ctrl".into(), "f".into()]));
        assert!(navigation("Искать"));
        assert!(!navigation("Сохранить поиск"));
    }
}
