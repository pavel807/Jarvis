//! Safety gate: evaluates each command before it is sent.
//!
//! Two tiers, mirroring `freefall/safety/gate.py`:
//! 1. Rules: denied verbs never run; mutating verbs need a risk check.
//! 2. Risk: the decider (local model, then offline heuristic) scores the
//!    action; a score at or above the threshold asks for confirmation.
//!    A broken decider (no usable score) fails closed and asks.

use crate::commands::{element_dialog, element_named, element_names_all};
use crate::decide::local::{normalize, readings, risky};
use crate::decide::{Decider, LocalDecider, answer_named, normalized_score, risk};
use crate::types::{Command, Frame};
use crate::ui::elements::is_format_char;
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Instant;

/// Gate verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Deny,
    Ask,
}

impl Verdict {
    pub fn as_str(&self) -> &'static str {
        match self {
            Verdict::Allow => "allow",
            Verdict::Deny => "deny",
            Verdict::Ask => "confirm",
        }
    }
}

/// Reason for denial.
pub const AX_FOCUS_FAILED: &str = "ax_focus_failed";

/// Chord modifiers.
pub const CHORD_MODIFIERS: &[&str] = &["cmd", "control", "option", "shift"];

/// Focus keys.
pub const FOCUS_KEYS: &[&str] = &["space", "return"];

/// Modifier keys.
pub const MODIFIER_KEYS: &[&str] = &["cmd", "control", "option", "shift", "fn", "globe"];

/// Verbs that mutate state and require confirmation.
pub const MUTATING_VERBS: &[&str] = &[
    "type", "press", "click", "double", "drag", "scroll", "hold", "release", "open", "el_press",
    "el_type", "el_focus",
];

/// Verbs that are always denied (destructive).
pub const DENIED_VERBS: &[&str] = &["rm", "format", "shutdown", "reboot", "halt"];

/// Default risk threshold (a score at or above this asks).
pub const DEFAULT_THRESHOLD: f64 = 0.6;

/// Default score levels (0..=4).
pub const DEFAULT_LEVELS: i32 = 5;

/// Fast-path input roles: ordinary named text fields.
pub const FAST_INPUT_ROLES: &[&str] = &["AXTextField", "AXSearchField"];
/// Element commands eligible for the fast path.
pub const FAST_VERBS: &[&str] = &["el_press", "el_type"];

const SENSITIVE_LATIN: &str = concat!(
    "pass|pwd|kennw|wachtw|hasł|hasl|contrase|senha|mot de passe|mdp|parola|",
    "user|benutzer|utilisateur|usuari|utilizador|utente|gebruiker|użytkown|uzytkown|nutzer|",
    "login|log in|logon|sign in|signin|anmeld|einlogg|identifiant|connexion|inloggen|accedi|",
    "mail|courriel|correo|account|konto|compte|cuenta|conta|conto|rekening|",
    "card|karte|karten|carte|tarjeta|cartão|cartao|carta|kaart|karta|karty|",
    "cvv|cvc|csc|cvn|cid|cryptogramme|prüfziffer|pruefziffer|iban|swift|routing|sort code|bank|",
    "code|codice|código|codigo|kod|otp|one-time|one time|einmal|",
    "verif|bestätig|bestatig|vérif|weryfik|controll|",
    "secur|sécur|segur|sicher|sicur|beveilig|bezpiecz|",
    "token|secret|geheim|segredo|secreto|private|privat|privé|privad|",
    "seed|recover|recuper|récupér|wiederherst|herstel|odzysk|ripristin|phrase|mnemonic|wallet|",
    "expir|ablauf|gültig|gultig|verval|vencim|caducid|validade|scadenz|ważno|wazno|",
    "valid thru|valid until|mm/yy|mm / yy|mm/aa|mm/jj|",
    "holder|inhaber|titulaire|titular|titolare|kaarthouder|posiadacz|",
    "digit|ziffer|chiffre|dígito|digito|cifra|cijfer|cyfr|",
    "phone|telefon|téléphone|teléfono|telefone|telefoon|mobil|handy|cell|",
    "address|adress|adresse|direcci|endereç|endereco|indirizz|adres|",
    "birth|geburt|naissance|nacimiento|nascimento|urodz|",
    "passport|passeport|pasaporte|reisepass|paszport|",
    "social security|ssn|steuer|fiscal|tax|nif|cpf|dni|pesel|",
    "number|nummer|numéro|número|numero|numer|",
    "credit|crédit|crédito|kredit|debit|débit|billing|payment|zahlung|paiement|pago|pagamento|pagament|płatn|platn|",
    "auth|2fa|mfa|two-factor|two factor|",
    "clave|sifre|şifre|sandi|losenord|lösenord|salasana|heslo|jelsz|mat khau|mật khẩu|",
    "kart|kartu|thẻ|blz|maiden|answer|respuesta|antwort|reponse|réponse"
);

