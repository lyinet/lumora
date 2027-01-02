//! Text detectors: find personal or secret data in one line of OCR text.
//!
//! Hand-written scanners (no regex dependency) over `char`s. Every hit is a
//! half-open range of **char indices** into the line, so it can be mapped
//! back onto the OCR boxes (see [`super::layout`]).

use std::ops::Range;

use super::{Category, RedactSettings};

/// One detector match in a line of text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub category: Category,
    /// Char indices (not bytes) into the line.
    pub range: Range<usize>,
}

impl Hit {
    fn new(category: Category, range: Range<usize>) -> Self {
        Hit { category, range }
    }
}

/// Every hit in `text` whose category `enabled` accepts, sorted by start,
/// with overlaps resolved in favour of the longer match.
pub fn detect(text: &str, enabled: impl Fn(Category) -> bool) -> Vec<Hit> {
    // The public predicate may observe each call. Only consult it for real
    // candidates, in detector order, before resolving overlaps.
    let mut detector = Detector::default();
    detector.candidates(text, |_| true);
    resolve_overlaps(&mut detector.hits, enabled);
    detector.hits
}

/// Scratch storage local to one page. Character offsets and hits are reset
/// together before scanning each line.
#[derive(Default)]
pub(super) struct Detector {
    chars: Vec<char>,
    hits: Vec<Hit>,
}

impl Detector {
    /// Only hits require a character index. Lines with no enabled candidates
    /// skip decoding and return two empty slices, even after a previous hit.
    pub(super) fn scan(&mut self, text: &str, settings: &RedactSettings) -> (&[char], &[Hit]) {
        self.candidates(text, |c| settings.enabled(c));
        if self.hits.is_empty() {
            return (&self.chars, &self.hits);
        }
        // The three number categories share a classifier. Apply individual
        // switches to its result before any hit can suppress another.
        resolve_overlaps(&mut self.hits, |c| settings.enabled(c));
        (&self.chars, &self.hits)
    }

    fn candidates(&mut self, text: &str, enabled: impl Fn(Category) -> bool) {
        let Self { chars, hits } = self;
        chars.clear();
        hits.clear();
        let (mut digits, mut most_digits, mut dots) = (0usize, 0usize, 0usize);
        let (mut at, mut query) = (false, false);
        let (mut run, mut longest) = (0usize, 0usize);
        // All candidate markers and separators are ASCII. Each non-ASCII
        // byte breaks the same runs as its decoded character. The cheap
        // byte pre-scan decides which scanners to run.
        for &b in text.as_bytes() {
            // Keep the union of separators accepted by numbers and IPv4.
            match b {
                b'0'..=b'9' => {
                    digits += 1;
                    most_digits = most_digits.max(digits);
                }
                b'.' => dots += 1,
                b'-' => {}
                b' ' => {
                    run = 0;
                    continue;
                }
                b'@' => {
                    at = true;
                    digits = 0;
                    run = 0;
                    continue;
                }
                128.. => {
                    digits = 0;
                    run = 0;
                    continue;
                }
                b'?' => {
                    query = true;
                    digits = 0;
                }
                _ => digits = 0,
            }
            run += 1;
            longest = longest.max(run);
        }
        let email = at && enabled(Category::Email);
        let number =
            most_digits >= 8 && (enabled(Category::Phone) || enabled(Category::IdCard) || enabled(Category::BankCard));
        // The fourth digit can arrive after the last dot.
        let ip = dots >= 3 && most_digits >= 4 && enabled(Category::IpAddress);
        let url = query && enabled(Category::UrlToken);
        let secret = longest >= MIN_SECRET_LEN && enabled(Category::Secret);
        // Always rebuild the character index for this line. `scan` returns it
        // even when no scanner runs, so a reused Detector cannot keep the
        // previous line's buffer.
        chars.extend(text.chars());
        if !(email || number || ip || url || secret) {
            return;
        }

        if email {
            emails(chars, hits);
        }
        if number {
            numbers(chars, hits);
        }
        if ip {
            ipv4(chars, hits);
        }
        if url {
            url_tokens(text, chars, hits);
        }
        if secret {
            secrets(text, chars, hits);
        }
    }
}

