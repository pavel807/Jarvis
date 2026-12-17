//! Тесты разбора окон и .desktop-записей.

use super::apps::LinuxWindow;
use super::apps::desktop_number;
use super::apps::parse_desktop;
use super::apps::parse_wmctrl_lx;
use super::apps::split_action_number;
use super::apps::window_matches;
use super::system::parse_xrandr_connected;

#[test]
fn wmctrl_lines_parse_into_windows() {
    let out = "0x05600007  1 google-chrome.Google-chrome  pav-home Google Chrome — Новости\n\
               0x02e0000a  0 Navigator.Firefox     pav-home Реддит — Firefox\n";
    let windows = parse_wmctrl_lx(out);
    assert_eq!(windows.len(), 2);
    assert_eq!(windows[0].id, "0x05600007");
    assert_eq!(windows[0].class, "google-chrome.Google-chrome");
    assert_eq!(windows[0].title, "Google Chrome — Новости");
    assert_eq!(windows[1].class, "Navigator.Firefox");
}

#[test]
fn wmctrl_matching_understands_russian_names() {
    let window = LinuxWindow {
        id: "0x1".into(),
        class: "google-chrome.Google-chrome".into(),
        title: "Google Chrome — Новости".into(),
    };
    assert!(window_matches(&window, "хром"));
    assert!(window_matches(&window, "chrome"));
    // «Яндекс Музыка» в заголовке — не хром.
    let yandex = LinuxWindow {
        id: "0x2".into(),
        class: "yandex-browser.Yandex-browser".into(),
        title: "Яндекс Музыка".into(),
    };
    assert!(!window_matches(&yandex, "хром"));
    assert!(window_matches(&yandex, "яндекс"));
}

#[test]
fn xrandr_first_connected_output_wins() {
    let out = "Screen 0: minimum 320 x 200, current 1920 x 1080\n\
               eDP-1 connected primary 1920x1080+0+0 (normal left inverted right x axis y axis)\n\
               DP-1 disconnected (normal left inverted right x axis y axis)\n\
               HDMI-1 connected 2560x1440+1920+0\n";
    assert_eq!(parse_xrandr_connected(out), Some("eDP-1".to_string()));
    assert_eq!(parse_xrandr_connected("no outputs"), None);
}

#[test]
fn action_number_split_and_desktop_digits() {
    assert_eq!(split_action_number("desktop 3"), ("desktop", Some("3")));
    assert_eq!(split_action_number("half_left"), ("half_left", None));
    assert_eq!(split_action_number(" minimizeall "), ("minimizeall", None));
    assert_eq!(desktop_number("3"), Some(3));
    assert_eq!(desktop_number("стол 3"), Some(3));
    assert_eq!(desktop_number("третий"), None);
    assert_eq!(desktop_number(""), None);
}

#[test]
fn desktop_entry_parses_name_ru_and_exec() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("test-app.desktop");
    std::fs::write(
        &file,
        "[Desktop Entry]\nType=Application\nName=Test App\nName[ru]=Тестовое приложение\nExec=/usr/bin/testapp --flag %U\n",
    )
    .unwrap();
    let app = parse_desktop(&file, "test-app").expect("запись разобрана");
    assert_eq!(app.name, "Тестовое приложение");
    assert_eq!(app.exec_bin, "/usr/bin/testapp");

    // Hidden-записи не считаются приложениями.
    let hidden = dir.path().join("hidden.desktop");
    std::fs::write(
        &hidden,
        "[Desktop Entry]\nType=Application\nName=Hidden\nExec=x\nHidden=true\n",
    )
    .unwrap();
    assert!(parse_desktop(&hidden, "hidden").is_none());

    // Записи-демоны (foot --server) не попадают в каталог: у них нет
    // собственного окна, а модель видит их как правдоподобное имя.
    let daemon = dir.path().join("foot-server.desktop");
    std::fs::write(
        &daemon,
        "[Desktop Entry]\nType=Application\nName=Foot Server\nExec=foot --server\n",
    )
    .unwrap();
    assert!(parse_desktop(&daemon, "foot-server").is_none());

    // Обычное приложение, в имени которого «-server» — часть слова,
    // не выкидываем: правило точное, по целому слову.
    let normal = dir.path().join("openserver.desktop");
    std::fs::write(
        &normal,
        "[Desktop Entry]\nType=Application\nName=OpenServer Panel\nExec=/usr/bin/openserver %U\n",
    )
    .unwrap();
    assert!(parse_desktop(&normal, "openserver").is_some());

    // Категория TerminalEmulator — универсальный признак терминала,
    // работает для любого названия.
    let term = dir.path().join("blackbox.desktop");
    std::fs::write(
        &term,
        "[Desktop Entry]\nType=Application\nName=Black Box\nExec=blackbox\nCategories=Utility;TerminalEmulator;\n",
    )
    .unwrap();
    let app = parse_desktop(&term, "blackbox").expect("запись разобрана");
    assert!(app.terminal, "категория TerminalEmulator распознана");

    // Exec=env VAR=... app — распространённая форма GNOME-записей:
    // имя процесса — уже после присваиваний, а не «env».
    let env_file = dir.path().join("env-app.desktop");
    std::fs::write(
        &env_file,
        "[Desktop Entry]\nType=Application\nName=Env App\n\
         Exec=env BAMF_DESKTOP_FILE_HINT=/x/y gnome-terminal --window\n",
    )
    .unwrap();
    let app = parse_desktop(&env_file, "env-app").expect("запись разобрана");
    assert_eq!(app.exec_bin, "gnome-terminal");
}
