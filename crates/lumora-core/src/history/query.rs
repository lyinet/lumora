//! A disjunction of whitespace/AND groups, compiled once per search.
//! A partial or malformed expression is a literal search, so typing an
//! operator alone can never introduce an empty, match-everything branch.
use super::{browse::indexed_text, ocr_contains, query_terms, HistoryItem};
use std::ops::Range;

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Query {
    groups: Vec<Vec<String>>,
}

impl Query {
    pub(super) fn parse(input: &str) -> Self {
        let mut groups = Vec::new();
        let mut group = Vec::new();
        let mut expect_word = true;
        for token in query_terms(input) {
            if token == "and" || token == "or" {
                if expect_word {
                    return Self { groups: vec![query_terms(input)] };
                }
                if token == "or" {
                    groups.push(std::mem::take(&mut group));
                }
                expect_word = true;
            } else {
                group.push(token);
                expect_word = false;
            }
        }
        if expect_word && !input.trim().is_empty() {
            return Self { groups: vec![query_terms(input)] };
        }
        if !group.is_empty() {
            groups.push(group);
        }
        Self { groups }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub(super) fn matches(&self, item: &HistoryItem, text_only: bool) -> bool {
        if self.is_empty() {
            return !text_only || indexed_text(item).is_some();
        }
        self.groups.iter().any(|terms| matches_group(item, terms, text_only))
    }

    /// Only a conjunction can use the incremental retain path. In particular,
    /// finishing an OR branch may bring previously discarded rows back.
    pub(super) fn narrowing<'a>(&'a self, old: &Self) -> Option<&'a [String]> {
        let [new] = self.groups.as_slice() else { return None };
        let old = match old.groups.as_slice() {
            [] => return Some(new),
            [terms] => terms,
            _ => return None,
        };
        let common = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        // Compare normalized strings, since appending a letter can change final sigma.
        (common == old.len()
            || (common + 1 == old.len() && new.get(common).is_some_and(|t| t.starts_with(&old[common]))))
        .then_some(&new[common..])
    }

    pub(super) fn matched_terms<'a>(&'a self, item: &HistoryItem, text_only: bool) -> Vec<&'a str> {
        self.groups.iter().filter(|group| matches_group(item, group, text_only)).flatten().map(String::as_str).collect()
    }

    pub(super) fn snippet(&self, item: &HistoryItem, text_only: bool) -> Option<SearchSnippet> {
        let terms = self.matched_terms(item, text_only);
        if terms.is_empty() {
            return None;
        }
        if let Some(hit) = indexed_text(item).and_then(|s| excerpt(s, &terms)) {
            return Some(hit);
        }
        if text_only {
            return None;
        }
        let window = item.current_source(item.file_identity).map(|s| s.window_title.as_str());
        [&item.details.title, &item.details.note]
            .into_iter()
            .map(String::as_str)
            .chain(window)
            .chain(item.tags.iter().map(String::as_str))
            .find_map(|s| excerpt(s, &terms))
            .or_else(|| excerpt(&item.file_name_lossy(), &terms))
            .or_else(|| excerpt(&item.document.as_ref()?.file_name()?.to_string_lossy(), &terms))
    }
}

pub(super) fn matches_group(item: &HistoryItem, terms: &[String], text_only: bool) -> bool {
    if !text_only {
        return item.contains_terms(terms);
    }
    let Some(text) = indexed_text(item) else { return false };
    let mut lowered = None;
    terms.iter().rev().all(|term| ocr_contains(text, term, &mut lowered))
}

/// A short original-case string and disjoint UTF-8 byte ranges within it.
/// Only materialize this for displayed rows, never for all filtered hits.
#[derive(Clone, PartialEq, Eq)]
pub struct SearchSnippet {
    pub text: String,
    pub highlights: Vec<Range<usize>>,
}

const BEFORE: usize = 6;
const WINDOW: usize = 48;

