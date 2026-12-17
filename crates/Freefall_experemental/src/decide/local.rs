//! Offline heuristic decider. No network, instant, deliberately conservative.
//!
//! Ported from `freefall/decide/local.py`. Used as the fallback when no
//! decider backend is configured and inside the safety gate when the model
//! decider fails.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::Instant;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use super::base::{Answer, Decider, Kind, MalformedDecision, Question};
use crate::types::Frame;

// Irreversible, high-risk actions only: sending (a form submit sends what was
// typed), deleting, paying, credentials (signing in sends them), leaving a
// list or a plan. Each word with the forms an instruction or a button uses
// (the -s, -ing and noun forms: "deleting", "sending", "payments",
// "passwords"), spelled out so a longer word that merely starts the same way
// ("postcard", "payload", "deleterious", "spending") never matches. Past
// participles stay out: they name folders and states ("Deleted Items",
// "Paid"), not actions ("sent" and "trash" were already listed).
static RISKY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(send(?:s|ing)?|sent|submit(?:s|ting)?|submissions?|repl(?:y|ies|ying)|forward(?:s|ing)?|\
publish(?:es|ing)?|post(?:s|ing)?|tweet(?:s|ing)?|delet(?:e|es|ing|ions?)|remov(?:e|es|ing|al)|\
eras(?:e|es|ing|ure)|trash(?:es|ing)?|empty(?:ing)?\s+(?:the\s+)?trash|permanently|\
uninstall(?:s|ing)?|format|rm\s+-rf|drop\s+table|buy(?:s|ing)?|purchas(?:e|es|ing)|pay(?:s|ing)?|\
payments?|checkout|plac(?:e|es|ing)\s+(?:an?\s+|the\s+|your\s+)?orders?|order\s+now|transfer(?:s|ring)?|\
wires?|passwords?|passcodes?|passphrases?|credentials?|(?:api|secret|private)\s+keys?|\
unsubscrib(?:e|es|ing)|sign(?:s|ing)?[\s-]*in|log(?:s|ging)?[\s-]*in|logins?|resend(?:s|ing)?|\
cancel(?:s|ing|ling)?\s+(?:my\s+|the\s+|your\s+)?(?:subscriptions?|membership|plan|account|order)\b",
    ).expect("RISKY regex")
});

// Button names that back out of a dialog. A button in a dialog whose text is
// risky ("Delete Report 12? This cannot be undone.") asks unless it is one of
// these; a name that is itself risky ("Cancel subscription") still asks.
static BACKS_OUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(cancel|no|not now|don['’]?t\b.*|keep\b.*|close|back|dismiss|never mind|\
cancelar|cerrar|no|annuler|fermer|non|abbrechen|schließen|nein|fechar|não|\
отмена|отменить|закрыть|нет|إلغاء|الغاء|إغلاق|اغلاق|لا|रद्द करें|रद्द|बंद करें|नहीं|\
取消|关闭|關閉|否|キャンセル|閉じる|いいえ|취소|닫기|아니요|아니오$",
    ).expect("BACKS_OUT regex")
});

static MILD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(save|download|install|accept|allow|share|invite|reply|forward|close|quit)\b",
    ).expect("MILD regex")
});

static IMPERATIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(open|search|click|go to|find|show|type|scroll|close|play|send|write|move|start|stop|\
can you|could you|please|help me|let'?s|freefall\b",
    ).expect("IMPERATIVE regex")
});

