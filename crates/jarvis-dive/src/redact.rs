//! Scrub credentials from text before it is shown or logged.
//!
//! Ported from `freefall/redact.py`: replaces configured key values, proxy
//! passwords, known token shapes and URL credentials with `[redacted]`,
//! keeps status codes and plain messages useful, and can additionally scrub
//! long random-looking tokens with [`scrub_long_tokens`].

use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex, OnceLock};

use regex::Regex;

/// Replacement marker.
pub const MARK: &str = "[redacted]";

const REPL_BEARER: &str = "$1 [redacted]";
const REPL_PREFIX: &str = "$1[redacted]";

/// How much of a text `redact()` looks at; the rest is dropped.
pub const MAX_SCAN: usize = 64 * 1024;

/// Return the first `max_chars` characters of `text` as a borrowed slice.
fn cap_chars(text: &str, max_chars: usize) -> &str {
    match text.char_indices().nth(max_chars) {
        Some((idx, _)) => &text[..idx],
        None => text,
    }
}

const MIN_SECRET_LEN: usize = 8;

/// Key environment variables from `config.DEFAULT_KEY_ENVS`.
const DEFAULT_KEY_ENVS: &[&str] = &[
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "CLAUDE_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "OPENROUTER_API_KEY",
    "DEEPSEEK_API_KEY",
    "AI_GATEWAY_API_KEY",
    "OPENAI_COMPATIBLE_API_KEY",
    "DEEPGRAM_API_KEY",
    "TYPESAFE_API_KEY",
    "DASHSCOPE_API_KEY",
    "FREEFALL_DEXTER_KEY",
];

const SECRET_SUFFIXES: &[&str] = &["_API_KEY", "_KEY", "_TOKEN", "_SECRET"];

fn extra_envs() -> &'static Mutex<HashSet<String>> {
    static EXTRA: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    EXTRA.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Treat env var `name` as holding a secret from now on.
pub fn remember_env(name: &str) {
    if !name.is_empty() {
        extra_envs()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(name.to_string());
    }
}

fn ends_with_ignore_ascii_case(text: &str, suffix: &str) -> bool {
    text.len() >= suffix.len()
        && text
            .as_bytes()
            .get(text.len() - suffix.len()..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix.as_bytes()))
}

fn secret_env_names() -> Vec<String> {
    let mut names: HashSet<String> = DEFAULT_KEY_ENVS.iter().map(|s| s.to_string()).collect();
    names.extend(
        extra_envs()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned(),
    );
    for (k, _) in std::env::vars_os() {
        let Ok(k) = k.into_string() else {
            continue;
        };
        if SECRET_SUFFIXES
            .iter()
            .any(|s| ends_with_ignore_ascii_case(&k, s))
        {
            names.insert(k);
        }
    }
    names.into_iter().collect()
}