const SENSITIVE_OTHER: &str = concat!(
    "карт|код|пароль|парол|пин|пошт|пользоват|логин|учетн|учётн|почт|счет|счёт|банк|телефон|адрес|номер|",
    "подтвержд|провер|безопасн|срок|действ|держател|владел|восстанов|фраз|секрет|ключ|оплат|платеж|платёж|",
    "بطاق|رمز|كود|كلمة المرور|كلمة السر|مستخدم|حساب|بريد|هاتف|جوال|عنوان|رقم|تحقق|أمان|امان|انتهاء|",
    "صلاحية|حامل|سري|استرداد|استعادة|عبارة|مفتاح|دفع|",
    "कार्ड|कोड|पासवर्ड|उपयोगकर्ता|यूज़र|यूजर|पिन|खाता|ईमेल|फ़ोन|फोन|मोबाइल|पता|नंबर|संख्या|सत्यापन|",
    "सुरक्षा|समाप्ति|धारक|ओटीपी|पुनर्प्राप्ति|वाक्यांश|",
    "卡|码|碼|密|用户|用戶|帐|账|帳|户|戶|邮|郵|电话|電話|手机|手機|地址|号|號|验证|驗證|安全|",
    "有效期|持卡|助记|助記|恢复|恢復|私钥|私鑰|支付|",
    "カード|コード|パスワード|ユーザ|暗証|口座|メール|携帯|住所|番号|認証|確認|セキュリティ|有効期限|",
    "名義|秘密|復元|リカバリ|シード|フレーズ|",
    "카드|코드|비밀번호|암호|사용자|아이디|계좌|이메일|메일|전화|휴대|주소|번호|인증|확인|보안|유효|만료|",
    "소유자|명의|복구|시드|문구|비밀"
);

static RE_SENSITIVE_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"{SENSITIVE_LATIN}|{SENSITIVE_OTHER}|\b(pin|key|keys|id|ids|dob|otp)\b"
    ))
    .expect("SENSITIVE_FIELD")
});

/// True when `text` names a credential, payment, identity or recovery field.
pub fn sensitive_field(text: &str) -> bool {
    RE_SENSITIVE_FIELD.is_match(text)
}