fn resolve_overlaps(hits: &mut Vec<Hit>, enabled: impl Fn(Category) -> bool) {
    hits.retain(|h| enabled(h.category) && !h.range.is_empty());
    if hits.len() <= 1 {
        return;
    }
    if hits.windows(2).all(|pair| pair[0].range.end <= pair[1].range.start) {
        return;
    }
    // Longest first, then earliest. Compact the winners into the prefix
    // without disturbing the order of candidates still to be examined.
    hits.sort_by(|a, b| b.range.len().cmp(&a.range.len()).then(a.range.start.cmp(&b.range.start)));
    let mut kept = 0;
    for i in 0..hits.len() {
        let h = &hits[i];
        if !hits[..kept].iter().any(|k| k.range.start < h.range.end && h.range.start < k.range.end) {
            hits.swap(i, kept);
            kept += 1;
        }
    }
    hits.truncate(kept);
    hits.sort_by_key(|h| h.range.start);
}

// -- email -----------------------------------------------------------------------

fn is_local_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-')
}

fn is_domain_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '-')
}

fn emails(s: &[char], out: &mut Vec<Hit>) {
    for (at, _) in s.iter().enumerate().filter(|(_, c)| **c == '@') {
        let mut start = at;
        while start > 0 && is_local_char(s[start - 1]) {
            start -= 1;
        }
        while start < at && matches!(s[start], '.' | '-' | '+') {
            start += 1;
        }
        let mut end = at + 1;
        while end < s.len() && is_domain_char(s[end]) {
            end += 1;
        }
        while end > at + 1 && matches!(s[end - 1], '.' | '-') {
            end -= 1;
        }
        if start == at || end <= at + 1 {
            continue;
        }
        let domain = &s[at + 1..end];
        let Some(dot) = domain.iter().rposition(|&c| c == '.') else { continue };
        let tld = &domain[dot + 1..];
        if tld.len() >= 2 && tld.iter().all(char::is_ascii_alphabetic) && !domain.windows(2).any(|w| w == ['.', '.']) {
            out.push(Hit::new(Category::Email, start..end));
        }
    }
}

// -- phone numbers, ID cards, bank cards -------------------------------------------

/// A run of digits with single space / hyphen separators.
struct NumberRun {
    range: Range<usize>,
    digits: String,
    /// Digits per group, in order.
    groups: Vec<usize>,
    plus: bool,
    /// Ends in an `X` check digit (CN ID cards).
    x_check: bool,
}

fn number_runs(s: &[char]) -> Vec<NumberRun> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let plus = s[i] == '+' && s.get(i + 1).is_some_and(|c| c.is_ascii_digit());
        let starts = plus || s[i].is_ascii_digit();
        let prev_ok = i == 0 || !(s[i - 1].is_ascii_alphanumeric() || matches!(s[i - 1], '.' | '_' | '/'));
        if !starts || !prev_ok {
            i += 1;
            continue;
        }
        let start = i;
        if plus {
            i += 1;
        }
        let mut digits = String::new();
        let mut groups = vec![0usize];
        let mut end = i;
        while i < s.len() {
            let c = s[i];
            if c.is_ascii_digit() {
                digits.push(c);
                *groups.last_mut().unwrap_or(&mut 0) += 1;
                i += 1;
                end = i;
            } else if matches!(c, ' ' | '-')
                && s.get(i + 1).is_some_and(|n| n.is_ascii_digit())
                && groups.last().is_some_and(|&g| g > 0)
            {
                // Look ahead: groups after the first need 3+ digits (so
                // dates like 2024-01-15 and lists of small numbers stop).
                let next_len = s[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
                if next_len < 3 && !(plus && groups.len() == 1) {
                    break;
                }
                groups.push(0);
                i += 1;
            } else {
                break;
            }
        }
        let mut x_check = false;
        if digits.len() == 17 && s.get(end).is_some_and(|c| matches!(c, 'X' | 'x')) {
            x_check = true;
            end += 1;
        }
        let next_ok = !matches!(s.get(end), Some(c) if c.is_ascii_alphanumeric() || *c == '_')
            && !(s.get(end) == Some(&'.') && s.get(end + 1).is_some_and(|c| c.is_ascii_digit()));
        if next_ok && !digits.is_empty() {
            out.push(NumberRun { range: start..end, digits, groups, plus, x_check });
        }
        i = end.max(start + 1);
    }
    out
}