/// Values of every key env var that is set, longest first.
pub fn configured_secrets() -> Vec<String> {
    let mut values: HashSet<String> = HashSet::new();
    for name in secret_env_names() {
        if let Ok(v) = std::env::var(&name)
            && v.chars().count() >= MIN_SECRET_LEN
        {
            values.insert(v);
        }
    }
    let mut out: Vec<String> = values.into_iter().collect();
    out.sort_unstable_by_key(|v| Reverse(v.chars().count()));
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h = (bytes[i + 1] as char).to_digit(16);
            let l = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (h, l) {
                // h and l are nibbles (0..=15), so the sum is within u8.
                out.push(u8::try_from(h * 16 + l).unwrap_or(0));
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    match String::from_utf8(out) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

fn password_from_url(raw: &str) -> Option<String> {
    let prefixed;
    let with_scheme: &str = if raw.contains("://") {
        raw
    } else {
        prefixed = format!("//{raw}");
        &prefixed
    };
    let scheme_end = with_scheme.find("//")?;
    let authority = with_scheme.get(scheme_end + 2..)?;
    let authority = authority.split(['/', '?', '#']).next().unwrap_or("");
    let at = authority.rfind('@')?;
    let userinfo = &authority[..at];
    let (_, password) = userinfo.split_once(':')?;
    if password.is_empty() {
        None
    } else {
        Some(password.to_string())
    }
}

fn is_proxy_env_key(key: &str) -> bool {
    if key.eq_ignore_ascii_case("no_proxy") {
        return false;
    }
    key.len() >= 6 && ends_with_ignore_ascii_case(key, "_proxy")
}

/// Passwords in the proxies this process would use (`*_PROXY` env vars).
pub fn proxy_passwords() -> Vec<String> {
    let mut out: HashSet<String> = HashSet::new();
    for (k, v) in std::env::vars_os() {
        let (Ok(k), Ok(v)) = (k.into_string(), v.into_string()) else {
            continue;
        };
        if !is_proxy_env_key(&k) {
            continue;
        }
        if let Some(p) = password_from_url(&v) {
            if p.contains('%') {
                let decoded = percent_decode(&p);
                out.insert(p);
                out.insert(decoded);
            } else {
                out.insert(p);
            }
        }
    }
    let mut out: Vec<String> = out.into_iter().collect();
    out.sort_unstable_by_key(|v| Reverse(v.chars().count()));
    out
}

static AUTH_SCHEMES: &str = r"(?:Token|ApiKey|API-Key|OAuth|Digest|Negotiate|Hawk|Mutual|HOBA|MAC|HMAC|AWS4-HMAC-SHA256|SCRAM-SHA-[0-9]+)";

static RE_BEARER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(Bearer|Basic)\s+[A-Za-z0-9._~+/=\-]{6,}").expect("bearer regex")
});
static RE_AUTH_KNOWN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"(?i)(authorization"?\s*[:=]\s*"?){AUTH_SCHEMES}\s+[^\s"',;&}}]{{6,}}"#
    ))
    .expect("auth known regex")
});
static RE_AUTH_UNKNOWN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(authorization"?\s*[:=]\s*"?)([^\r\n"']+)"#).expect("auth unknown regex")
});
static RE_QUERY_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)([?&;](?:key|api[_-]?key|apikey|access[_-]?token|token|secret|sig|signature|x-amz-signature|x-amz-security-token|x-amz-credential|x-goog-signature|x-goog-credential)=)[^&\s"'<>]+"#,
    )
    .expect("query secret regex")
});
static RE_API_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)((?:x-goog-api-key|x-api-key|api[_-]?key|access[_-]?token|authorization)"?\s*[:=]\s*"?)([^\s"',;&}]{6,})"#,
    )
    .expect("api key regex")
});
static RE_SIGNATURE_SPECIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(\b(?:signature|accountkey|sharedaccesskey|sharedaccesssignature)"?\s*=\s*"?)[^\s"',;&}]{6,}"#,
    )
    .expect("signature regex")
});
static RE_SK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bsk-[A-Za-z0-9_\-]{8,}").expect("sk regex"));
static RE_SLACK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bxox[abposr]-[A-Za-z0-9\-]{8,}").expect("slack regex"));
static RE_VERCEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bvck_[A-Za-z0-9_\-]{16,}").expect("vercel regex"));
static RE_GOOGLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bAIza[0-9A-Za-z_\-]{30,}").expect("google regex"));
static RE_JWT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}").expect("jwt regex")
});

fn scrub_url_credentials(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut token = String::new();
    let flush = |token: &mut String, out: &mut String| {
        if token.is_empty() {
            return;
        }
        if let Some(start) = token.find("://")
            && let Some(at) = token.rfind('@')
            && at >= start + 3
        {
            out.push_str(&token[..start]);
            out.push_str("://");
            out.push_str(MARK);
            out.push_str(&token[at..]);
            token.clear();
            return;
        }
        out.push_str(token);
        token.clear();
    };
    for ch in text.chars() {
        if ch.is_whitespace() {
            flush(&mut token, &mut out);
            out.push(ch);
        } else {
            token.push(ch);
        }
    }
    flush(&mut token, &mut out);
    out
}