fn known_script(c: char) -> Option<&'static str> {
    let u = u32::from(c);
    if c.is_ascii_alphabetic()
        || (0x00C0..=0x024F).contains(&u)
        || (0x1E00..=0x1EFF).contains(&u)
        || (0x2C60..=0x2C7F).contains(&u)
        || (0xA720..=0xA7FF).contains(&u)
    {
        Some("LATIN")
    } else if (0x0400..=0x052F).contains(&u)
        || (0x2DE0..=0x2DFF).contains(&u)
        || (0xA640..=0xA69F).contains(&u)
    {
        Some("CYRILLIC")
    } else if (0x0600..=0x06FF).contains(&u)
        || (0x0750..=0x077F).contains(&u)
        || (0x08A0..=0x08FF).contains(&u)
        || (0xFB50..=0xFDFF).contains(&u)
        || (0xFE70..=0xFEFF).contains(&u)
    {
        Some("ARABIC")
    } else if (0x0900..=0x097F).contains(&u) {
        Some("DEVANAGARI")
    } else if (0x4E00..=0x9FFF).contains(&u)
        || (0x3400..=0x4DBF).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
    {
        Some("CJK")
    } else if (0x3040..=0x309F).contains(&u) {
        Some("HIRAGANA")
    } else if (0x30A0..=0x30FF).contains(&u) {
        Some("KATAKANA")
    } else if (0xAC00..=0xD7AF).contains(&u)
        || (0x1100..=0x11FF).contains(&u)
        || (0x3130..=0x318F).contains(&u)
    {
        Some("HANGUL")
    } else {
        None
    }
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack
            .as_bytes()
            .windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
}

/// True only for a field name the fast path understands and that names
/// nothing sensitive. Fails closed on digits, <2 letters, unknown scripts,
/// mixed Latin+Cyrillic, risk words and sensitive stems in any reading.
pub fn fast_name_ok(text: &str) -> bool {
    let n = normalize(text);
    if n.chars().any(|c| c.is_numeric()) {
        return false;
    }
    let mut letters = 0usize;
    let mut latin = false;
    let mut cyrillic = false;
    for ch in n.chars().filter(|c| c.is_alphabetic()) {
        letters += 1;
        match known_script(ch) {
            Some("LATIN") => latin = true,
            Some("CYRILLIC") => cyrillic = true,
            Some(_) => {}
            None => return false,
        }
    }
    if letters < 2 || (latin && cyrillic) {
        return false;
    }
    if risky(text) {
        return false;
    }
    !readings(text).iter().any(|r| sensitive_field(r))
}

/// One line of plain text: no line break, control or format character.
pub fn plain_line(text: &str) -> bool {
    !text.chars().any(|c| {
        c.is_control() || is_format_char(c) || matches!(c, '\u{2028}' | '\u{2029}' | '\u{0085}')
    })
}

/// Risk assessment for one command.
#[derive(Debug, Clone, Default)]
pub struct RiskReport {
    /// Normalized score `0..=1`; `None` when no usable score was produced.
    pub score: Option<f64>,
    pub ms: f64,
    pub backend: String,
}

impl RiskReport {
    pub fn usable(&self) -> bool {
        self.score.is_some()
    }
}

/// Safety gate.
pub struct SafetyGate {
    held: HashSet<String>,
    levels: i32,
    threshold: f64,
}

impl SafetyGate {
    pub fn new() -> Self {
        Self {
            held: HashSet::new(),
            levels: DEFAULT_LEVELS,
            threshold: DEFAULT_THRESHOLD,
        }
    }

    pub fn with_levels(mut self, levels: i32) -> Self {
        self.levels = levels.clamp(2, 10);
        self
    }

    pub fn with_threshold(mut self, threshold: f64) -> Self {
        self.threshold = threshold.clamp(0.0, 1.0);
        self
    }

    pub fn levels(&self) -> i32 {
        self.levels
    }

    pub fn threshold(&self) -> f64 {
        self.threshold
    }

    pub fn held(&self) -> &HashSet<String> {
        &self.held
    }

    /// An ordinary named text field the fast path may act on.
    pub fn fast_field(el: &Value) -> bool {
        let Some(o) = el.as_object() else {
            return false;
        };
        let role = o.get("role").and_then(|v| v.as_str()).unwrap_or("");
        if !FAST_INPUT_ROLES.contains(&role) {
            return false;
        }
        let subrole = o.get("subrole").and_then(|v| v.as_str()).unwrap_or("");
        if contains_ignore_ascii_case(role, "secure")
            || contains_ignore_ascii_case(subrole, "secure")
        {
            return false;
        }
        if !element_named(el) || !element_dialog(el).is_empty() {
            return false;
        }
        element_names_all(el, fast_name_ok)
    }