/// Luhn checksum over a digit string.
pub fn luhn_valid(digits: &str) -> bool {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let sum: u32 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let d = u32::from(b - b'0');
            if i % 2 == 1 {
                let x = d * 2;
                if x > 9 {
                    x - 9
                } else {
                    x
                }
            } else {
                d
            }
        })
        .sum();
    sum % 10 == 0
}

/// Mainland China resident ID (18 chars, ISO 7064 MOD 11-2 check digit).
pub fn cn_id_valid(id: &str) -> bool {
    let c: Vec<char> = id.chars().collect();
    if c.len() != 18 || !c[..17].iter().all(char::is_ascii_digit) {
        return false;
    }
    const W: [u32; 17] = [7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2];
    const CHECK: [char; 11] = ['1', '0', 'X', '9', '8', '7', '6', '5', '4', '3', '2'];
    let sum: u32 = c[..17].iter().zip(W).map(|(d, w)| d.to_digit(10).unwrap_or(0) * w).sum();
    // Plausible birth date: 19xx/20xx, month 01–12, day 01–31.
    let year: u32 = c[6..10].iter().collect::<String>().parse().unwrap_or(0);
    let month: u32 = c[10..12].iter().collect::<String>().parse().unwrap_or(0);
    let day: u32 = c[12..14].iter().collect::<String>().parse().unwrap_or(0);
    let date_ok = (1900..=2099).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day);
    date_ok && CHECK[(sum % 11) as usize] == c[17].to_ascii_uppercase()
}

fn is_cn_mobile(d: &str) -> bool {
    let b = d.as_bytes();
    b.len() == 11 && b[0] == b'1' && (b'3'..=b'9').contains(&b[1])
}

/// Issuer prefixes of real card networks (Amex/Diners 3, Visa 4,
/// Mastercard 5 and 2221–2720, Discover/UnionPay 6). Rules out most
/// timestamps and order numbers that happen to pass Luhn.
fn card_prefix_ok(d: &str) -> bool {
    match d.as_bytes()[0] {
        b'3'..=b'6' => true,
        b'2' => d.get(..4).and_then(|p| p.parse::<u32>().ok()).is_some_and(|p| (2221..=2720).contains(&p)),
        _ => false,
    }
}

/// Exact issuer prefix + length of a real card network, for ungrouped digit
/// runs (where grouping gives no evidence). Visa, Mastercard, Amex, Diners,
/// Discover, JCB and UnionPay.
fn card_network_ok(d: &str) -> bool {
    let n = d.len();
    let p = |k: usize| d.get(..k).and_then(|p| p.parse::<u32>().ok()).unwrap_or(0);
    let long = (16..=19).contains(&n);
    match () {
        _ if d.starts_with('4') => matches!(n, 13 | 16 | 19),
        _ if (51..=55).contains(&p(2)) || (2221..=2720).contains(&p(4)) => n == 16,
        _ if matches!(p(2), 34 | 37) => n == 15,
        _ if (300..=305).contains(&p(3)) || matches!(p(2), 36 | 38 | 39) => (14..=19).contains(&n),
        _ if p(4) == 6011 || (644..=649).contains(&p(3)) || p(2) == 65 => long,
        _ if (3528..=3589).contains(&p(4)) => long,
        _ if matches!(p(2), 62 | 81) => long,
        _ => false,
    }
}

/// Words that mark a following number as a card (case-insensitive).
const CARD_KEYWORDS: &[&str] = &[
    "card no",
    "card",
    "cc#",
    "卡号",
    "银行卡",
    "信用卡",
    "借记卡",
    "储蓄卡",
    "visa",
    "master",
    "amex",
    "unionpay",
    "银联",
    "账号",
];

/// Words that mark a following number as an order / waybill / transaction id.
const VETO_KEYWORDS: &[&str] = &[
    "订单",
    "单号",
    "运单",
    "快递",
    "物流",
    "流水",
    "交易号",
    "编号",
    "发票",
    "order",
    "tracking",
    "invoice",
    "txn",
    "transaction",
    "ref",
    "serial",
    "s/n",
];

/// How far before a digit run (in chars, same line) a keyword may sit.
const CARD_CONTEXT_CHARS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CardContext {
    None,
    Card,
    Veto,
}

