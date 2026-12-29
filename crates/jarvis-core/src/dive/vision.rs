//! Optional, explicit localhost-only multimodal planner. No env proxy,
//! cookies, API credentials, cloud fallback or HTTP redirects.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::time::Duration;
pub fn encode(data: &[u8], w: u32, h: u32) -> Result<String, String> {
    if w == 0 || h == 0 || w > 1440 || h > 1440 || data.len() != (3 * w * h) as usize {
        return Err("Некорректный кадр.".into());
    }
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, w, h);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(data).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
    }
    Ok(STANDARD.encode(bytes))
}
fn client() -> &'static ureq::Agent {
    static CLIENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(2)))
            .timeout_global(Some(Duration::from_secs(112)))
            .build()
            .new_agent()
    })
}

// This never probes other hosts. The user chooses when to list models.
pub fn models(port: u16) -> Result<Vec<String>, String> {
    use std::io::Read;
    if port < 1024 {
        return Err("Проверьте порт локальной модели.".into());
    }
    let resp = client()
        .get(format!("http://127.0.0.1:{port}/v1/models"))
        .config()
        .timeout_global(Some(Duration::from_secs(3)))
        .build()
        .call()
        .map_err(|_| format!("Не удалось получить список моделей на порту {port}."))?;
    if resp.status().as_u16() != 200 {
        return Err("Сервер не вернул список моделей.".into());
    }
    let json: serde_json::Value =
        serde_json::from_reader(resp.into_body().into_reader().take(524288))
            .map_err(|_| "Неверный формат списка моделей.")?;
    let mut list = Vec::new();
    if let Some(data) = json["data"].as_array() {
        for value in data {
            if let Some(id) = value["id"].as_str() {
                let id = id.trim();
                if !id.is_empty()
                    && id.len() <= 180
                    && !id.contains("://")
                    && !id.chars().any(char::is_control)
                {
                    list.push(format!("{port}/{id}"));
                }
            }
        }
    }
    list.sort();
    list.dedup();
    list.truncate(80);
    if list.is_empty() {
        return Err(format!(
            "На порту {port} нет моделей. Загрузите модель с поддержкой изображений."
        ));
    }
    Ok(list)
}

pub fn chat(
    port: u16,
    model: &str,
    system: &str,
    context: &str,
    image: String,
) -> Result<String, String> {
    request(port, model, system, context, image, false)
}
pub fn ask(
    port: u16,
    model: &str,
    system: &str,
    context: &str,
    image: String,
) -> Result<String, String> {
    request(port, model, system, context, image, true)
}
fn request(
    port: u16,
    model: &str,
    system: &str,
    context: &str,
    image: String,
    planner: bool,
) -> Result<String, String> {
    let client = client();
    let body = serde_json::json!({"model":model,"temperature":0.0,"stream":planner,"max_tokens":if planner {512} else {1024},
 "messages":[{"role":"system","content":system},{"role":"user","content":[{"type":"text","text":context},{"type":"image_url","image_url":{"url":format!("data:image/png;base64,{image}")}}]}]});
    let response=client.post(format!("http://127.0.0.1:{port}/v1/chat/completions")).config().http_status_as_error(false).build().header("Content-Type","application/json").send(body.to_string().as_bytes())
 .map_err(|_|format!("Нет ответа локальной модели на порту {port}. Проверьте поддержку изображений и имя модели."))?;
    if response.status().as_u16() != 200 {
        let problem = match response.status().as_u16() {
            400 | 415 | 422 => {
                "Проверьте поддержку изображений у выбранной модели и размер контекста."
            }
            404 => "Проверьте имя модели и наличие /v1/chat/completions.",
            401 | 403 => "Сервер требует авторизацию. В Dive нужен локальный сервер без ключа.",
            429 | 503 => "Локальная модель занята или ещё загружается.",
            _ => "Проверьте состояние локального сервера.",
        };
        return Err(format!(
            "Порт {port} · HTTP {}. {problem}",
            response.status().as_u16()
        ));
    }
    use std::io::{BufReader, Read};
    let body = BufReader::new(response.into_body().into_reader().take(262145));
    if planner {
        decode_stream(body)
    } else {
        decode_chat(body)
    }
}