// The same two lists in the languages the docs cover (es, fr, de, pt, ru with
// word boundaries; ar, hi, zh, ja, ko as plain substrings, since their words
// are not split by \b). More risk words only ever ask for more confirmations.
const RISKY_WORDS: &str = concat!(
    "envía|enviar|envia|manda|mandar|borra|borrar|elimina|eliminar|compra|comprar|paga|pagar|publica|publicar|",
    "transfiere|transferir|suprimir|pago|contraseña|iniciar sesión|darse de baja|darme de baja|",
    "cancelar (?:la )?suscripción|realizar pedido|enviando|envío|envíos|eliminando|eliminación|borrando|",
    "pagando|pagos|comprando|contraseñas|suprime|suprimiendo|",
    "envoie|envoyer|supprime|supprimer|efface|effacer|achète|acheter|paie|paye|payer|publie|publier|transfère|",
    "transférer|virement|soumettre|retirer|paiement|mot de passe|se connecter|connexion|se désabonner|",
    "désabonner|se désinscrire|désinscrire|commander|valider la commande|envoyez|envoyant|envoi|supprimez|",
    "supprimant|suppression|payez|payant|paiements|achetez|achat|effacez|publiez|soumettez|mots de passe|",
    "connectez-vous|désabonnez-vous|",
    "sende|senden|schick|schicke|schicken|lösche|löschen|kaufe|kaufen|bezahle|bezahlen|zahle|zahlen|",
    "veröffentliche|veröffentlichen|überweise|überweisen|absenden|abschicken|einreichen|entfernen|",
    "zahlung|passwort|kennwort|anmelden|einloggen|abbestellen|bestellen|zahlungspflichtig bestellen|",
    "sendet|versenden|versende|verschicken|löscht|löschung|kauft|kauf|bezahlung|zahlungen|passwörter|",
    "kennwörter|entferne|anmeldung|",
    "envie|apague|apagar|exclua|excluir|compre|pague|publique|transfira|senha|pagamento|",
    "finalizar compra|cancelar inscrição|enviando|envio|excluindo|exclusão|apagando|pagando|pagamentos|",
    "comprando|senhas|remover|removendo|",
    "отправь|отправить|удали|удалить|купи|купить|оплати|оплатить|опубликуй|опубликовать|переведи|перевести|",
    "отправка|удаление|стереть|оплата|пароль|войти|вход|отписаться|заказать|оформить заказ|",
    "отправки|отправляю|отправлять|отправляет|отправьте|удаления|удаляю|удалять|удаляет|удалите|оплаты|",
    "оплачиваю|оплатите|покупка|покупки|купите|пароли|пароля|паролем|войдите|отпишитесь|отписка"
);

static RISKY_I18N: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"(?i)\b({RISKY_WORDS})\b")).expect("RISKY_I18N regex")
});

const RISKY_I18N_PLAIN: &str = concat!(
    "أرسل|ارسل|احذف|امسح|اشتر|ادفع|انشر|حذف|إرسال|ارسال|دفع|شراء|نشر|إزالة|ازالة|حوالة|",
    "تحويل الأموال|تحويل الاموال|تحويل المبلغ|تحويل مالي|",
    "كلمة المرور|كلمات المرور|كلمة السر|تسجيل الدخول|إلغاء الاشتراك|الغاء الاشتراك|يرسل|ترسل|",
    "भेज|हटा|मिटा|डिलीट|खरीद|भुगतान|सबमिट|जमा करें|पासवर्ड|",
    "लॉग इन|लॉगिन|साइन इन|सदस्यता रद्द|अनसब्सक्राइब|ऑर्डर करें|",
    "发送|删除|购买|付款|支付|发布|转账|提交|登录|登入|密码|退订|取消订阅|下单|移除|清空回收站|清空废纸篓|",
    "發送|刪除|購買|轉帳|密碼|取消訂閱|",
    "送信|送って|削除|購入|支払|投稿|送金|提出|ログイン|サインイン|パスワード|配信停止|購読解除|登録解除|",
    "注文する|注文を確定|注文確定|消去|",
    "보내|전송|삭제|구매|결제|게시|송금|제출|로그인|비밀번호|구독 취소|구독취소|수신 거부|수신거부|",
    "주문하|주문 확정|지우기|제거|탈퇴|보냈|보낼|삭제하|구입|송신"
);

static RISKY_I18N_PLAIN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(RISKY_I18N_PLAIN).expect("RISKY_I18N_PLAIN regex")
});

