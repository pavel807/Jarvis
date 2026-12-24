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
pub fn ask(
    port: u16,
    model: &str,
    system: &str,
    context: &str,
    image: String,
) -> Result<String, String> {
    let client = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(2)))
        .timeout_global(Some(Duration::from_secs(32)))
        .build()
        .new_agent();
    let body = serde_json::json!({"model":model,"temperature":0.0,"stream":false,"max_tokens":128,
 "messages":[{"role":"system","content":system},{"role":"user","content":[{"type":"text","text":context},{"type":"image_url","image_url":{"url":format!("data:image/png;base64,{image}")}}]}]});
    let mut response=client.post(format!("http://127.0.0.1:{port}/v1/chat/completions")).header("Content-Type","application/json").send(body.to_string().as_bytes())
 .map_err(|_|format!("Нет ответа локальной модели на порту {port}. Проверьте поддержку изображений и имя модели."))?;
    if response.status().as_u16() != 200 {
        return Err("Сервер отклонил запрос.".into());
    }
    let raw = response
        .body_mut()
        .with_config()
        .limit(65536)
        .read_to_string()
        .map_err(|_| "Некорректный ответ модели.")?;
    let json: serde_json::Value =
        serde_json::from_str(&raw).map_err(|_| "Сервер вернул не JSON.")?;
    json.pointer("/choices/0/message/content")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .ok_or("Пустой ответ модели.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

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