fn known_scheme_prefix(value: &str) -> bool {
    let v = value.trim_start();
    let bytes = v.as_bytes();
    for name in [
        "Bearer",
        "Basic",
        "Token",
        "ApiKey",
        "API-Key",
        "OAuth",
        "Digest",
        "Negotiate",
        "Hawk",
        "Mutual",
        "HOBA",
        "MAC",
        "HMAC",
        "AWS4-HMAC-SHA256",
    ] {
        let name_bytes = name.as_bytes();
        if bytes
            .get(..name_bytes.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(name_bytes))
        {
            let rest = v.get(name_bytes.len()..).unwrap_or("");
            if rest
                .chars()
                .next()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
            {
                return true;
            }
        }
    }
    if bytes
        .get(..10)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"SCRAM-SHA-"))
    {
        return v
            .get(10..)
            .and_then(|rest| rest.chars().next())
            .is_some_and(|c| c.is_ascii_digit());
    }
    false
}

fn replace_regex(text: &mut String, re: &Regex, rep: &str) {
    if re.is_match(text) {
        *text = re.replace_all(text, rep).into_owned();
    }
}

fn replace_regex_with<F>(text: &mut String, re: &Regex, mut rep: F)
where
    F: FnMut(&regex::Captures<'_>) -> String,
{
    if re.is_match(text) {
        *text = re
            .replace_all(text, |caps: &regex::Captures<'_>| rep(caps))
            .into_owned();
    }
}

/// Values of configured keys, proxy passwords and `extra`, sorted longest
/// first, from a single environment scan.
fn secret_values_sorted(extra: &[String]) -> Vec<(usize, String)> {
    let mut names: HashSet<String> = DEFAULT_KEY_ENVS.iter().map(|s| s.to_string()).collect();
    names.extend(
        extra_envs()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned(),
    );
    let mut values: HashSet<String> = HashSet::new();
    for (k, v) in std::env::vars_os() {
        let (Ok(k), Ok(v)) = (k.into_string(), v.into_string()) else {
            continue;
        };
        let secret_name = names.contains(&k)
            || SECRET_SUFFIXES
                .iter()
                .any(|s| ends_with_ignore_ascii_case(&k, s));
        if secret_name && v.chars().count() >= MIN_SECRET_LEN {
            values.insert(v.clone());
        }
        if is_proxy_env_key(&k)
            && let Some(p) = password_from_url(&v)
        {
            if p.chars().count() >= MIN_SECRET_LEN {
                values.insert(p.clone());
            }
            if p.contains('%') {
                let decoded = percent_decode(&p);
                if decoded.chars().count() >= MIN_SECRET_LEN {
                    values.insert(decoded);
                }
            }
        }
    }
    for v in extra {
        if v.chars().count() >= MIN_SECRET_LEN {
            values.insert(v.clone());
        }
    }
    let mut keyed: Vec<(usize, String)> =
        values.into_iter().map(|v| (v.chars().count(), v)).collect();
    keyed.sort_unstable_by_key(|(n, _)| std::cmp::Reverse(*n));
    keyed
}

/// `text` with configured key values, proxy passwords, `extra` values, URL
/// credentials and common token shapes scrubbed.
pub fn redact(text: &str, extra: &[String]) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut text: String = cap_chars(text, MAX_SCAN).to_string();
    for (_, value) in secret_values_sorted(extra) {
        if text.contains(&value) {
            text = text.replace(&value, MARK);
        }
    }
    if text.contains("://") {
        text = scrub_url_credentials(&text);
    }
    replace_regex(&mut text, &RE_BEARER, REPL_BEARER);
    replace_regex(&mut text, &RE_AUTH_KNOWN, REPL_PREFIX);
    replace_regex_with(&mut text, &RE_AUTH_UNKNOWN, |caps| {
        let prefix = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let value = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let full = caps.get(0).map(|m| m.as_str()).unwrap_or("");
        if known_scheme_prefix(value) {
            full.to_string()
        } else {
            format!("{prefix}{MARK}")
        }
    });
    replace_regex(&mut text, &RE_QUERY_SECRET, REPL_PREFIX);
    replace_regex_with(&mut text, &RE_API_KEY, |caps| {
        let prefix = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let value = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if known_scheme_prefix(value) {
            caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string()
        } else {
            format!("{prefix}{MARK}")
        }
    });
    replace_regex(&mut text, &RE_SIGNATURE_SPECIAL, REPL_PREFIX);
    replace_regex(&mut text, &RE_SK, MARK);
    replace_regex(&mut text, &RE_SLACK, MARK);
    replace_regex(&mut text, &RE_VERCEL, MARK);
    replace_regex(&mut text, &RE_GOOGLE, MARK);
    replace_regex(&mut text, &RE_JWT, MARK);
    text
}

/// Redact with no extra values.
pub fn redact_text(text: &str) -> String {
    redact(text, &[])
}

fn is_keyish(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '*' | '+' | '/' | '=')
}