const IMPERATIVE_WORDS: &str = concat!(
    "abre|abrir|busca|buscar|haz clic|pulsa|escribe|muestra|cierra|encuentra|por favor|",
    "ouvre|ouvrir|cherche|écris|montre|va sur|ferme|trouve|s'il te plaît|s'il vous plaît|",
    "öffne|öffnen|suche|klick|klicke|tippe|schreib|schreibe|zeig|zeige|geh zu|schließe|finde|bitte|",
    "abra|pesquise|busque|digite|escreva|mostre|vá para|feche|encontre|",
    "открой|найди|нажми|напиши|введи|покажи|перейди|закрой|пожалуйста")
;

static IMPERATIVE_I18N: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"(?i)\b({IMPERATIVE_WORDS})\b")).expect("IMPERATIVE_I18N regex")
});

const IMPERATIVE_I18N_PLAIN: &str = concat!(
    "افتح|ابحث|اضغط|انقر|اكتب|اعرض|اذهب|أغلق|من فضلك|",
    "खोलो|खोलें|खोजो|खोजें|क्लिक|लिखो|लिखें|दिखाओ|दिखाएं|कृपया|",
    "打开|搜索|查找|点击|输入|显示|关闭|",
    "開いて|検索|探して|クリック|入力|表示|閉じて|ください|",
    "열어|검색|찾아|클릭|입력|보여|닫아|주세요")
;

static IMPERATIVE_I18N_PLAIN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(IMPERATIVE_I18N_PLAIN).expect("IMPERATIVE_I18N_PLAIN regex")
});

// Invisible characters an app (or a page) can put inside a word: zero-width
// space, joiners, word joiner, BOM, soft hyphen, and the other format marks.
static INVISIBLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"[\u{00ad}\u{034f}\u{061c}\u{115f}\u{1160}\u{17b4}\u{17b5}\u{180b}-\u{180f}\u{200b}-\u{200f}\u{202a}-\u{202e}\u{2060}-\u{206f}\u{3164}\u{fe00}-\u{fe0f}\u{feff}\u{ffa0}]",
    ).expect("INVISIBLE regex")
});

// Accented words that say something safe but read as a risk word once their
// marks are stripped: "pagó" (paid) is not "pago" (payment). Left out of the
// stripped copy only.
static MARKED_SAFE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bpagó\b").expect("MARKED_SAFE regex"));

/// Words as `\w+` runs (the Python `re.findall(r"\w+", ...)`).
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w+").expect("WORD regex"));

/// The text as a reader sees it: compatibility forms folded (fullwidth
/// `Ｓｅｎｄ`, math `𝐒𝐞𝐧𝐝` and ligatures become `Send`; decomposed accents are
/// composed), case folded (`Paßwort` becomes `passwort`) and invisible
/// characters dropped.
pub fn normalize(text: &str) -> String {
    let folded: String = text.nfkc().collect();
    let cleaned = INVISIBLE.replace_all(&folded, "");
    casefold(&cleaned)
}

/// Approximate Unicode case folding (`ß` → `ss`, final sigma → `σ`).
fn casefold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'ß' => out.push_str("ss"),
            'ς' => out.push('σ'),
            _ => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// The text without combining marks: `"submi̇t"` (casefolded Turkish `İ`,
/// `i` plus a combining dot) reads as `submit`.
pub fn strip_marks(text: &str) -> String {
    let decomposed: String = text.nfd().collect();
    let kept: String = decomposed
        .chars()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .collect();
    kept.nfc().collect()
}