// Dialogues can span multiple lines. Never feed their output to the planner.
pub(super) fn decode_chat(body: impl std::io::Read) -> Result<String, String> {
    let json:serde_json::Value=serde_json::from_reader(body).map_err(|_|"Модель зрения не вернула полный ответ. Проверьте совместимость с /v1/chat/completions.")?;
    if json
        .pointer("/choices/0/message/tool_calls")
        .is_some_and(|x| !x.is_null() && !x.as_array().is_some_and(Vec::is_empty))
    {
        return Err("Модель предложила действие вместо описания окна.".into());
    }
    let answer = decode_answer(&json)?;
    if answer.trim().is_empty() {
        return Err(
            "Нет описания окна. Проверьте поддержку изображений у выбранной модели.".into(),
        );
    }
    Ok(answer)
}

// A newline is content, not a commit: the next delta may contain a second action.
fn decode_stream(reader: impl std::io::BufRead) -> Result<String, String> {
    use crate::llm::final_answer;
    let mut text = String::new();
    let mut json = String::new();
    let mut saw_event = false;
    let err = "Неполная команда модели. Действие отменено.";
    let finish = |s: &str| -> Result<String, String> {
        let out = final_answer::visible(s).map_err(str::to_owned)?;
        if out.is_empty() || out.len() > 900 || out.contains(['\n', '\r', '\0']) {
            return Err(err.into());
        }
        Ok(out)
    };
    use std::io::BufRead;
    // Bound reads before allocating lines, including a stream with no newline.
    let mut limited = reader.take(262_145);
    let mut line = String::new();
    loop {
        line.clear();
        if limited.read_line(&mut line).map_err(|_| err)? == 0 {
            break;
        }
        if limited.limit() == 0 {
            return Err(err.into());
        }
        let line = line.trim();
        if line.is_empty()
            || line.starts_with(':')
            || line.starts_with("event:")
            || line.starts_with("id:")
        {
            continue;
        }
        if !json.is_empty() || line.starts_with('{') {
            if saw_event {
                return Err(err.into());
            }
            json.push_str(line);
            continue;
        }
        saw_event = true;
        let raw = line.strip_prefix("data:").ok_or(err)?.trim();
        if raw == "[DONE]" {
            return finish(&text);
        }
        let packet: serde_json::Value = serde_json::from_str(raw).map_err(|_| err)?;
        if packet.get("error").is_some_and(|v| !v.is_null()) {
            return Err(err.into());
        }
        let choices = packet
            .get("choices")
            .and_then(|v| v.as_array())
            .ok_or(err)?;
        if choices.is_empty() {
            continue;
        }
        let [c] = choices.as_slice() else {
            return Err(err.into());
        };
        if c.get("index").is_some_and(|v| v.as_u64() != Some(0)) || has_tool_call(c) {
            return Err(err.into());
        }
        if let Some(message) = c.get("message") {
            let full = message.get("content").and_then(|v| v.as_str()).ok_or(err)?;
            full.clone_into(&mut text);
        } else if let Some(part) = c.pointer("/delta/content").and_then(|v| v.as_str()) {
            text.push_str(part);
        }
        if text.len() > 16384 {
            return Err(err.into());
        }
        if let Some(reason) = c.get("finish_reason").filter(|v| !v.is_null()) {
            final_answer::check_end(reason.as_str(), false)?;
            return finish(&text);
        }
    }
    if !json.is_empty() {
        let packet: serde_json::Value = serde_json::from_str(&json).map_err(|_| err)?;
        return finish(&decode_answer(&packet)?);
    }
    Err(err.into())
}

fn has_tool_call(choice: &serde_json::Value) -> bool {
    [
        "/message/tool_calls",
        "/delta/tool_calls",
        "/message/function_call",
        "/delta/function_call",
    ]
    .iter()
    .any(|key| choice.pointer(key).is_some_and(|v| !v.is_null()))
}