fn looks_random(piece: &str) -> bool {
    let mut len = 0usize;
    let mut digits = 0usize;
    let mut letters = 0usize;
    let mut distinct: HashSet<char> = HashSet::new();
    for c in piece.chars() {
        len += 1;
        if c.is_ascii_digit() {
            digits += 1;
        }
        if c.is_alphabetic() {
            letters += 1;
        }
        distinct.insert(c);
    }
    len >= 16 && digits >= 2 && letters >= 2 && distinct.len() >= 10
}

fn looks_base64(run: &str) -> bool {
    let mut compact = String::with_capacity(run.len());
    let mut switches = 0usize;
    let mut prev: Option<u8> = None;
    for c in run.chars().filter(|c| c.is_ascii_alphanumeric()) {
        let kind = if c.is_ascii_digit() {
            b'd'
        } else if c.is_ascii_uppercase() {
            b'u'
        } else {
            b'l'
        };
        if let Some(p) = prev
            && p != kind
        {
            switches += 1;
        }
        prev = Some(kind);
        compact.push(c);
    }
    if compact.len() < 20 {
        return false;
    }
    if !looks_random(&compact) {
        return false;
    }
    // switches / len >= 0.3, without float casts
    switches * 10 >= compact.len() * 3
}

static RE_SUPPORT_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:req_|gen-)[A-Za-z0-9]").expect("support id regex"));
static RE_ID_LABEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\b(?:request[\s_-]?id|cf[\s_-]?ray|trace[\s_-]?id|trace|correlation[\s_-]?id)["']?\s*(?:[:=]|is)?\s*["'`(]?\s*$"#,
    )
    .expect("id label regex")
});

fn last_chars(text: &str, n: usize) -> &str {
    if n == 0 {
        return "";
    }
    for (count, (idx, _)) in text.char_indices().rev().enumerate() {
        if count + 1 == n {
            return &text[idx..];
        }
    }
    text
}

fn scrub_keyish<'a>(run: &'a str, before: &str) -> &'a str {
    if RE_SUPPORT_ID.is_match(run) {
        return run;
    }
    let before = last_chars(before, 40);
    if RE_ID_LABEL.is_match(before) {
        return run;
    }
    if run.contains("****") && run.chars().any(|c| c.is_ascii_alphanumeric()) {
        return MARK;
    }
    if run.split(['-', '_', '*', '+', '/', '=']).any(looks_random) {
        return MARK;
    }
    if run.chars().any(|c| matches!(c, '+' | '/' | '=')) && looks_base64(run) {
        return MARK;
    }
    run
}

fn flush_keyish(capped: &str, start: usize, end: usize, out: &mut String) {
    let run = &capped[start..end];
    // Only ASCII characters are keyish, so byte length equals char count.
    if run.len() >= 12 {
        let before = &capped[..start];
        out.push_str(scrub_keyish(run, before));
    } else {
        out.push_str(run);
    }
}