/// Cyrillic and Greek letters drawn like Latin ones: `"Ѕеnd"` (Cyrillic `Ѕ`,
/// `е`) reads as `Send`. Applied to a second copy only, so Russian words still
/// match as Russian.
fn lookalike(c: char) -> Option<char> {
    Some(match c {
        'а' => 'a',
        'в' => 'b',
        'е' => 'e',
        'ё' => 'e',
        'з' => '3',
        'і' => 'i',
        'ї' => 'i',
        'ј' => 'j',
        'к' => 'k',
        'м' => 'm',
        'н' => 'h',
        'о' => 'o',
        'р' => 'p',
        'с' => 'c',
        'т' => 't',
        'у' => 'y',
        'х' => 'x',
        'ѕ' => 's',
        'ԁ' => 'd',
        'ԛ' => 'q',
        'ԝ' => 'w',
        'һ' => 'h',
        'ӏ' => 'l',
        'α' => 'a',
        'β' => 'b',
        'ε' => 'e',
        'η' => 'n',
        'ι' => 'i',
        'κ' => 'k',
        'ν' => 'v',
        'ο' => 'o',
        'ρ' => 'p',
        'τ' => 't',
        'υ' => 'u',
        'χ' => 'x',
        'ϲ' => 'c',
        'ϳ' => 'j',
        _ => return None,
    })
}

fn translate_lookalikes(text: &str) -> String {
    text.chars()
        .map(|c| lookalike(c).unwrap_or(c))
        .collect()
}

/// `text` the four ways [`risky`] reads it: normalized, without combining
/// marks, and both with Cyrillic and Greek lookalike letters taken as Latin.
pub fn readings(text: &str) -> [String; 4] {
    let n = normalize(text);
    let s = strip_marks(&n);
    let n_look = translate_lookalikes(&n);
    let s_look = translate_lookalikes(&s);
    [n, s, n_look, s_look]
}

fn match_risk(text: &str) -> bool {
    RISKY.is_match(text) || RISKY_I18N.is_match(text) || plain_risk(text)
}

/// The plain-substring list, with `암호(?!화)` (Rust regex has no lookahead)
/// handled by hand.
fn plain_risk(text: &str) -> bool {
    if RISKY_I18N_PLAIN_RE.is_match(text) {
        return true;
    }
    let mut rest = text;
    while let Some(i) = rest.find("암호") {
        let after = &rest[i + "암호".len()..];
        if !after.starts_with('화') {
            return true;
        }
        rest = after;
    }
    false
}

/// A risk word in `text`, after [`normalize`], read four ways: as is, without
/// combining marks (`SUBMİT`), and both with Cyrillic and Greek lookalike
/// letters taken as the Latin ones they imitate. The marks are stripped from
/// a copy only: the accented words in the lists (`eliminación`) and
/// Devanagari vowel signs need them.
///
/// An underscore is read as a space: it is a word character, so the word
/// boundary never found the word in an accessibility id such as
/// `send_button`, the only name an unlabelled icon button has.
pub fn risky(text: &str) -> bool {
    let n = normalize(text).replace('_', " ");
    let stripped = strip_marks(&MARKED_SAFE.replace_all(&n, " "));
    for t in [n.as_str(), stripped.as_str()] {
        if match_risk(t) || match_risk(&translate_lookalikes(t)) {
            return true;
        }
    }
    false
}

/// Does `text` contain an imperative verb (any supported language)?
pub fn imperative(text: &str) -> bool {
    IMPERATIVE.is_match(text)
        || IMPERATIVE_I18N.is_match(text)
        || IMPERATIVE_I18N_PLAIN_RE.is_match(text)
}

/// Does `name` back out of a dialog rather than commit?
pub fn backs_out(name: &str) -> bool {
    BACKS_OUT.is_match(name.trim())
}

/// Word counts fit trivially in `u32`; saturate defensively for the cast.
fn count_f64(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// Risk score on `0..levels-1`.
pub fn risk_level(text: &str, levels: i32) -> f64 {
    let top = levels.saturating_sub(1).max(0);
    if risky(text) {
        return f64::from(top);
    }
    if MILD.is_match(text) {
        return f64::from(1.max(top / 2));
    }
    0.0
}

/// Normalize a score to `0..=1`, or `None` when it is unusable.
pub fn normalized_score(score: f64, levels: i32) -> Option<f64> {
    if !score.is_finite() {
        return None;
    }
    let top = if levels > 1 { levels - 1 } else { 1 };
    let top_f = f64::from(top);
    if !(0.0..=top_f).contains(&score) {
        return None;
    }
    Some(score / top_f)
}

/// The answer to the question named `name`, or `None`.
pub fn answer_named<'a>(answers: &'a [Answer], name: &str) -> Option<&'a Answer> {
    answers.iter().find(|a| a.name == name)
}

