//! Conservative, offline recognition. Return slices of the original text:
//! never follow a link, infer a currency, or change an ambiguous date.
use super::Kind;

fn prefix(s: &str, needle: &str) -> bool {
    s.get(..needle.len()).is_some_and(|v| v.eq_ignore_ascii_case(needle))
}

fn domain(host: &str) -> bool {
    if host.len() > 253 || !host.contains('.') {
        return false;
    }
    let tld = host.rsplit('.').next().unwrap_or_default();
    tld.len() >= 2
        && tld.bytes().all(|b| b.is_ascii_alphabetic())
        && host.split('.').all(|part| {
            (1..=63).contains(&part.len())
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn email(s: &str) -> Option<&str> {
    let len = s.bytes().take(65).take_while(|b| b.is_ascii_alphanumeric() || b"._%+-".contains(b)).count();
    let name = &s[..len];
    if !(1..=64).contains(&len) || name.starts_with('.') || name.ends_with('.') || name.contains("..") {
        return None;
    }
    let rest = s[len..].strip_prefix('@')?;
    let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && !".-_".contains(c)).unwrap_or(rest.len());
    let host = rest[..end].trim_end_matches('.');
    if !domain(host) || rest[end..].starts_with('@') {
        return None;
    }
    Some(&s[..len + 1 + host.len()])
}

fn link(s: &str) -> Option<&str> {
    let scheme = if prefix(s, "https://") {
        8
    } else if prefix(s, "http://") {
        7
    } else if prefix(s, "www.") {
        0
    } else {
        return None;
    };
    let end = s
        .find(|c: char| c.is_whitespace() || c.is_control() || "<>\"'`，。！？、；：（）【】《》“”‘’".contains(c))
        .unwrap_or(s.len());
    let mut value = s[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
    for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
        let excess = value.matches(close).count().saturating_sub(value.matches(open).count());
        for _ in 0..excess {
            let Some(shorter) = value.strip_suffix(close) else { break };
            value = shorter;
        }
    }
    let authority = value.get(scheme..)?.split(['/', '?', '#']).next()?;
    let host = if let Some((host, port)) = authority.rsplit_once(':') {
        port.parse::<u16>().ok()?;
        host
    } else {
        authority
    };
    if !domain(host) && host.parse::<std::net::Ipv4Addr>().is_err() {
        return None;
    }
    Some(value)
}

fn digits(s: &str) -> usize {
    s.bytes().take_while(u8::is_ascii_digit).count()
}

fn component(s: &str) -> Option<(u32, &str)> {
    let n = digits(s);
    if !(1..=2).contains(&n) {
        return None;
    }
    Some((s[..n].parse().ok()?, &s[n..]))
}

fn date(s: &str) -> Option<&str> {
    if !s.as_bytes().get(..4)?.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let year = s[..4].parse::<u32>().ok()?;
    let sep = s[4..].chars().next()?;
    if year == 0 || !matches!(sep, '-' | '/' | '.' | '年') {
        return None;
    }
    let (month, rest) = component(&s[4 + sep.len_utf8()..])?;
    let (day, rest) = component(rest.strip_prefix(if sep == '年' { '月' } else { sep })?)?;
    let rest = if sep == '年' { rest.strip_prefix('日')? } else { rest };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last = match month {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    // A comma after a complete date separates columns, even before a digit.
    if !(1..=last).contains(&day) || (!rest.starts_with(',') && continues_number(rest)) {
        return None;
    }
    Some(&s[..s.len() - rest.len()])
}

fn currency(s: &str) -> Option<&str> {
    [
        "US$",
        "HK$",
        "NT$",
        "USD",
        "EUR",
        "GBP",
        "CNY",
        "RMB",
        "JPY",
        "HKD",
        "TWD",
        "人民币",
        "人民幣",
        "$",
        "€",
        "£",
        "¥",
        "￥",
        "元",
        "圆",
        "圓",
    ]
    .into_iter()
    .find(|unit| prefix(s, unit))
}

fn continues_number(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        || (s.starts_with(['.', ',']) && s.as_bytes().get(1).is_some_and(u8::is_ascii_digit))
}

fn amount(s: &str) -> Option<&str> {
    let unsigned = s.strip_prefix(['-', '+']).unwrap_or(s);
    let unit = currency(unsigned);
    let number = if let Some(unit) = unit {
        let tail = unsigned[unit.len()..].trim_start_matches([' ', '\u{a0}']);
        if unsigned.len() == s.len() {
            tail.strip_prefix(['-', '+']).unwrap_or(tail)
        } else {
            tail
        }
    } else {
        unsigned
    };
    let mut n = digits(number);
    if n == 0 {
        return None;
    }
    let mut rest = &number[n..];
    while rest.starts_with(',') && rest.as_bytes().get(1).is_some_and(u8::is_ascii_digit) {
        if n > 3 || digits(&rest[1..]) != 3 {
            return None;
        }
        rest = &rest[4..];
        n = 3;
    }
    if rest.starts_with('.') && rest.as_bytes().get(1).is_some_and(u8::is_ascii_digit) {
        let decimals = digits(&rest[1..]);
        if decimals > 2 {
            return None;
        }
        rest = &rest[1 + decimals..];
    }
    let tail = rest.trim_start_matches([' ', '\u{a0}']);
    if let Some(suffix) = currency(tail) {
        if unit.is_none() || matches!(suffix, "元" | "圆" | "圓") {
            rest = &tail[suffix.len()..];
        }
    } else if unit.is_none() {
        return None;
    }
    (!continues_number(rest)).then(|| &s[..s.len() - rest.len()])
}

pub(super) fn entities(mut text: &str) -> impl Iterator<Item = (Kind, &str)> {
    let mut prev = None;
    let mut before = None;
    std::iter::from_fn(move || loop {
        let c = text.chars().next()?;
        let boundary = !prev.is_some_and(|p: char| p.is_ascii_alphanumeric() || p == '_' || p == '@');
        let mut found = None;
        if boundary {
            if !matches!(prev, Some('.' | '%' | '+' | '-')) {
                found = link(text).map(|v| (Kind::Link, v)).or_else(|| email(text).map(|v| (Kind::Email, v)));
            }
            let fragment = matches!(prev, Some(',' | '.')) && before.is_some_and(|p: char| p.is_ascii_digit());
            // A year can follow a comma-delimited numeric field. Keep the
            // stricter grouping check for money and dotted numeric fragments.
            if found.is_none() && c.is_ascii_digit() && (!fragment || prev == Some(',')) {
                found = date(text).map(|v| (Kind::Date, v));
            }
            if found.is_none()
                && !fragment
                && (c.is_ascii_digit() || "+-$£€¥￥".contains(c) || c.is_ascii_alphabetic() || c == '人')
            {
                found = amount(text).map(|v| (Kind::Amount, v));
            }
        }
        if let Some((kind, value)) = found {
            text = &text[value.len()..];
            before = None;
            prev = value.chars().next_back();
            return Some((kind, value));
        }
        before = prev;
        prev = Some(c);
        text = &text[c.len_utf8()..];
    })
}