/// `text` with key-like tokens of no known shape scrubbed: a run of letters,
/// digits, `-` and `_` holding a long random-looking piece, a base64 secret,
/// or a key with a `****` mask. Request and trace ids are kept.
pub fn scrub_long_tokens(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let capped = cap_chars(text, MAX_SCAN);
    let mut out = String::with_capacity(capped.len());
    let mut run_start: Option<usize> = None;
    for (i, c) in capped.char_indices() {
        if is_keyish(c) {
            if run_start.is_none() {
                run_start = Some(i);
            }
            continue;
        }
        if let Some(start) = run_start.take() {
            flush_keyish(capped, start, i, &mut out);
        }
        out.push(c);
    }
    if let Some(start) = run_start {
        flush_keyish(capped, start, capped.len(), &mut out);
    }
    out
}

/// `redact`, then `scrub_long_tokens`: for a provider's error message.
pub fn redact_provider_text(text: &str, extra: &[String]) -> String {
    scrub_long_tokens(&redact(text, extra))
}

// ---------------------------------------------------------------- URL origin

static RE_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\b[A-Za-z][A-Za-z0-9+.\-]*://[^\s'"<>]+"#).expect("url regex"));

fn url_end(url: &str) -> usize {
    let bytes = url.as_bytes();
    let mut end = url.len();
    let scheme_end = url.find("://").map(|i| i + 3).unwrap_or(0);
    let host_end = [url.find('/'), url.find('?'), url.find('#')]
        .into_iter()
        .flatten()
        .filter(|j| *j >= scheme_end)
        .min()
        .unwrap_or(end);
    let paren = [url.find('('), url.find(')')]
        .into_iter()
        .flatten()
        .filter(|j| *j >= scheme_end && *j < host_end)
        .min();
    if let Some(p) = paren {
        end = p;
    }
    let mut open_at: Vec<usize> = Vec::new();
    let mut break_at: Option<usize> = None;
    for (i, ch) in url[..end].char_indices() {
        if ch == '(' {
            open_at.push(i);
        } else if ch == ')' {
            if open_at.is_empty() {
                break_at = Some(i);
                break;
            }
            open_at.pop();
        }
    }
    if let Some(b) = break_at {
        end = b;
    }
    if let Some(&first_open) = open_at.first()
        && first_open < end
    {
        end = first_open;
    }
    while end > 0 && matches!(bytes[end - 1], b'.' | b',' | b';' | b':' | b'!' | b'?') {
        end -= 1;
    }
    end
}

fn url_origin_match(whole: &str) -> String {
    // Trim leading word boundary chars? Regex match starts at scheme letter.
    let end = url_end(whole);
    let mut url = &whole[..end];
    let tail = &whole[end..];
    let tail_out = if tail.contains("://") {
        RE_URL
            .replace_all(tail, |caps: &regex::Captures| url_origin_match(&caps[0]))
            .into_owned()
    } else {
        tail.to_string()
    };
    let scheme_end = url.find("://").map(|i| i + 3).unwrap_or(0);
    if let Some(at) = url.rfind('@')
        && at > scheme_end
    {
        url = &url[at + 1..];
    }
    // Parse scheme://host[:port][/path][?query][#fragment]
    let scheme = &url[..scheme_end.saturating_sub(3)];
    let rest = &url[scheme_end.min(url.len())..];
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    // IPv6 [::1]:port support
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        match stripped.find(']') {
            Some(i) => {
                // Include both brackets in the host: `[::1]`.
                let host = authority.get(..i + 2).unwrap_or("");
                let p = authority
                    .get(i + 2..)
                    .and_then(|rest| rest.strip_prefix(':'));
                (host, p)
            }
            None => ("", None),
        }
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h, Some(p))
    } else {
        (authority, None)
    };
    if host.is_empty() {
        return format!("[url]{tail_out}");
    }
    let port_s = port
        .filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        .map(|p| format!(":{p}"))
        .unwrap_or_default();
    let path_s = if path.is_empty() {
        ""
    } else {
        let no_slash = path.trim_matches('/');
        let has_query_frag = path.contains('?') || path.contains('#');
        if !no_slash.is_empty() || has_query_frag {
            "/…"
        } else {
            ""
        }
    };
    format!("{scheme}://{host}{port_s}{path_s}{tail_out}")
}