fn decode_answer(json: &serde_json::Value) -> Result<String, String> {
    let Some([choice]) = json
        .get("choices")
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
    else {
        return Err("Ожидался один ответ модели зрения.".into());
    };
    if has_tool_call(choice) {
        return Err("Модель предложила неподдерживаемый вызов инструмента.".into());
    }
    use crate::llm::final_answer;
    if json.get("error").is_some_and(|v| !v.is_null()) {
        return Err("Ошибка модели зрения.".into());
    }
    // A non-streaming response can omit finish_reason. A present null
    // reason means that the generation is still in progress.
    let reason = json.pointer("/choices/0/finish_reason");
    final_answer::check_end(reason.and_then(|v| v.as_str()), reason.is_none())?;
    let raw = json
        .pointer("/choices/0/message/content")
        .and_then(|v| v.as_str())
        .ok_or("Пустой ответ модели.")?;
    final_answer::visible(raw).map_err(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    #[test]
    fn ignore_thoughts_and_reject_truncated_actions() {
        let mut msg = serde_json::json!({"choices":[{"finish_reason":"stop","message":{"content":"<think>press 1</think>press 2"}}]});
        assert_eq!(decode_answer(&msg).unwrap(), "press 2");
        for value in [serde_json::json!("length"), serde_json::Value::Null] {
            msg["choices"][0]["finish_reason"] = value;
            assert!(decode_answer(&msg).is_err());
        }
    }
    #[test]
    fn wrong_dimensions_never_encode() {
        assert!(encode(&[], 1, 1).is_err());
        assert!(encode(&[0; 3], 999999, 0).is_err())
    }
    #[test]
    fn actual_png_from_rgb() {
        let s = encode(&[255, 0, 0, 40, 120, 250], 2, 1).unwrap();
        let bytes = STANDARD.decode(s).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&bytes[16..24], &[0, 0, 0, 2, 0, 0, 0, 1])
    }
    #[test]
    fn local_multimodal_roundtrip() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let fixture = std::thread::spawn(move || {
            let (mut client, _) = server.accept().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&client);
            let mut path = String::new();
            reader.read_line(&mut path).unwrap();
            assert!(path.starts_with("POST /v1/chat/completions "));
            let mut len = 0;
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line.trim().is_empty() {
                    break;
                }
                if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                    len = size.trim().parse::<usize>().unwrap()
                }
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            let msg: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(msg["model"], "local-model");
            assert_eq!(msg["stream"], true);
            assert_eq!(msg["messages"][1]["content"][0]["text"], "test observation");
            assert!(
                msg["messages"][1]["content"][1]["image_url"]["url"]
                    .as_str()
                    .unwrap()
                    .starts_with("data:image/png;base64,iVBOR")
            );
            let response = r#"{"choices":[{"message":{"content":"press 2"}}]}"#;
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",response.len(),response).unwrap();
        });
        let result = ask(
            port,
            "local-model",
            "one action",
            "test observation",
            encode(&[0, 0, 1], 1, 1).unwrap(),
        )
        .unwrap();
        assert_eq!(result, "press 2");
        fixture.join().unwrap()
    }
}

