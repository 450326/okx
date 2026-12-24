//! Translate app labels and formatted fragments. User input and market names stay literal.
use std::collections::HashMap;
use std::sync::OnceLock;
type Table = HashMap<&'static str, [&'static str; 3]>;
fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        include_str!("../ui/messages.tsv")
            .lines()
            .filter(|s| !s.is_empty())
            .map(|line| {
                let mut cols = line.split('\t');
                let source = cols.next().unwrap();
                let translations = std::array::from_fn(|_| cols.next().expect("missing language"));
                (source, translations)
            })
            .collect()
    })
}
pub fn translate(text: &str, language: i32) -> String {
    if !(1..=3).contains(&language) || text.is_ascii() {
        return text.to_owned();
    }
    let idx = (language - 1) as usize;
    let table = table();
    if let Some(values) = table.get(text) {
        return values[idx].to_owned();
    }
    let mut out = String::with_capacity(text.len());
    // Only exact tokens are translated in interpolated strings. Preserve prices and symbols.
    let mut part = String::new();
    for c in text.chars().chain(std::iter::once('\0')) {
        if !c.is_whitespace() && c != '·' && c != '\0' {
            part.push(c);
        } else {
            if !part.is_empty() {
                out.push_str(table.get(part.as_str()).map(|tr| tr[idx]).unwrap_or(&part));
                part.clear();
            }
            if c != '\0' {
                out.push(c);
            }
        }
    }
    out
}