/// One line that names what went wrong, safe to show and log: keys, proxy
/// passwords and token shapes are scrubbed, every URL is cut to scheme and
/// host, line breaks become spaces, and the result is capped to `limit`.
pub fn error_text_limited(err: &str, limit: usize) -> String {
    let redacted = redact(err, &[]);
    let text = RE_URL
        .replace_all(&redacted, |caps: &regex::Captures| {
            url_origin_match(&caps[0])
        })
        .into_owned();
    let mut one_line = String::with_capacity(text.len());
    let mut first = true;
    for word in text.split_whitespace() {
        if !first {
            one_line.push(' ');
        }
        one_line.push_str(word);
        first = false;
    }
    one_line.chars().take(limit).collect()
}

/// Backwards-compatible error scrubber (300-character cap).
pub fn error_text(err: &str) -> String {
    error_text_limited(err, 300)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_token_shapes() {
        let s =
            "failed: Bearer abcdef1234567890 key=sk-or-v1-abcdefgh12345678 slack xoxb-1234567890";
        let r = redact_text(s);
        assert!(!r.contains("abcdef1234567890"), "{r}");
        assert!(!r.contains("sk-or-v1"), "{r}");
        assert!(!r.contains("xoxb-"), "{r}");
        assert!(r.contains("failed:"), "{r}");
    }

    #[test]
    fn redacts_url_credentials_and_query() {
        let s = "proxy http://user:secretpass@host:8080/v1?key=abcd123456&x=1";
        let r = redact_text(s);
        assert!(!r.contains("secretpass"), "{r}");
        assert!(r.contains("host:8080"), "{r}");
        assert!(!r.contains("abcd123456"), "{r}");
    }

    #[test]
    fn redacts_extra_values_longest_first() {
        let short = "abcdefgh12345678";
        let long = "abcdefgh12345678-TAIL";
        let s = format!("token {long} leaked");
        let r = redact(&s, &[short.to_string(), long.to_string()]);
        assert!(!r.contains("TAIL"), "{r}");
        assert!(!r.contains("abcdefgh"), "{r}");
    }

    #[test]
    fn scrub_long_tokens_keeps_ids_and_words() {
        let uuid = "123e4567-e89b-12d3-a456-426614174000";
        let req = "req_AbCdEfGhIjKlMnOpQrSt";
        let random = "aB3dE5fG7hI9jK1mN2oP";
        let s = format!("id {uuid} {req} token {random}");
        let r = scrub_long_tokens(&s);
        assert!(r.contains(uuid), "{r}");
        assert!(r.contains(req), "{r}");
        assert!(!r.contains(random), "{r}");
        assert!(r.contains(MARK), "{r}");
    }

    #[test]
    fn scrub_long_tokens_keeps_trace_id_value() {
        let s = "cf-ray: 8f1a2b3c4d5e6f70-CDG";
        let r = scrub_long_tokens(s);
        assert!(r.contains("8f1a2b3c4d5e6f70-CDG"), "{r}");
    }

    #[test]
    fn error_text_cuts_url_to_origin() {
        let s = "error calling https://api.example.com/v1/chat?key=sk-1234567890abcdef (see https://other.test/x)";
        let r = error_text(s);
        assert!(!r.contains("/v1/chat"), "{r}");
        assert!(r.contains("https://api.example.com/…"), "{r}");
        assert!(r.contains("https://other.test/…"), "{r}");
    }
}