#[test]
fn streamed_lines_are_atomic() {
    let delta = |t: &str| {
        format!(
            "data: {}\n\n",
            serde_json::json!({"choices":[{"delta":{"content":t}}]})
        )
    };
    let frame = delta("pre") + &delta("ss 3\n") + &delta("press 2\n");
    assert!(decode_stream(frame.as_bytes()).is_err());
    assert!(decode_stream((frame + "data: [DONE]\n").as_bytes()).is_err());
    let draft = delta("press 3\n");
    assert!(decode_stream(draft.as_bytes()).is_err());
    for end in [
        r#"{"finish_reason":"length"}"#,
        r#"{"message":{"content":null},"finish_reason":"stop"}"#,
        r#"{"message":{"content":"press 2","tool_calls":[]},"finish_reason":"stop"}"#,
    ] {
        let bad = format!("{draft}data: {{\"choices\":[{end}]}}\n");
        assert!(decode_stream(bad.as_bytes()).is_err());
    }
    assert_eq!(
        decode_stream((draft + "data: [DONE]\n").as_bytes()).unwrap(),
        "press 3"
    );
    assert!(decode_stream(delta("press 3").as_bytes()).is_err());
    assert!(decode_stream(delta("press 1\npress 2\n").as_bytes()).is_err());
    let thoughts = delta("<think>press 1\n") + &delta("</think>press 4\n") + "data: [DONE]\n";
    assert_eq!(decode_stream(thoughts.as_bytes()).unwrap(), "press 4");
    let r = delta("press 1") + "data: {\"choices\":[{\"finish_reason\":\"length\"}]}\n";
    assert!(decode_stream(r.as_bytes()).is_err());
    let snapshot = "data: {\"choices\":[{\"message\":{\"content\":\"press 1\\n\"}}]}\n";
    assert!(decode_stream(snapshot.as_bytes()).is_err());
    let changed = snapshot.to_owned()
        + "data: {\"choices\":[{\"message\":{\"content\":\"press 3\"},\"finish_reason\":\"stop\"}]}\n";
    assert_eq!(decode_stream(changed.as_bytes()).unwrap(), "press 3");
}

#[test]
fn screen_dialog_waits_for_complete_multiline_text() {
    let reply = serde_json::json!({"choices":[{"finish_reason":"stop","message":{"content":"<think>draft</think>Слева кнопка.\nСправа поиск."}}]});
    let text = decode_chat(reply.to_string().as_bytes()).unwrap();
    assert!(text.contains("Справа поиск.") && !text.contains("draft"));
    let bad = serde_json::json!({"choices":[{"finish_reason":"length","message":{"content":"Не готово"}}]});
    assert!(decode_chat(bad.to_string().as_bytes()).is_err());
}

#[test]
fn discovery_and_image_dialog_stay_on_loopback() {
    use std::io::{BufRead, BufReader, Read, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let worker = std::thread::spawn(move || {
        for call in 0..3 {
            let (mut stream, _) = server.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut path = String::new();
            reader.read_line(&mut path).unwrap();
            assert!(path.starts_with(if call == 0 {
                "GET /v1/models "
            } else {
                "POST /v1/chat/completions "
            }));
            let mut length = 0;
            loop {
                let mut header = String::new();
                assert_ne!(reader.read_line(&mut header).unwrap(), 0);
                if header.trim().is_empty() {
                    break;
                }
                if let Some(size) = header.to_lowercase().strip_prefix("content-length:") {
                    length = size.trim().parse::<usize>().unwrap();
                }
            }
            if call > 0 {
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["stream"], false);
                assert!(
                    body["messages"][1]["content"][1]["image_url"]["url"]
                        .as_str()
                        .unwrap()
                        .starts_with("data:image/png;base64,")
                );
            }
            let (status, response) = match call {
                0 => (
                    "200 OK",
                    r#"{"data":[{"id":"local/vlm"},{"id":"local/vlm"},{"id":"https://other.invalid"},{"id":""}]}"#,
                ),
                1 => (
                    "200 OK",
                    r#"{"choices":[{"finish_reason":"stop","message":{"content":"<think>draft</think>Слева кнопка.\nСправа поиск."}}]}"#,
                ),
                _ => ("422 Unprocessable Entity", "{}"),
            };
            write!(stream,"HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{response}",response.len()).unwrap();
        }
    });
    assert_eq!(models(port).unwrap(), vec![format!("{port}/local/vlm")]);
    let query = || {
        chat(
            port,
            "local/vlm",
            "test",
            "window",
            encode(&[10, 20, 30], 1, 1).unwrap(),
        )
    };
    assert_eq!(query().unwrap(), "Слева кнопка.\nСправа поиск.");
    assert!(query().unwrap_err().contains("422"));
    worker.join().unwrap()
}