/// The keyword nearest before `start` (within [`CARD_CONTEXT_CHARS`], same
/// line) decides: a card word, a veto word, or neither. ASCII keywords must
/// stand as words (`ref` doesn't fire inside "preferred").
fn card_context(s: &[char], start: usize) -> CardContext {
    let mut from = start.saturating_sub(CARD_CONTEXT_CHARS);
    if let Some(nl) = s[from..start].iter().rposition(|&c| c == '\n' || c == '\r') {
        from += nl + 1;
    }
    let window: Vec<char> = s[from..start].iter().flat_map(|c| c.to_lowercase()).collect();
    let is_word = |c: Option<&char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    // Latest end position of any match of `kws` in the window.
    let last = |kws: &[&str]| -> Option<usize> {
        let mut best = None;
        for kw in kws {
            let k: Vec<char> = kw.chars().collect();
            let ascii = kw.is_ascii();
            for i in (0..window.len()).rev() {
                let end = i + k.len();
                if end > window.len() || window[i..end] != k[..] {
                    continue;
                }
                if ascii
                    && (is_word(i.checked_sub(1).and_then(|j| window.get(j)))
                        || window.get(end).is_some_and(|c| c.is_ascii_alphabetic()))
                {
                    continue;
                }
                best = best.max(Some(end));
                break;
            }
        }
        best
    };
    match (last(CARD_KEYWORDS), last(VETO_KEYWORDS)) {
        (None, None) => CardContext::None,
        (Some(_), None) => CardContext::Card,
        (None, Some(_)) => CardContext::Veto,
        (Some(c), Some(v)) => {
            if c > v {
                CardContext::Card
            } else {
                CardContext::Veto
            }
        }
    }
}

/// Bank card rule. Grouped runs (4-4-4-4, 4-6-5…) are strong evidence on
/// their own; an ungrouped 13–19 digit run is far more often an order or
/// transaction number, so it also needs an exact network prefix + length and
/// a card keyword just before it. A nearby order/waybill/txn word vetoes both.
fn is_bank_card(s: &[char], run: &NumberRun) -> bool {
    let d = run.digits.as_str();
    if !(13..=19).contains(&d.len()) || !luhn_valid(d) || !card_groups_ok(&run.groups) {
        return false;
    }
    let ctx = card_context(s, run.range.start);
    if ctx == CardContext::Veto {
        return false;
    }
    if run.groups.len() > 1 {
        card_prefix_ok(d)
    } else {
        card_network_ok(d) && ctx == CardContext::Card
    }
}

/// A reviewed batch can contain a bare card in a table cell with the
/// label on another line. Require an issuer/length match and checksum
/// even for grouped digits. Keep stricter unattended detection unchanged.
pub(crate) fn review_bank_card(text: &str) -> bool {
    let chars: Vec<_> = text.chars().collect();
    number_runs(&chars).iter().any(|run| {
        !run.plus
            && !run.x_check
            && card_network_ok(&run.digits)
            && luhn_valid(&run.digits)
            && card_context(&chars, run.range.start) != CardContext::Veto
    })
}

fn card_groups_ok(groups: &[usize]) -> bool {
    match groups.len() {
        1 => true,
        // 4-4-4-4(-x) or Amex 4-6-5.
        _ => groups[..groups.len() - 1].iter().all(|&g| g == 4) || groups == [4, 6, 5] || groups == [4, 6, 4],
    }
}

fn numbers(s: &[char], out: &mut Vec<Hit>) {
    for run in number_runs(s) {
        let d = run.digits.as_str();
        let n = d.len();
        let cat = if run.x_check {
            cn_id_valid(&format!("{d}X")).then_some(Category::IdCard)
        } else if run.plus {
            (8..=15).contains(&n).then_some(Category::Phone)
        } else if n == 18 && cn_id_valid(d) {
            Some(Category::IdCard)
        } else if (is_cn_mobile(d) && run.groups.len() <= 3)
            || (n == 13 && d.starts_with("86") && is_cn_mobile(&d[2..]))
        {
            Some(Category::Phone)
        } else if is_bank_card(s, &run) {
            Some(Category::BankCard)
        } else {
            None
        };
        if let Some(c) = cat {
            out.push(Hit::new(c, run.range));
        }
    }
}

// -- IPv4 ------------------------------------------------------------------------------

