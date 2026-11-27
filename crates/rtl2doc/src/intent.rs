//! 設計意図のファイル（`<top>.intent.md`）。人が書く。rtl2doc は読むだけで、足りない節を末尾に足す以外は 1 文字も変えない。
//!
//! 節の区切りは行頭の `## `（そのあとに見出し 1 文字以上）だけ。CRLF でも読める。

use indexmap::IndexMap;

/// 未記入の印。
pub const UNWRITTEN: &str = "（未記入）";

/// ファイルの頭のコメント（雛形を作るときだけ書く）。
const HEAD_COMMENT: &str = "<!-- この欄だけは人が書く。「なぜこう設計したか」を書く。見出し（## 機能名）は、設計書の各章にこの欄を差し込むときの目印なので変えない。 -->";

/// 読んだ設計意図。節の見出し → 本文（前後の空白を除いたもの）。並びはファイルに書かれた順。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Intent {
    /// 節（同じ見出しが 2 つあれば、あとのものが勝つ。位置は最初のまま）
    pub sections: IndexMap<String, String>,
}

impl Intent {
    /// 本文から読む。`## ` で始まる行が節の始まり。最初の節より前（`# 題` やコメント）は読み飛ばす。
    ///
    /// - 先頭の BOM は見出しの判定で無視する（本文は変えない）。
    /// - コードの囲い（行頭が ``` か `~~~`）の中の `## ` は見出しと見なさない。
    /// - 空白だけの見出し（`##   `）は節にしない（前の節の本文）。
    pub fn parse(text: &str) -> Intent {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut raw: IndexMap<String, Vec<&str>> = IndexMap::new();
        let mut cur: Option<String> = None;
        let mut fence: Option<(char, usize)> = None;
        for line in text.lines() {
            // コードの囲いの中か（開く行と閉じる行そのものは本文）
            if let Some((ch, len)) = fence {
                let n = line.chars().take_while(|&c| c == ch).count();
                if n >= len && line.chars().skip(n).all(char::is_whitespace) {
                    fence = None;
                }
                if let Some(v) = cur.as_ref().and_then(|c| raw.get_mut(c)) {
                    v.push(line);
                }
                continue;
            }
            if let Some(ch) = line.chars().next().filter(|&c| c == '`' || c == '~') {
                let n = line.chars().take_while(|&c| c == ch).count();
                // バッククォートの囲いは、同じ行にバッククォートが続かない（コードスパンではない）ときだけ
                if n >= 3 && !(ch == '`' && line.chars().skip(n).any(|c| c == '`')) {
                    fence = Some((ch, n));
                    if let Some(v) = cur.as_ref().and_then(|c| raw.get_mut(c)) {
                        v.push(line);
                    }
                    continue;
                }
            }
            if let Some(name) = line.strip_prefix("## ").map(str::trim).filter(|n| !n.is_empty()) {
                let name = name.to_string();
                raw.insert(name.clone(), Vec::new());
                cur = Some(name);
            } else if let Some(v) = cur.as_ref().and_then(|c| raw.get_mut(c)) {
                v.push(line);
            }
        }
        Intent {
            sections: raw.into_iter().map(|(k, v)| (k, v.join("\n").trim().to_string())).collect(),
        }
    }

    /// 節の本文。無ければ `（未記入）`。
    pub fn get(&self, key: &str) -> &str {
        self.sections.get(key).map_or(UNWRITTEN, String::as_str)
    }
}

/// 要る節（`全体` と各機能）のうち、ファイルに無いもの。
pub fn missing_keys<'a>(intent: &Intent, keys: &'a [String]) -> Vec<&'a String> {
    keys.iter().filter(|k| !intent.sections.contains_key(k.as_str())).collect()
}

