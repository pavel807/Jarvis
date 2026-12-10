//! Тесты разбора вывода hyprctl.

use super::windows::parse_hypr_clients;

#[test]
fn hypr_clients_json_parses() {
    let out = r#"[
        {"address":"0x55f31ab2e770","hidden":false,"mapped":true,"class":"foot","title":"paveldev@omarchy:~"},
        {"address":"0x55f31a529a40","hidden":true,"mapped":true,"class":"foot","title":"скрытое"},
        {"address":"0xabc","hidden":false,"mapped":false,"class":"x","title":"не смаппено"}
    ]"#;
    let windows = parse_hypr_clients(out);
    assert_eq!(
        windows.len(),
        1,
        "скрытые и не смаппенные окна — не наблюдение"
    );
    assert_eq!(windows[0].class, "foot");
    assert_eq!(windows[0].title, "paveldev@omarchy:~");
}

#[test]
fn hypr_clients_garbage_is_empty() {
    assert!(parse_hypr_clients("Invalid").is_empty());
    assert!(parse_hypr_clients("").is_empty());
}

#[test]
fn hypr_active_json_parses() {
    let out = r#"{"address":"0x55f31ab2e770","class":"jarvis-app","title":"J.A.R.V.I.S"}"#;
    let v: serde_json::Value = serde_json::from_str(out).unwrap();
    assert_eq!(v.get("class").unwrap().as_str(), Some("jarvis-app"));
}