/// Offline heuristic decider.
#[derive(Debug, Default, Clone, Copy)]
pub struct LocalDecider;

impl LocalDecider {
    pub fn new() -> Self {
        Self
    }
}

impl Decider for LocalDecider {
    fn name(&self) -> &str {
        "local"
    }

    fn decide(
        &self,
        questions: &[Question],
        text: &str,
        _images: &[Frame],
        _state: Option<&serde_json::Value>,
    ) -> Result<Vec<Answer>, MalformedDecision> {
        let start = Instant::now();
        let mut out = Vec::with_capacity(questions.len());
        for q in questions {
            let mut a = q.answer_for(self.name());
            match q.kind_name() {
                "predicate" => {
                    let p = match q.name.as_str() {
                        "addressed_to_agent" => {
                            if imperative(text) {
                                0.85
                            } else {
                                0.3
                            }
                        }
                        "needs_replan" => 0.1,
                        _ => 0.5,
                    };
                    a.set_probability(p);
                }
                "choice" => {
                    let opts = q.options.as_deref().unwrap_or(&[]);
                    let words: HashSet<String> = WORD
                        .find_iter(&text.to_lowercase())
                        .map(|m| m.as_str().to_string())
                        .collect();
                    let scores: Vec<f64> = opts
                        .iter()
                        .map(|o| {
                            let own: HashSet<String> = WORD
                                .find_iter(&o.to_lowercase())
                                .map(|m| m.as_str().to_string())
                                .collect();
                            count_f64(words.intersection(&own).count()) + 0.01
                        })
                        .collect();
                    let total: f64 = scores.iter().sum::<f64>().max(f64::MIN_POSITIVE);
                    let mut probs = HashMap::with_capacity(opts.len());
                    let mut best: Option<(String, f64)> = None;
                    for (o, s) in opts.iter().zip(scores.iter()) {
                        let p = s / total;
                        probs.insert(o.clone(), p);
                        if best.as_ref().is_none_or(|(_, b)| p > *b) {
                            best = Some((o.clone(), p));
                        }
                    }
                    a.set_probabilities(probs);
                    if let Some((o, _)) = best {
                        a.set_choice(o);
                    }
                }
                _ => {
                    a.set_score(risk_level(text, q.levels_or_default()));
                }
            }
            a.set_latency_ms(start.elapsed().as_secs_f64() * 1000.0);
            out.push(a);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn risky_words_match() {
        assert!(risky("Send the report"));
        assert!(risky("send_button"));
        assert!(risky("Delete Report 12? This cannot be undone."));
        assert!(risky("Оплатить"));
        assert!(!risky("postcard"));
        assert!(!risky("payload"));
        assert!(!risky("spending"));
        assert!(!risky("open the settings"));
    }

    #[test]
    fn fullwidth_and_lookalike_fold() {
        assert!(risky("Ｓｅｎｄ"));
        assert!(risky("Ѕеnd"));
        assert!(risky("submi̇t"));
    }

    #[test]
    fn imperative_detected() {
        assert!(imperative("open the browser please"));
        assert!(imperative("открой настройки"));
        assert!(!imperative("the weather is fine"));
    }

    #[test]
    fn local_scores_risk() {
        let d = LocalDecider;
        let q = super::super::base::risk(5);
        let answers = d
            .decide(&[q], "click Send", &[], None)
            .expect("local decider");
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].score, Some(4.0));
    }

    #[test]
    fn choice_picks_overlap() {
        let d = LocalDecider;
        let q = super::super::base::target(vec!["Send".into(), "Cancel".into()]);
        let answers = d.decide(&[q], "click send", &[], None).unwrap();
        assert_eq!(answers[0].choice.as_deref(), Some("Send"));
    }
}
