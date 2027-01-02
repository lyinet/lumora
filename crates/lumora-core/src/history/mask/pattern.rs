//! A bounded regular expression for local OCR rules. An alternative is a
//! sequence of character tests. Track reachable character offsets together
//! so overlapping repetitions never cause recursive backtracking.
use super::Error;
use std::iter::Peekable;
use std::str::Chars;

pub(super) struct Pattern(Vec<Branch>);

struct Branch {
    start: bool,
    end: bool,
    terms: Vec<Term>,
}

struct Term {
    atom: Atom,
    min: usize,
    max: Option<usize>,
}

enum Atom {
    Literal(char),
    Any,
    Digit,
    Space,
    Word,
    Class(bool, Vec<(char, char)>),
}

impl Atom {
    fn matches(&self, c: char) -> bool {
        match self {
            Self::Literal(want) => *want == c,
            Self::Any => c != '\n',
            Self::Digit => c.is_ascii_digit(),
            Self::Space => c.is_whitespace(),
            Self::Word => c.is_alphanumeric() || c == '_',
            Self::Class(negate, ranges) => ranges.iter().any(|&(a, b)| a <= c && c <= b) != *negate,
        }
    }
}

type Input<'a> = Peekable<Chars<'a>>;

fn class_char(input: &mut Input<'_>) -> Result<char, Error> {
    match input.next() {
        Some('\\') => input.next().filter(|ch| ch.is_ascii_punctuation()).ok_or(Error::Rules),
        Some(']' | '[') | None => Err(Error::Rules),
        Some(c) => Ok(c),
    }
}

fn atom(c: char, input: &mut Input<'_>) -> Result<Atom, Error> {
    Ok(match c {
        '.' => Atom::Any,
        '\\' => match input.next() {
            Some('d') => Atom::Digit,
            Some('s') => Atom::Space,
            Some('w') => Atom::Word,
            Some(ch) if ch.is_ascii_punctuation() => Atom::Literal(ch),
            _ => return Err(Error::Rules),
        },
        '[' => {
            let negate = input.next_if_eq(&'^').is_some();
            let mut ranges = Vec::new();
            while input.next_if_eq(&']').is_none() {
                let lo = class_char(input)?;
                let hi = if input.peek() == Some(&'-') && input.clone().nth(1) != Some(']') {
                    input.next();
                    class_char(input)?
                } else {
                    lo
                };
                if hi < lo {
                    return Err(Error::Rules);
                }
                ranges.push((lo, hi));
            }
            if ranges.is_empty() {
                return Err(Error::Rules);
            }
            Atom::Class(negate, ranges)
        }
        '^' | '$' | '(' | ')' | '*' | '?' | '+' | '{' | '}' | ']' => return Err(Error::Rules),
        ch => Atom::Literal(ch),
    })
}

fn number(input: &mut Input<'_>) -> Result<usize, Error> {
    let mut value = input.next().and_then(|c| c.to_digit(10)).ok_or(Error::Rules)? as usize;
    while let Some(c) = input.next_if(char::is_ascii_digit) {
        value = value * 10 + (c as usize - '0' as usize);
        if value > 256 {
            return Err(Error::Rules);
        }
    }
    Ok(value)
}

fn repeat(input: &mut Input<'_>) -> Result<(usize, Option<usize>), Error> {
    match input.next_if(|c| matches!(c, '+' | '*' | '?' | '{')) {
        Some('+') => Ok((1, None)),
        Some('*') => Ok((0, None)),
        Some('?') => Ok((0, Some(1))),
        Some('{') => {
            let min = number(input)?;
            let max = if input.next_if_eq(&',').is_none() {
                Some(min)
            } else if input.peek() == Some(&'}') {
                None
            } else {
                Some(number(input)?)
            };
            if max.is_some_and(|n| n < min || n == 0) || input.next() != Some('}') {
                return Err(Error::Rules);
            }
            Ok((min, max))
        }
        _ => Ok((1, Some(1))),
    }
}

impl Pattern {
    pub(super) fn parse(value: &str) -> Result<Self, Error> {
        if value.chars().count() > 128 || value.chars().any(char::is_control) {
            return Err(Error::Rules);
        }
        let mut branches = Vec::new();
        let mut input = value.chars().peekable();
        loop {
            let start = input.next_if_eq(&'^').is_some();
            let mut terms = Vec::new();
            while let Some(c) = input.next_if(|c| !matches!(c, '|' | '$')) {
                let atom = atom(c, &mut input)?;
                let (min, max) = repeat(&mut input)?;
                terms.push(Term { atom, min, max });
            }
            if terms.iter().all(|t| t.min == 0) {
                return Err(Error::Rules);
            }
            let end = input.next_if_eq(&'$').is_some();
            branches.push(Branch { start, end, terms });
            match input.next() {
                Some('|') => {}
                None => break,
                _ => return Err(Error::Rules),
            }
        }
        Ok(Self(branches))
    }

    pub(super) fn matches(&self, text: &str) -> bool {
        let chars: Vec<_> = text.chars().collect();
        let mut from = vec![false; chars.len() + 1];
        let mut to = from.clone();
        let mut counts = vec![0usize; chars.len() + 2];
        for branch in &self.0 {
            from.fill(!branch.start);
            from[0] = true;
            for term in &branch.terms {
                // A valid start is reachable, lies inside the current run
                // of matching characters, and satisfies both repeat bounds.
                let mut run = 0;
                for end in 0..=chars.len() {
                    counts[end + 1] = counts[end] + usize::from(from[end]);
                    if end != 0 && !term.atom.matches(chars[end - 1]) {
                        run = end;
                    }
                    let first = run.max(end.saturating_sub(term.max.unwrap_or(end)));
                    to[end] = end >= first + term.min && counts[end - term.min + 1] != counts[first];
                }
                std::mem::swap(&mut from, &mut to);
                if !from.contains(&true) {
                    break;
                }
            }
            if from[chars.len()] || (!branch.end && from.contains(&true)) {
                return true;
            }
        }
        false
    }
}