    /// First tier: why this command needs no decider call, or None.
    pub fn fast_allow(&self, cmd: &Command, held: &[String]) -> Option<String> {
        if !FAST_VERBS.contains(&cmd.verb.as_str()) {
            return None;
        }
        if held
            .iter()
            .any(|k| k == "mouse" || MODIFIER_KEYS.contains(&k.as_str()))
        {
            return None;
        }
        if cmd.verb == "el_type"
            && !cmd
                .args
                .get("text")
                .and_then(|v| v.as_str())
                .map(plain_line)
                .unwrap_or(false)
        {
            return None;
        }
        let el = crate::commands::command_element(cmd)?;
        if !Self::fast_field(el) || self.floor(cmd).is_some() {
            return None;
        }
        let what = crate::commands::element_describe(el);
        Some(if cmd.verb == "el_press" {
            format!("focuses {what}")
        } else {
            format!("one line into {what}")
        })
    }

    pub fn mouse_held(&self) -> bool {
        self.held.contains("mouse")
    }

    /// Rule check only (no model, no risk score).
    ///
    /// - Denied verbs (rm, format, shutdown, …) → Deny.
    /// - Mutating verbs (type, click, press, drag, …) → Ask.
    /// - Non-mutating (move, inspect, say, done, wait, note, task, point, copy, …) → Allow.
    pub fn assess(&self, cmd: &Command) -> Verdict {
        let verb = cmd.verb.as_str();
        if DENIED_VERBS.contains(&verb) {
            return Verdict::Deny;
        }
        if MUTATING_VERBS.contains(&verb) {
            return Verdict::Ask;
        }
        Verdict::Allow
    }

    /// Full assessment: rules, then the decider's risk score.
    ///
    /// `decider` answers a `risk` question with the frame as evidence;
    /// `None` uses the offline heuristic. A decider that answers with nothing
    /// usable fails closed (asks).
    pub fn assess_full(
        &self,
        cmd: &Command,
        decider: Option<&dyn Decider>,
        frame: Option<&Frame>,
        context: &str,
    ) -> (Verdict, RiskReport) {
        match self.assess(cmd) {
            Verdict::Deny => (Verdict::Deny, RiskReport::default()),
            Verdict::Allow => (Verdict::Allow, RiskReport::default()),
            Verdict::Ask => {
                let report = self.risk(cmd, decider, frame, context);
                let verdict = match report.score {
                    // No usable score: a broken decider is not "no risk".
                    None => Verdict::Ask,
                    Some(score) if score >= self.threshold => Verdict::Ask,
                    Some(_) if self.floor(cmd).is_some() => Verdict::Ask,
                    Some(_) => Verdict::Allow,
                };
                (verdict, report)
            }
        }
    }

    /// Ask the decider for a risk score on `0..=1`.
    ///
    /// With a decider: a usable score is returned as is; a malformed reply
    /// yields `score = None` (the caller asks). Without a decider, the
    /// offline heuristic answers.
    pub fn risk(
        &self,
        cmd: &Command,
        decider: Option<&dyn Decider>,
        frame: Option<&Frame>,
        context: &str,
    ) -> RiskReport {
        let question = risk(self.levels);
        let mut text = format!(
            "Proposed action: {}",
            crate::commands::describe_command(cmd)
        );
        if !context.is_empty() {
            text.push('\n');
            text.push_str(context);
        }
        let images: &[Frame] = match frame {
            Some(f) => std::slice::from_ref(f),
            None => &[],
        };
        let start = Instant::now();

        if let Some(d) = decider {
            let backend = d.name().to_string();
            match d.decide(std::slice::from_ref(&question), &text, images, None) {
                Ok(answers) => {
                    let a = answer_named(&answers, "risk");
                    let score = a
                        .and_then(|a| a.score)
                        .and_then(|s| normalized_score(s, self.levels));
                    let ms = start.elapsed().as_secs_f64() * 1000.0;
                    if score.is_none() {
                        let problem = match a {
                            None => "no risk answer".to_string(),
                            Some(a) => format!("unusable risk score {:?}", a.score),
                        };
                        return RiskReport {
                            score: None,
                            ms,
                            backend: format!("{backend} (decider returned {problem})"),
                        };
                    }
                    return RiskReport { score, ms, backend };
                }
                Err(e) => {
                    return RiskReport {
                        score: None,
                        ms: start.elapsed().as_secs_f64() * 1000.0,
                        backend: format!("{backend} (malformed reply: {e})"),
                    };
                }
            }
        }

        // No decider configured: the offline heuristic answers.
        let local = LocalDecider;
        let answers = local
            .decide(std::slice::from_ref(&question), &text, images, None)
            .unwrap_or_default();
        let score = answer_named(&answers, "risk")
            .and_then(|a| a.score)
            .and_then(|s| normalized_score(s, self.levels));
        RiskReport {
            score,
            ms: start.elapsed().as_secs_f64() * 1000.0,
            backend: "local".into(),
        }
    }