fn ipv4(s: &[char], out: &mut Vec<Hit>) {
    let mut i = 0;
    while i < s.len() {
        if !s[i].is_ascii_digit() || (i > 0 && (s[i - 1].is_ascii_alphanumeric() || s[i - 1] == '.')) {
            i += 1;
            continue;
        }
        let start = i;
        let mut parts = 0;
        let mut ok = true;
        let mut j = i;
        loop {
            let part = j;
            let mut value = 0;
            // A fourth digit fails the required dot or final boundary below.
            while j < s.len() && s[j].is_ascii_digit() && j - part < 3 {
                value = value * 10 + (s[j] as u32 - '0' as u32);
                j += 1;
            }
            if j == part || value > 255 || (j - part > 1 && s[part] == '0') {
                ok = false;
                break;
            }
            parts += 1;
            if parts == 4 {
                break;
            }
            if s.get(j) != Some(&'.') {
                ok = false;
                break;
            }
            j += 1;
        }
        let next_ok = !matches!(s.get(j), Some(c)
            if c.is_ascii_alphanumeric() || (*c == '.' && s.get(j + 1).is_some_and(char::is_ascii_digit)));
        if ok && parts == 4 && next_ok {
            out.push(Hit::new(Category::IpAddress, start..j));
            i = j;
        } else {
            i += 1;
            while i < s.len() && (s[i].is_ascii_digit() || s[i] == '.') {
                i += 1;
            }
        }
    }
}

// -- URLs with secrets in the query ------------------------------------------------------

const SENSITIVE_KEYS: [&str; 14] = [
    "token",
    "auth",
    "key",
    "secret",
    "sig",
    "signature",
    "password",
    "passwd",
    "pwd",
    "session",
    "sid",
    "jwt",
    "code",
    "credential",
];

fn sensitive_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    SENSITIVE_KEYS
        .iter()
        .any(|s| k == *s || k.contains("token") || k.contains("secret") || k.ends_with(&format!("_{s}")))
        || k.contains("apikey")
        || k.contains("api_key")
        || k.contains("signature")
        || k.contains("password")
        || k.contains("credential")
}

fn url_tokens(text: &str, s: &[char], out: &mut Vec<Hit>) {
    let lower = text.to_ascii_lowercase();
    let mut search = 0;
    while let Some(off) = lower[search..].find("http") {
        let byte_start = search + off;
        search = byte_start + 4;
        let rest = &lower[byte_start..];
        if !(rest.starts_with("http://") || rest.starts_with("https://")) {
            continue;
        }
        let start = text[..byte_start].chars().count();
        let mut end = start;
        while end < s.len()
            && !s[end].is_whitespace()
            && !crate::ocr::is_cjk(s[end])
            && !matches!(s[end], '"' | '<' | '>')
        {
            end += 1;
        }
        // Query: after '?', pairs split by '&' (fragment '#' ends it).
        let Some(q) = (start..end).find(|&k| s[k] == '?') else { continue };
        let mut k = q + 1;
        while k < end && s[k] != '#' {
            let pair_end = (k..end).find(|&m| s[m] == '&' || s[m] == '#').unwrap_or(end);
            if let Some(eq) = (k..pair_end).find(|&m| s[m] == '=') {
                let key: String = s[k..eq].iter().collect();
                let mut vend = pair_end;
                while vend > eq + 1 && matches!(s[vend - 1], '.' | ',' | ')' | ';') {
                    vend -= 1;
                }
                if vend - (eq + 1) >= 6 && sensitive_key(&key) {
                    out.push(Hit::new(Category::UrlToken, eq + 1..vend));
                }
            }
            k = pair_end + 1;
        }
    }
}

// -- API keys and tokens ------------------------------------------------------------------

// Minimum across all supported formats, in ASCII bytes.
const MIN_SECRET_LEN: usize = 15;

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '+')
}

/// Shannon entropy of `s` in bits per char.
pub fn entropy(s: &str) -> f64 {
    let n = s.chars().count();
    if n == 0 {
        return 0.0;
    }
    let mut counts = std::collections::HashMap::new();
    for c in s.chars() {
        *counts.entry(c).or_insert(0usize) += 1;
    }
    counts
        .values()
        .map(|&k| {
            let p = k as f64 / n as f64;
            -p * p.log2()
        })
        .sum()
}

fn rest_len(t: &str, prefix: &str) -> Option<usize> {
    t.strip_prefix(prefix).map(str::len)
}

