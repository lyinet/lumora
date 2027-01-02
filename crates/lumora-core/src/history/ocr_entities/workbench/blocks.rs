//! Structural cues from OCR text only. Never execute code or formulas.

fn fence(line: &str) -> Option<&str> {
    let line = line.trim();
    let marker = line.chars().next()?;
    if !matches!(marker, '\x60' | '~') {
        return None;
    }
    let info = line.trim_start_matches(marker);
    let width = line.len() - info.len();
    (width >= 3 && !info.contains(marker)).then_some(&line[..width])
}

fn statement(s: &str) -> bool {
    let named = |prefixes: &[&str]| prefixes.iter().any(|p| s.starts_with(p));
    if named(&["def ", "async def ", "fn ", "pub fn ", "function ", "async function ", "func "]) {
        return s.contains('(') && s.contains(')');
    }
    if named(&["if ", "for ", "while ", "class "]) && s.ends_with(['{', ':']) {
        return true;
    }
    if named(&["let ", "const ", "var ", "static ", "val "]) && s.contains('=') {
        return true;
    }
    if let Some((name, _)) = s.split_once('(') {
        if !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "_:.!".contains(c))
            && (s.ends_with(");") || s.ends_with(')') && named(&["print(", "console.", "println!", "log."]))
        {
            return true;
        }
    }
    s.ends_with(';') && (s.contains(" = ") || s.starts_with("return ") || s.starts_with("use "))
}

/// Prefer paired Markdown fences. For unfenced snippets, require a
/// recognizable statement before accepting indentation or closing braces.
pub(super) fn code(lines: &[&str]) -> Option<(String, usize)> {
    let first = lines[0].trim();
    if let Some(open) = fence(first) {
        let end = lines[1..].iter().position(|line| {
            let close = line.trim();
            close.starts_with(open) && close.trim_start_matches(open.as_bytes()[0] as char).is_empty()
        })? + 1;
        return Some((lines[1..end].join("\n"), end + 1));
    }
    if !statement(first) {
        return None;
    }
    let mut end = 1;
    let mut nested = first.ends_with(['{', ':']);
    for &line in &lines[1..] {
        let s = line.trim();
        if s.is_empty() || fence(s).is_some() {
            break;
        }
        if !(statement(s)
            || matches!(s, "}" | "};" | "});" | "else:" | "} else {")
            || nested && (line.starts_with(char::is_whitespace) || s.starts_with("return ") || s.ends_with(';')))
        {
            break;
        }
        nested = s.ends_with(['{', ':']) || nested && !s.starts_with('}');
        end += 1;
    }
    Some((lines[..end].join("\n"), end))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Columns {
    Tabs,
    Pipes,
    Spaces(usize),
    Commas(usize),
}

/// Require matching separators on consecutive lines. Ordinary word spaces,
/// a lone pipe in prose and thousands separators aren't sufficient evidence.
pub(super) fn columns(line: &str) -> Option<Columns> {
    if line.contains('\t') {
        return Some(Columns::Tabs);
    }
    if line.trim_matches(['|', '｜']).contains(['|', '｜']) && !line.contains("||") {
        return Some(Columns::Pipes);
    }
    let fields = line.split("  ").filter(|v| !v.trim().is_empty()).count();
    if fields >= 2 {
        return Some(Columns::Spaces(fields));
    }
    // Only simple comma-delimited rows. Avoid quoted fields, ordinary
    // two-clause sentences, and grouped numbers such as USD 1,200,000.
    let mut cells = line.split([',', '，']);
    let first = cells.next()?;
    let mut count = 1;
    let mut grouped = first.ends_with(|c: char| c.is_ascii_digit());
    for cell in cells {
        if cell.trim().is_empty() || cell.contains('"') {
            return None;
        }
        grouped &= cell.bytes().take_while(u8::is_ascii_digit).count() == 3;
        count += 1;
    }
    (count >= 3 && !grouped && !first.contains('"')).then_some(Columns::Commas(count))
}

pub(super) fn divider(line: &str) -> bool {
    line.contains("---") && line.chars().all(|c| c.is_whitespace() || "-:|｜".contains(c))
}
