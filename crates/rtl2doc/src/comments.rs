//! ソースのポート宣言の行末コメント（なければ直前の行のコメント）を読む。Python 版の `port_comments` と同じ規則。

use std::collections::BTreeMap;

/// モジュール名 → (ポート名 → 説明)。
pub type PortComments = BTreeMap<String, BTreeMap<String, String>>;

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// 行頭の空白を除いたあと、`kw` で始まり、そのあとが語の一部でなければ残りを返す。
fn after_keyword<'a>(code: &'a str, kw: &str) -> Option<&'a str> {
    let rest = code.trim_start().strip_prefix(kw)?;
    match rest.chars().next() {
        Some(c) if is_word(c) => None,
        _ => Some(rest),
    }
}

/// `[...]` を空白にする（入れ子は数えない。Python 版の `\[[^\]]*\]` と同じ）。
fn strip_brackets(s: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in s.chars() {
        match (inside, c) {
            (false, '[') => {
                inside = true;
                out.push(' ');
            }
            (true, ']') => inside = false,
            (true, _) => {}
            (false, _) => out.push(c),
        }
    }
    out
}

/// 識別子（`[A-Za-z_]\w*`）を順に取り出す。
fn identifiers(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if cur.is_empty() {
            if c.is_ascii_alphabetic() || c == '_' {
                cur.push(c);
            }
        } else if c.is_ascii_alphanumeric() || c == '_' {
            cur.push(c);
        } else {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `module 名前` の行からモジュール名。
fn module_name(line: &str) -> Option<String> {
    let rest = after_keyword(line, "module")?;
    // `\s+` が要る（`module(` は対象外）
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let name: String = rest.trim_start().chars().take_while(|c| is_word(*c)).collect();
    (!name.is_empty()).then_some(name)
}

/// 1 つのソースの文字列から読んで、`into` に足す。
pub fn read_source(text: &str, into: &mut PortComments) {
    let mut module: Option<String> = None;
    let mut prev: Option<String> = None;
    for line in text.lines() {
        if let Some(name) = module_name(line) {
            module = Some(name);
            prev = None;
            continue;
        }
        let Some(m) = &module else { continue };
        let (code, cmt) = match line.split_once("//") {
            Some((c, t)) => (c, t.trim()),
            None => (line, ""),
        };
        let port_body = ["input", "output", "inout"].iter().find_map(|kw| after_keyword(code, kw));
        if let Some(body) = port_body {
            let body = strip_brackets(body);
            let names: Vec<String> = identifiers(&body)
                .into_iter()
                .filter(|w| {
                    !matches!(w.as_str(), "logic" | "wire" | "reg" | "signed" | "unsigned" | "var")
                })
                .collect();
            let text = if cmt.is_empty() { prev.clone() } else { Some(cmt.to_string()) };
            if let Some(text) = text.filter(|t| !t.is_empty()) {
                let entry = into.entry(m.clone()).or_default();
                for nm in names {
                    entry.insert(nm, text.clone());
                }
            }
            prev = None;
        } else if code.trim().is_empty() && !cmt.is_empty() {
            prev = Some(cmt.to_string());
        } else {
            prev = None;
        }
    }
}

/// ファイルの内容の並びから読む（あとのファイルのものが勝つ）。
pub fn read_sources<'a>(texts: impl IntoIterator<Item = &'a str>) -> PortComments {
    let mut out = PortComments::new();
    for t in texts {
        read_source(t, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_and_preceding_comments() {
        let src = "module m (\n  input logic clk, rst_n,   // クロックとリセット\n  // データ入力\n  input logic [7:0] din,\n  output logic dout\n);\n";
        let c = read_sources([src]);
        let m = &c["m"];
        assert_eq!(m["clk"], "クロックとリセット");
        assert_eq!(m["rst_n"], "クロックとリセット");
        assert_eq!(m["din"], "データ入力");
        assert!(!m.contains_key("dout"));
    }

    #[test]
    fn words_that_only_start_like_keywords_are_not_ports() {
        let src = "module m;\n  input_valid_r <= 1; // x\n  output_en = 0;\nendmodule\n";
        assert!(read_sources([src]).is_empty());
    }
}