/// Whether one whitespace-delimited token is an API key / token.
pub fn is_secret_token(t: &str) -> bool {
    let alnum = |s: &str| s.chars().filter(char::is_ascii_alphanumeric).count();
    if let Some(n) = rest_len(t, "sk-") {
        return n >= 20 && alnum(t) >= 20;
    }
    for p in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"] {
        if let Some(n) = rest_len(t, p) {
            return n >= 30;
        }
    }
    if let Some(n) = rest_len(t, "github_pat_") {
        return n >= 30;
    }
    if (t.starts_with("AKIA") || t.starts_with("ASIA"))
        && t.len() == 20
        && t.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return true;
    }
    if ["xoxb-", "xoxp-", "xoxa-", "xoxs-", "xoxr-"].iter().any(|p| t.starts_with(p)) {
        return t.len() >= MIN_SECRET_LEN;
    }
    if t.starts_with("eyJ") && t.matches('.').count() == 2 && t.len() >= 30 {
        return true;
    }
    // Generic: long, mixed letters and digits, random-looking.
    if t.len() < 32 || t.contains("://") || t.contains('.') {
        return false;
    }
    let has_digit = t.chars().any(|c| c.is_ascii_digit());
    let has_alpha = t.chars().any(|c| c.is_ascii_alphabetic());
    if !(has_digit && has_alpha) {
        return false;
    }
    let body = t.trim_end_matches('=');
    let hex = body.chars().all(|c| c.is_ascii_hexdigit());
    // Paths (a/b/c) and slugs (words-with-dashes) are not secrets.
    let words = body.split(['/', '-', '_']).filter(|w| w.len() >= 3).count();
    if body.matches('/').count() >= 3 || (body.matches('-').count() >= 3 && words >= 4 && !hex) {
        return false;
    }
    let e = entropy(body);
    if hex {
        e >= 3.0
    } else {
        e >= 3.8
    }
}

