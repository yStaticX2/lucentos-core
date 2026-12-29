//! Startbefehle der App-Einträge: Wörter mit Leerzeichen stehen in Anführungszeichen.

/// `prog "mit Leerzeichen" x` → drei Wörter. Ein `\` gilt nur zwischen Anführungszeichen.
pub fn split(s: &str) -> Vec<String> {
    let mut v = Vec::new();
    let mut word: Option<String> = None;
    let mut quoted = false;
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            '\\' if quoted => word.get_or_insert_default().extend(it.next()),
            c if c.is_whitespace() && !quoted => v.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    v.extend(word);
    v
}

/// Gegenstück zu [`split`]
pub fn join<S: AsRef<str>>(words: &[S]) -> String {
    let quote = |w: &S| {
        let w = w.as_ref();
        if !w.is_empty() && !w.contains(|c: char| c.is_whitespace() || c == '"') {
            return w.to_string();
        }
        format!("\"{}\"", w.replace('\\', "\\\\").replace('"', "\\\""))
    };
    words.iter().map(quote).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hin_und_zurueck() {
        assert_eq!(split("/bin/lucent-files  a"), ["/bin/lucent-files", "a"]);
        assert_eq!(split(r#""/opt/x y/z" --uri="a b" C:\w"#), ["/opt/x y/z", "--uri=a b", r"C:\w"]);
        assert!(split("  ").is_empty());
        for w in [vec!["a", "1.21.10 Fabric"], vec!["", r#"sag "hallo""#], vec![r"C:\Spiele neu\x.exe", r"C:\w", "ü"]] {
            assert_eq!(split(&join(&w)), w);
        }
    }
}
