//! Markdown に出す文字の扱い：RTL 由来の文字（コメント・信号名・機能名・状態名）を、Markdown として文字どおりに出す
//! エスケープと、長い名前の並びを読める長さにまとめる関数。
//!
//! 人が書く設計意図の文は、ここを通さずそのまま入れる。

use std::collections::BTreeMap;

/// RTL 由来の文字を、Markdown（CommonMark ＋ GFM。アプリは remark-gfm で描く）として文字どおりに出るようにエスケープする。
///
/// `index.md` は生の文字でも読まれ、git の差分にも出るので、ふつうの名前や式（`u_dp.l_r[0]`・`a&b`・`cnt<3'd3`）は
/// そのまま出し、Markdown として解釈されうる所だけ `\` を付ける：
///
/// - いつも：`\`・`*`・`` ` ``・`~`（単一の `~x~` も取り消し線になる）・`|`（表のセルを割る）・`@`（メールの自動リンク）。
/// - `_`：語の端（前か後ろが英数字でない）のときだけ。語の中（`u_dp.mul_r`）は強調にならない。
/// - `[`：直後が `^` のとき（脚注 `[^1]`）。`]`：直後が `(`・`[`・`:` のとき（リンク・参照・定義になりうる形）。
/// - `&`：実体参照の形（`&amp;`・`&#35;`）のとき。`<`：直後が英字・`/`・`!`・`?` のとき（タグ・自動リンク）。
///   `>` はセル・見出し・箇条書きの途中では引用にならないので、そのまま。
/// - 自動リンク：`http://`・`https://` の `:`、語の頭の `www.` の `.`。
/// - 改行は空白にする（表の 1 行が崩れないように）。
///
/// 行の頭に来るのは、いつも道具が決めた文字（`| `・`- ⚠ `・`### 3. `・`# `）のあとなので、ブロックの記号（`#`・`-`・`1.`）は考えない。
pub(crate) fn esc(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let at = |i: usize| chars.get(i).copied();
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let mut out = String::with_capacity(s.len() + 4);
    for (i, &c) in chars.iter().enumerate() {
        let escape = match c {
            '\n' | '\r' => {
                out.push(' ');
                continue;
            }
            '\\' | '*' | '`' | '~' | '|' | '@' => true,
            '_' => !(i > 0 && word(at(i - 1)) && word(at(i + 1))),
            '[' => at(i + 1) == Some('^'),
            ']' => matches!(at(i + 1), Some('(' | '[' | ':')),
            '&' => {
                // `&` ＋ 英数字か `#` の並び ＋ `;`
                let run = chars[i + 1..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphanumeric() || **c == '#')
                    .count();
                run > 0 && at(i + 1 + run) == Some(';')
            }
            '<' => {
                at(i + 1).is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '/' | '!' | '?'))
            }
            ':' => {
                let head: String =
                    chars[..i].iter().rev().take(5).rev().collect::<String>().to_ascii_lowercase();
                (head.ends_with("http") || head.ends_with("https"))
                    && at(i + 1) == Some('/')
                    && at(i + 2) == Some('/')
            }
            '.' => {
                let head: String =
                    chars[..i].iter().rev().take(3).rev().collect::<String>().to_ascii_lowercase();
                head == "www" && !(i > 3 && word(at(i - 4)))
            }
            _ => false,
        };
        if escape {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// バッククォートで囲んだコードの文字。中に `` ` `` があれば、囲いを増やす（中の最長の連なりより 1 つ長く）。
/// 先頭・末尾が `` ` `` なら、囲いと混ざらないよう空白を 1 つずつ挟む。
pub(crate) fn code_span(s: &str) -> String {
    let s: String = s.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
    let mut longest = 0usize;
    let mut run = 0usize;
    for c in s.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    let fence = "`".repeat(longest + 1);
    if s.starts_with('`') || s.ends_with('`') {
        format!("{fence} {s} {fence}")
    } else {
        format!("{fence}{s}{fence}")
    }
}

/// `base[i]` の形の名前を `(base, i)` に分ける。
fn split_index(n: &str) -> Option<(&str, usize)> {
    let body = n.strip_suffix(']')?;
    let (base, idx) = body.rsplit_once('[')?;
    if base.is_empty() || idx.is_empty() || !idx.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((base, idx.parse().ok()?))
}

/// 1 ビットずつに分かれた名前（`ecur_q[0]`…`ecur_q[3]`）を、連続する添字だけ `ecur_q[3:0]` にまとめる。
/// 重複は 1 つにする。並びは、名前（`base`）の昇順で、同じ名前の中は添字の昇順。添字の無い名前はそのまま（昇順に混ぜる）。
pub(crate) fn squeeze(names: impl IntoIterator<Item = String>) -> Vec<String> {
    // (base, 添字の有無) → 添字（昇順）。添字の無い名前は base に名前そのもの
    let mut groups: BTreeMap<(String, bool), std::collections::BTreeSet<usize>> = BTreeMap::new();
    for n in names {
        match split_index(&n) {
            Some((base, i)) => {
                groups.entry((base.to_string(), true)).or_default().insert(i);
            }
            None => {
                groups.entry((n, false)).or_default();
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    for ((base, indexed), idxs) in groups {
        if !indexed {
            out.push(base);
            continue;
        }
        let v: Vec<usize> = idxs.into_iter().collect();
        let mut k = 0;
        while k < v.len() {
            let mut e = k;
            while e + 1 < v.len() && v[e + 1] == v[e] + 1 {
                e += 1;
            }
            if e > k {
                out.push(format!("{base}[{}:{}]", v[e], v[k]));
            } else {
                out.push(format!("{base}[{}]", v[k]));
            }
            k = e + 1;
        }
    }
    out
}

/// 名前の並びを `, ` でつなぐ。`max` 個を超えたら、先頭の `max` 個のあとに「ほか N 個」を付ける。
pub(crate) fn limited(items: &[String], max: usize) -> String {
    if items.len() <= max {
        return items.join(", ");
    }
    format!("{} ほか {} 個", items[..max].join(", "), items.len() - max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_markdown_could_read_is_escaped() {
        // ふつうの名前・式はそのまま
        for plain in [
            "u_dp.l_r[0]",
            "q[3:0]",
            "u_dp.mul_r",
            "a&b",
            "v2 & !(cnt==3'd3)",
            "cnt<3'd3",
            "a < b",
            "x > y",
            "a[1]",
            "日本_語",
            "rst_n",
            "A->B",
            "a=b",
        ] {
            assert_eq!(esc(plain), plain, "{plain}");
        }
        // 常に
        assert_eq!(esc("a|b"), "a\\|b");
        assert_eq!(esc("a\\|b"), "a\\\\\\|b");
        assert_eq!(esc("*in* `code` ~z~ ~~z~~"), "\\*in\\* \\`code\\` \\~z\\~ \\~\\~z\\~\\~");
        assert_eq!(esc("a@b.c"), "a\\@b.c");
        // 語の端の `_`
        assert_eq!(esc("_x_ __y__"), "\\_x\\_ \\_\\_y\\_\\_");
        assert_eq!(esc("a__b"), "a\\_\\_b");
        // タグ・実体参照・リンク・参照・脚注
        assert_eq!(
            esc("<script>alert(1)</script> <b> <enable> </x> <!-- <?x"),
            "\\<script>alert(1)\\</script> \\<b> \\<enable> \\</x> \\<!-- \\<?x"
        );
        assert_eq!(esc("&amp; &#35; &lt;"), "\\&amp; \\&#35; \\&lt;");
        assert_eq!(esc("x](y) [a](b) x][r] [a]: d"), "x\\](y) [a\\](b) x\\][r] [a\\]: d");
        assert_eq!(esc("[^1]"), "\\[^1]");
        // 自動リンク
        assert_eq!(
            esc("http://x https://y HTTP://z www.a.b awww.c"),
            "http\\://x https\\://y HTTP\\://z www\\.a.b awww.c"
        );
        assert_eq!(esc("a\nb"), "a b");
    }

    #[test]
    fn code_spans_grow_their_fence() {
        assert_eq!(code_span("st==RUN"), "`st==RUN`");
        assert_eq!(code_span("a`b"), "``a`b``");
        assert_eq!(code_span("a``b`c"), "```a``b`c```");
        assert_eq!(code_span("`a"), "`` `a ``");
    }

    #[test]
    fn single_bits_are_squeezed_when_consecutive() {
        let v = |a: &[&str]| squeeze(a.iter().map(|s| s.to_string()));
        assert_eq!(v(&["ecur_q[3]", "ecur_q[0]", "ecur_q[2]", "ecur_q[1]"]), ["ecur_q[3:0]"]);
        assert_eq!(
            v(&["r[0]", "r[1]", "r[3]", "x", "r[10]", "r[11]"]),
            ["r[1:0]", "r[3]", "r[11:10]", "x"]
        );
        assert_eq!(v(&["a", "a", "b[1]"]), ["a", "b[1]"]);
        assert_eq!(v(&["u_x.r[1:0]", "u_x.r[2]"]), ["u_x.r[2]", "u_x.r[1:0]"]);
    }

    #[test]
    fn long_lists_are_cut() {
        let items: Vec<String> = (0..15).map(|i| format!("n{i}")).collect();
        assert_eq!(
            limited(&items, 12),
            "n0, n1, n2, n3, n4, n5, n6, n7, n8, n9, n10, n11 ほか 3 個"
        );
        assert_eq!(limited(&items[..12], 12), items[..12].join(", "));
    }
}
