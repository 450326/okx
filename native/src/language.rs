//! Translate app labels and formatted fragments. User input and market names stay literal.
use std::collections::HashMap;
use std::sync::OnceLock;
type Table = HashMap<&'static str, [&'static str; 3]>;
// Missing or empty translations fall back to the source text instead of
// aborting the release build (panic = "abort") on a malformed row.
fn parse(source: &'static str) -> Table {
    let mut table = Table::new();
    for line in source.lines().filter(|s| !s.is_empty()) {
        let mut cols = line.split('\t');
        let Some(key) = cols.next() else {
            continue;
        };
        let translations =
            std::array::from_fn(|_| cols.next().filter(|value| !value.is_empty()).unwrap_or(key));
        table.insert(key, translations);
    }
    table
}
fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| parse(include_str!("../ui/messages.tsv")))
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
    // Confirmations mix full warning sentences with dynamic amounts on other lines.
    if text.contains('\n') {
        return text
            .split('\n')
            .map(|line| translate(line, language))
            .collect::<Vec<_>>()
            .join("\n");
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

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn transfer_confirmation_keeps_amounts_and_translates_full_lines() {
        assert_eq!(
            super::translate(
                "交易账户 → 资金账户\n15.25 USDT\n请核对币种和金额，提交后无法撤回。",
                1
            ),
            "Trading → Funding\n15.25 USDT\nCheck assets and amounts. Submission cannot be undone."
        );
    }

    #[test]
    fn malformed_rows_fall_back_to_source() {
        let table = parse("完成\tDone\t完了\t완료\n只有原文\n缺一列\t仅一列\t\t\n");
        assert_eq!(table["完成"], ["Done", "完了", "완료"]);
        assert_eq!(table["只有原文"], ["只有原文"; 3]);
        assert_eq!(table["缺一列"], ["仅一列", "缺一列", "缺一列"]);
    }
}