fn secrets(text: &str, s: &[char], out: &mut Vec<Hit>) {
    let mut i = 0;
    let mut byte = 0;
    while i < s.len() {
        if !is_token_char(s[i]) {
            byte += s[i].len_utf8();
            i += 1;
            continue;
        }
        let start = i;
        while i < s.len() && is_token_char(s[i]) {
            i += 1;
        }
        let mut end = i;
        while end < s.len() && s[end] == '=' {
            end += 1;
        }
        i = end;
        // Trailing sentence punctuation is not part of the token.
        let mut tend = end;
        while tend > start && matches!(s[tend - 1], '.' | ',') {
            tend -= 1;
        }
        // Token characters and '=' are ASCII. Only separators can be multibyte.
        let token = &text[byte..byte + (tend - start)];
        byte += end - start;
        if token.len() >= MIN_SECRET_LEN && is_secret_token(token) {
            out.push(Hit::new(Category::Secret, start..tend));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cats(text: &str) -> Vec<(Category, String)> {
        let chars: Vec<char> = text.chars().collect();
        detect(text, |_| true).into_iter().map(|h| (h.category, chars[h.range].iter().collect())).collect()
    }

    fn one(text: &str, c: Category, matched: &str) {
        assert_eq!(cats(text), vec![(c, matched.to_string())], "{text}");
    }

    #[test]
    fn predicate_sees_candidates_in_detector_order_before_overlap_resolution() {
        let seen = std::cell::RefCell::new(Vec::new());
        let hits = detect("0.0.0.0 192.0.2.1@example.org", |category| {
            seen.borrow_mut().push(category);
            category != Category::Email
        });
        assert_eq!(seen.into_inner(), [Category::Email, Category::IpAddress, Category::IpAddress]);
        assert_eq!(hits, [Hit::new(Category::IpAddress, 0..7), Hit::new(Category::IpAddress, 8..17)]);
    }

    #[test]
    fn minimum_lengths_and_reused_line_buffers() {
        let settings = RedactSettings::default();
        let mut detector = Detector::default();
        for (text, category) in
            [("0.0.0.0", Category::IpAddress), ("+00000000", Category::Phone), ("a@b.co", Category::Email)]
        {
            for short in ["", "文🙂", "0.0.0", "+0000000"] {
                let (chars, hits) = detector.scan(text, &settings);
                assert!(chars.iter().copied().eq(text.chars()));
                assert_eq!(hits, [Hit::new(category, 0..chars.len())]);

                // No candidates: both buffers must be clear after a hit.
                let (chars, hits) = detector.scan(short, &settings);
                assert!(chars.is_empty());
                assert!(hits.is_empty());
            }
        }
        // An @ triggers decoding even when the email scanner rejects it.
        for invalid in ["a@b.c", "a@b..co"] {
            let (chars, hits) = detector.scan(invalid, &settings);
            assert!(hits.is_empty());
            assert!(chars.iter().copied().eq(invalid.chars()));
        }
    }

    #[test]
    fn emails() {
        one("Contact: jane.doe+tag@mail.example.co.uk.", Category::Email, "jane.doe+tag@mail.example.co.uk");
        one("邮箱：张三zhang_san@qq.com谢谢", Category::Email, "zhang_san@qq.com");
        assert!(cats("@mention and user@localhost and a@b.c").is_empty());
    }

    #[test]
    fn cn_and_international_phones() {
        one("手机 13800138000", Category::Phone, "13800138000");
        one("Tel: 138 0013 8000.", Category::Phone, "138 0013 8000");
        one("call 138-0013-8000 now", Category::Phone, "138-0013-8000");
        one("+86 138 0013 8000", Category::Phone, "+86 138 0013 8000");
        one("US: +1 415-555-0123", Category::Phone, "+1 415-555-0123");
        // 12 digits / wrong prefix / embedded in a longer id.
        assert!(cats("12800138000 and 138001380001 and ID13800138000").is_empty());
    }

    #[test]
    fn id_cards_need_a_valid_checksum() {
        assert!(cn_id_valid("11010519491231002X"));
        assert!(!cn_id_valid("110105194912310021") && !cn_id_valid("11010519491331002X"));
        one("身份证号11010519491231002X", Category::IdCard, "11010519491231002X");
        // Wrong check digit: not an ID (and not a card either).
        assert!(cats("ID: 110105194912310021").is_empty());
    }

    #[test]
    fn bank_cards_need_luhn_and_a_card_prefix() {
        assert!(luhn_valid("4111111111111111") && !luhn_valid("4111111111111112") && !luhn_valid("12a"));
        one("Visa 4111 1111 1111 1111 exp", Category::BankCard, "4111 1111 1111 1111");
        one("卡号6222021234567890128", Category::BankCard, "6222021234567890128");
        one("Amex 3782 822463 10005", Category::BankCard, "3782 822463 10005");
        // Luhn-valid but a timestamp (prefix 2024) / wrong grouping.
        assert!(cats("ts 20240115123045 order 4111 11 1111 1111 1111").is_empty());
    }

    /// Append the Luhn check digit to `body`.
    fn with_check(body: &str) -> String {
        (0..10).map(|c| format!("{body}{c}")).find(|d| luhn_valid(d)).unwrap()
    }

    #[test]
    fn ungrouped_cards_need_a_network_and_a_keyword() {
        // Order number vs card keyword, same Luhn-valid Visa number.
        assert!(cats("订单号 4532015112830366").is_empty());
        one("卡号 4532015112830366", Category::BankCard, "4532015112830366");
        // Grouped: no keyword needed.
        one("4532 0151 1283 0366", Category::BankCard, "4532 0151 1283 0366");
        // Ungrouped with no keyword at all: not flagged.
        assert!(cats("4532015112830366").is_empty());
        // 19 digits, prefix 33 matches no network, even with a keyword.
        let n33 = with_check("330123456789012345");
        assert!(luhn_valid(&n33) && n33.len() == 19);
        assert!(cats(&n33).is_empty());
        assert!(cats(&format!("卡号 {n33}")).is_empty());
        // Wrong length for the network (Visa 15, Amex 16).
        let visa15 = with_check("45320151128303");
        assert!(cats(&format!("card {visa15}")).is_empty());
        let amex16 = with_check("378282246310005");
        assert!(cats(&format!("Amex {amex16}")).is_empty());
        // Keyword-backed networks.
        one("Amex 378282246310005", Category::BankCard, "378282246310005");
        one("Card No: 5555555555554444", Category::BankCard, "5555555555554444");
        let up = with_check("621700123456789012");
        one(&format!("银联卡号：{up}"), Category::BankCard, &up);
        one(&format!("信用卡 {}", with_check("356600202036050")), Category::BankCard, &with_check("356600202036050"));
    }

    #[test]
    fn card_veto_words_and_keyword_distance() {
        for t in [
            "Order #4532015112830366",
            "Tracking: 4532015112830366",
            "交易流水 6217001234567890128",
            "运单号:4532015112830366",
            "Ref 4532 0151 1283 0366",
            "txn 4532 0151 1283 0366",
            // Card word first, veto word nearer wins.
            "银行卡交易流水 4532015112830366",
        ] {
            assert!(cats(t).is_empty(), "{t}: {:?}", cats(t));
        }
        // Nearest keyword is the card word.
        one("order paid by card 4532015112830366", Category::BankCard, "4532015112830366");
        // "ref" inside a word is not a veto.
        one("preferred card 4532015112830366", Category::BankCard, "4532015112830366");
        // Keyword too far back (> 16 chars) or on another line.
        assert!(cats("card ............................ 4532015112830366").is_empty());
        assert!(cats("卡号\n4532015112830366").is_empty());
    }

    #[test]
    fn secrets_and_tokens() {
        one("OPENAI_API_KEY=sk-proj-AbCdEf1234567890GhIjKlMn", Category::Secret, "sk-proj-AbCdEf1234567890GhIjKlMn");
        one(
            "token ghp_1234567890abcdefghijABCDEFGHIJ123456",
            Category::Secret,
            "ghp_1234567890abcdefghijABCDEFGHIJ123456",
        );
        one("aws AKIAIOSFODNN7EXAMPLE", Category::Secret, "AKIAIOSFODNN7EXAMPLE");
        one("slack xoxb-123456789012-abcdefABCDEF", Category::Secret, "xoxb-123456789012-abcdefABCDEF");
        one(
            "Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.dBjftJeZ4CVPmB92K27uhbUJU1p1r_wW1gFWFOEjXk",
            Category::Secret,
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.dBjftJeZ4CVPmB92K27uhbUJU1p1r_wW1gFWFOEjXk",
        );
        one(
            "secret: 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b",
            Category::Secret,
            "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b",
        );
        one(
            "key Zm9vYmFyLXNlY3JldC1rZXktUXc4dDJ6WnBMbTNy==",
            Category::Secret,
            "Zm9vYmFyLXNlY3JldC1rZXktUXc4dDJ6WnBMbTNy==",
        );
    }

    #[test]
    fn ordinary_text_is_left_alone() {
        let benign = [
            "Version 2.4.1 released on 2024-05-01 at 10:30",
            "Lumora v0.5.0 (build 20241116) — 1,234,567 downloads",
            "/Users/jane/Library/Application/Support/Lumora/settings.toml",
            "the-quick-brown-fox-jumps-over-the-lazy-dog-again-and-again",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1",
            "Total ¥ 1999.00 · 共 3 件 · 订单 2024 1116 0001",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
        ];
        for b in benign {
            assert!(cats(b).is_empty(), "{b}: {:?}", cats(b));
        }
    }

    #[test]
    fn ipv4_addresses() {
        one("server 192.168.1.20 is up", Category::IpAddress, "192.168.1.20");
        one("ssh root@10.0.0.1", Category::IpAddress, "10.0.0.1");
        assert!(cats("v1.2.3.4 and 256.1.1.1 and 1.2.3 and 01.2.3.4 and 1.2.3.4.5").is_empty());
    }

    #[test]
    fn token_offsets_count_unicode_separators_and_trailing_punctuation() {
        let sample = "aB3cD4eF5gH6iJ7kL8mN9oP0qR1sT2uV";
        let text = format!("前🙂abc. 中文{sample}...，測試== {sample}==。");
        assert_eq!(cats(&text), vec![(Category::Secret, sample.into()), (Category::Secret, format!("{sample}=="))]);
    }

    #[test]
    fn url_query_secrets() {
        let text = "https://api.example.com/v1/files?id=42&access_token=abcDEF123456&sig=zzzzzzzz#top";
        let found = cats(text);
        assert_eq!(
            found,
            vec![(Category::UrlToken, "abcDEF123456".to_string()), (Category::UrlToken, "zzzzzzzz".to_string())]
        );
        assert!(cats("https://example.com/search?q=hello&page=2").is_empty());
    }

    #[test]
    fn categories_can_be_disabled_and_overlaps_resolve() {
        let text = "jane@example.com 13800138000";
        assert_eq!(detect(text, |c| c != Category::Email).len(), 1);
        // A JWT inside a URL query is one hit, not two.
        let url = "https://x.io/cb?token=eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.dBjftJeZ4CVPmB92K27uhbUJU1p1";
        assert_eq!(detect(url, |_| true).len(), 1);
        assert!(entropy("") == 0.0 && entropy("abab") == 1.0);
    }
}