fn excerpt(source: &str, terms: &[&str]) -> Option<SearchSnippet> {
    let lower = source.to_lowercase();
    let first = terms.iter().filter_map(|term| lower.find(term)).min()?;
    // Map full-string casing back to original scalars. İ expands to two
    // scalars, and final-sigma casing depends on surrounding characters.
    let mut offset = 0;
    let mut leading = 0usize;
    for ch in source.chars() {
        let end = offset + ch.to_lowercase().map(char::len_utf8).sum::<usize>();
        if end > first {
            break;
        }
        leading += 1;
        offset = end;
    }
    let start = leading.saturating_sub(BEFORE);
    let mut chars = source.chars();
    let mut base = 0;
    for ch in chars.by_ref().take(start) {
        base += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
    }
    let mut text = String::new();
    if start > 0 {
        text.push('…');
    }
    let mut offsets = vec![(base, text.len())];
    let mut end = base;
    for ch in chars.by_ref().take(WINDOW) {
        text.push(if ch.is_whitespace() || ch.is_control() { ' ' } else { ch });
        end += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
        offsets.push((end, text.len()));
    }
    if chars.next().is_some() {
        text.push('…');
    }

    let mut highlights: Vec<Range<usize>> = Vec::new();
    let mut through = 0;
    // Check every possible start in the bounded excerpt. This covers
    // overlapping keywords and long terms that run past the right edge.
    for pair in offsets.windows(2) {
        let (from, left) = pair[0];
        let (to, right) = pair[1];
        for (pos, _) in lower[from..to].char_indices() {
            let pos = from + pos;
            for term in terms {
                if lower[pos..].starts_with(term) {
                    through = through.max(pos + term.len());
                }
            }
        }
        if through > from {
            if let Some(prev) = highlights.last_mut().filter(|r| r.end == left) {
                prev.end = right;
            } else {
                highlights.push(left..right);
            }
        }
    }
    Some(SearchSnippet { text, highlights })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{matching_items, FileMeta, Filter, HistorySearch, ItemKind};
    use std::rc::Rc;

    fn row(name: &str, text: &str) -> HistoryItem {
        let mut row = HistoryItem::new(name.into(), ItemKind::Screenshot, FileMeta::default());
        row.ocr_text = Some(text.into());
        row
    }

    #[test]
    fn combinations_precedence_live_edits_and_text_only_agree() {
        let mut a = row("a.png", "font");
        a.details.note = "Missing".into();
        let rows = Rc::new(vec![a, row("b.png", "error"), row("c.png", "font"), row("d.png", "missing FONT")]);
        let mut search = HistorySearch::new(rows.clone(), Filter::All, "");
        for (query, hits) in [
            ("font missing", "ad"),
            ("font AND missing", "ad"),
            ("font AND missing OR", ""),
            ("font AND missing OR error", "abd"),
            ("error or missing and FONT", "abd"),
            ("missing OR missing", "ad"),
            ("missing OR font", "acd"),
            ("font", "acd"),
            ("", "abcd"),
        ] {
            search.set_query(query);
            assert_eq!(search.iter().map(|r| r.file_name().chars().next().unwrap()).collect::<String>(), hits);
            assert!(search.iter().eq(matching_items(&rows, Filter::All, query)));
            assert!(search.iter().eq(rows.iter().filter(|r| r.matches(Filter::All, query))));
        }
        search.set_query("font AND missing OR error");
        search.set_text_only(true);
        assert!(search.iter().eq([&rows[1], &rows[3]]));
        assert!(search.snippet(&rows[0]).is_none());
        search.set_query("OR");
        assert_eq!(search.len(), 1);
        search.set_query("font OR OR error");
        assert!(search.is_empty());
    }

    #[test]
    fn context_is_bounded_and_offsets_preserve_casing_unicode_and_overlaps() {
        let text = format!("{}🙂İST\n图 Ababa {}", "远".repeat(19000), "a".repeat(100));
        let item = row("a.png", &text);
        let hit = Query::parse("i AND 图 aba bab").snippet(&item, true).unwrap();
        assert!(hit.text.starts_with('…') && hit.text.ends_with('…'));
        assert!(hit.text.chars().count() <= WINDOW + 2);
        assert!(!hit.text.contains('\n'));
        assert_eq!(hit.highlights.iter().map(|r| &hit.text[r.clone()]).collect::<Vec<_>>(), ["İ", "图", "Ababa"]);
        let text = "图".repeat(100);
        let hit = excerpt(&text, &[&text]).unwrap();
        assert_eq!(hit.highlights, [0..WINDOW * 3]);
        assert_eq!(excerpt("x 尾部", &["尾部"]).unwrap().text, "x 尾部");
    }

    #[test]
    fn only_successful_branches_contribute_and_metadata_can_supply_context() {
        let mut item = row("a.png", "noise or words");
        item.details.title = "有结论".into();
        let q = Query::parse("noise absent OR 结论");
        let hit = q.snippet(&item, false).unwrap();
        assert_eq!(&hit.text[hit.highlights[0].clone()], "结论");
        assert!(q.snippet(&item, true).is_none());
        assert!(Query::parse("").snippet(&item, false).is_none());
        assert!(Query::parse("or").matches(&item, true));
    }
}