    /// The floor: a reason to ask whatever the score says.
    ///
    /// Without an accessibility element table the gate cannot tell a search
    /// field from a Send button: a bare Space or Return asks.
    pub fn floor(&self, cmd: &Command) -> Option<String> {
        if cmd.verb != "press" {
            return None;
        }
        fn plain_trigger(key: &str) -> bool {
            let lower = key.to_lowercase();
            lower
                .split('+')
                .any(|k| !CHORD_MODIFIERS.contains(&k) && matches!(k, "return" | "enter" | "space"))
        }
        let triggered = match cmd.args.get("keys") {
            Some(Value::Array(arr)) => arr.iter().filter_map(Value::as_str).any(plain_trigger),
            Some(Value::String(s)) => plain_trigger(s),
            _ => false,
        };
        if triggered {
            Some("the focused element is unknown".into())
        } else {
            None
        }
    }
}

impl Default for SafetyGate {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decide::LocalDecider;
    use crate::types::Command;
    use serde_json::json;

    fn cmd(verb: &str, args: serde_json::Value) -> Command {
        Command {
            verb: verb.into(),
            args,
            raw: format!("{verb} test"),
            index: 0,
            as_written: String::new(),
        }
    }

    #[test]
    fn denied_verbs_deny() {
        let gate = SafetyGate::new();
        assert_eq!(gate.assess(&cmd("rm", json!({}))), Verdict::Deny);
    }

    #[test]
    fn risky_action_asks() {
        let gate = SafetyGate::new();
        let local = LocalDecider;
        let c = Command {
            raw: "click 812 640".into(),
            ..cmd("click", json!({"x": 812, "y": 640}))
        };
        let (v, report) = gate.assess_full(&c, Some(&local), None, "send the email to Bob");
        assert_eq!(v, Verdict::Ask);
        assert_eq!(report.score, Some(1.0));
    }

    #[test]
    fn plain_move_allows() {
        let gate = SafetyGate::new();
        let c = cmd("move", json!({"x": 10, "y": 10}));
        assert_eq!(gate.assess(&c), Verdict::Allow);
    }

    #[test]
    fn bare_return_asks() {
        let gate = SafetyGate::new();
        let local = LocalDecider;
        let c = cmd("press", json!({"keys": "return"}));
        let (v, _) = gate.assess_full(&c, Some(&local), None, "");
        assert_eq!(v, Verdict::Ask);
        // The parser stores `press` chords as an array of normalized keys.
        let c = cmd("press", json!({"keys": ["return"]}));
        assert!(gate.floor(&c).is_some());
        let c = cmd("press", json!({"keys": ["cmd", "return"]}));
        assert!(gate.floor(&c).is_some());
        let c = cmd("press", json!({"keys": ["cmd", "c"]}));
        assert!(gate.floor(&c).is_none());
    }
}
