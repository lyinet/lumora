//! Compare indexed OCR by whole lines. The output borrows the two captures.
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Context,
    Removed,
    Added,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Line<'a> {
    pub change: Change,
    pub text: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Comparison<'a> {
    Single,
    Missing { earlier: bool, later: bool },
    Unchanged,
    Lines(Vec<Line<'a>>),
}

pub fn compare<'a>(earlier: Option<&'a str>, later: Option<&'a str>) -> Comparison<'a> {
    let text = |value: &&str| !value.trim().is_empty();
    let (a, b) = (earlier.filter(text), later.filter(text));
    let (Some(a), Some(b)) = (a, b) else {
        return Comparison::Missing { earlier: a.is_none(), later: b.is_none() };
    };
    // Ignore the line-ending convention and a single terminal newline.
    // Indentation, repeated lines, case and interior blank lines are significant.
    let a = lines(a);
    let b = lines(b);
    if a == b {
        return Comparison::Unchanged;
    }
    let mut output = Vec::with_capacity(a.len() + b.len());
    align(&a, &b, &mut output);
    Comparison::Lines(output)
}

fn lines(text: &str) -> Vec<&str> {
    text.strip_suffix('\r').unwrap_or(text).lines().flat_map(|line| line.split('\r')).collect()
}

fn emit<'a>(out: &mut Vec<Line<'a>>, input: &[&'a str], change: Change) {
    out.extend(input.iter().map(|&text| Line { change, text }));
}

// Hirschberg's split recovers an exact longest common subsequence without
// keeping a quadratic matrix. Emit deletions before insertions in a hunk.
fn align<'a>(a: &[&'a str], b: &[&'a str], out: &mut Vec<Line<'a>>) {
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    emit(out, &a[..prefix], Change::Context);
    let (a, b) = (&a[prefix..], &b[prefix..]);
    let suffix = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count();
    let (a, tail) = a.split_at(a.len() - suffix);
    let b = &b[..b.len() - suffix];
    if a.len() <= 1 || b.is_empty() {
        if let Some(i) = b.iter().position(|line| Some(line) == a.first()) {
            emit(out, &b[..i], Change::Added);
            emit(out, a, Change::Context);
            emit(out, &b[i + 1..], Change::Added);
        } else {
            emit(out, a, Change::Removed);
            emit(out, b, Change::Added);
        }
    } else {
        let (left, right) = a.split_at(a.len() / 2);
        let split = midpoint(left, right, b);
        align(left, &b[..split], out);
        align(right, &b[split..], out);
    }
    emit(out, tail, Change::Context);
}

fn midpoint(left: &[&str], right: &[&str], b: &[&str]) -> usize {
    let forward = lengths(left, b, false);
    let backward = lengths(right, b, true);
    // Prefer the earliest boundary on a tie, so removed lines appear first.
    (0..=b.len()).rev().max_by_key(|&i| forward[i] + backward[b.len() - i]).unwrap()
}

/// Prefix LCS lengths. Bit j records a one-step increase between columns
/// j and j+1. Even a capture full of short, repeated lines needs only one
/// bit per column for the active row. Store just the nonempty match words.
fn lengths(a: &[&str], b: &[&str], reverse: bool) -> Vec<usize> {
    let index = |i: usize, n: usize| if reverse { n - 1 - i } else { i };
    let mut masks = HashMap::<&str, Vec<(usize, u64)>>::new();
    for j in 0..b.len() {
        let mask = masks.entry(b[index(j, b.len())]).or_default();
        let word = j / 64;
        if mask.last().map(|p| p.0) != Some(word) {
            mask.push((word, 0));
        }
        mask.last_mut().unwrap().1 |= 1 << (j % 64);
    }
    let mut row = vec![0u64; b.len().div_ceil(64)];
    for i in 0..a.len() {
        let Some(mask) = masks.get(a[index(i, a.len())]) else { continue };
        let mut matches = mask.iter().peekable();
        // Bit-vector LCS recurrence over multiple words, low bits first.
        // X = row | matches, Y = (row << 1) | 1, row = X & !(X - Y).
        let (mut shift, mut borrow) = (1, false);
        for (word, bits) in row.iter_mut().enumerate() {
            let matching = matches.next_if(|p| p.0 == word).map_or(0, |p| p.1);
            let x = *bits | matching;
            let y = (*bits << 1) | shift;
            shift = *bits >> 63;
            let (delta, first) = x.overflowing_sub(y);
            let (delta, second) = delta.overflowing_sub(u64::from(borrow));
            borrow = first || second;
            *bits = x & !delta;
        }
    }
    let mut scores = Vec::with_capacity(b.len() + 1);
    scores.push(0);
    for j in 0..b.len() {
        scores.push(scores[j] + ((row[j / 64] >> (j % 64)) & 1) as usize);
    }
    scores
}