/// 設計意図のファイルの新しい中身。
///
/// - `current` が `None`（ファイルが無い）: 雛形（題・頭のコメント・全部の節が `（未記入）`）。
/// - 足りない節が無い: `None`（ファイルを書かない）。
/// - 足りない節がある: いまの中身の**末尾に**、足りない節（`## 機能名` と `（未記入）`）を足したもの。いまの中身は 1 文字も変えない。
///   いまの中身が CRLF なら、足す行も CRLF にする。
pub fn updated(top: &str, current: Option<&str>, keys: &[String]) -> Option<String> {
    match current {
        None => {
            let mut s = format!("# {top} 設計意図\n\n{HEAD_COMMENT}\n\n");
            for k in keys {
                s.push_str(&format!("## {k}\n\n{UNWRITTEN}\n\n"));
            }
            Some(s)
        }
        Some(text) => {
            let intent = Intent::parse(text);
            let missing = missing_keys(&intent, keys);
            if missing.is_empty() {
                return None;
            }
            let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
            let mut out = text.to_string();
            // 区切り：最後の行を改行で終え、空行を 1 つ置く（いまある文字は変えず、足すだけ）
            if !out.is_empty() && !out.ends_with('\n') {
                out.push_str(nl);
            }
            if !out.is_empty() && !out.ends_with("\n\n") && !out.ends_with("\n\r\n") {
                out.push_str(nl);
            }
            for k in missing {
                out.push_str(&format!("## {k}{nl}{nl}{UNWRITTEN}{nl}{nl}"));
            }
            Some(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn template_matches_the_sample_layout() {
        let s = updated("axis_proc", None, &keys(&["全体", "u_ctrl"])).unwrap();
        assert!(s.starts_with("# axis_proc 設計意図\n\n<!-- この欄だけは人が書く。"));
        assert!(s.ends_with("## 全体\n\n（未記入）\n\n## u_ctrl\n\n（未記入）\n\n"));
    }

    #[test]
    fn existing_text_is_kept_and_only_missing_sections_are_added() {
        let cur = "# t\n\n## 全体\n\n人が書いた。\n  字下げ\n\n## u_a\n本文";
        let s = updated("t", Some(cur), &keys(&["全体", "u_a", "u_b"])).unwrap();
        assert!(s.starts_with(cur));
        assert_eq!(&s[cur.len()..], "\n\n## u_b\n\n（未記入）\n\n");
        // 足りなければ書かない
        assert!(updated("t", Some(&s), &keys(&["全体", "u_a", "u_b"])).is_none());
    }

    #[test]
    fn crlf_is_read_and_kept() {
        let cur = "# t\r\n\r\n## 全体\r\n\r\n説明\r\n";
        let it = Intent::parse(cur);
        assert_eq!(it.get("全体"), "説明");
        let s = updated("t", Some(cur), &keys(&["全体", "x"])).unwrap();
        assert!(s.starts_with(cur));
        assert_eq!(&s[cur.len()..], "\r\n## x\r\n\r\n（未記入）\r\n\r\n");
    }

    #[test]
    fn bom_fences_and_blank_headings() {
        // BOM（先頭の `## 全体` が見出しとして読める。本文は変えない）
        let with_bom = "\u{feff}## 全体\n説明\n";
        assert_eq!(Intent::parse(with_bom).get("全体"), "説明");
        assert!(updated("t", Some(with_bom), &keys(&["全体"])).is_none());
        // コードの囲いの中の見出しは節にしない（閉じない囲いは最後まで続く）
        let fenced = "## 全体\n```\n## 見出しではない\n```\n## 次\n~~~\n## x\n~~~\n## 戻る\n```\n## 閉じない囲いの中\n";
        let it = Intent::parse(fenced);
        assert_eq!(
            it.sections.keys().map(String::as_str).collect::<Vec<_>>(),
            ["全体", "次", "戻る"]
        );
        assert!(it.get("全体").contains("## 見出しではない") && it.get("次").contains("## x"));
        assert!(it.get("戻る").contains("## 閉じない囲いの中"));
        // 囲いは同じ種類の記号で閉じる
        let mixed = Intent::parse("## a\n```\n~~~\n## x\n```\n## b\n");
        assert_eq!(mixed.sections.keys().map(String::as_str).collect::<Vec<_>>(), ["a", "b"]);
        // 空白だけの見出しは節にしない
        let blank = Intent::parse("## 全体\n本文\n##   \n続き\n");
        assert_eq!(blank.sections.len(), 1);
        assert_eq!(blank.get("全体"), "本文\n##   \n続き");
    }

    #[test]
    fn sub_headings_do_not_split() {
        let it = Intent::parse("## 全体\n### 小見出し\n本文\n## x\n");
        assert_eq!(it.get("全体"), "### 小見出し\n本文");
        assert_eq!(it.get("x"), "");
        assert_eq!(it.get("無い"), UNWRITTEN);
    }
}
