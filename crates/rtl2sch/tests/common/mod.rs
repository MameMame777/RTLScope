//! 試験どうしで共有する部品。

/// 依存を足さずに、SVG が「閉じ忘れ・引用符の閉じ忘れ・生の < & が無い」ことを確かめる簡易の XML 検査。
/// タグの入れ子（開き・閉じの対応）と属性の引用符、`&` が実体参照になっていること。
pub fn check_xml(s: &str) -> Result<(), String> {
    let s = strip_prolog(s);
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut stack: Vec<String> = Vec::new();
    let mut roots = 0;
    while i < b.len() {
        if b[i] == '<' {
            let close =
                b[i + 1..].iter().position(|c| *c == '>').ok_or("unterminated tag")? + i + 1;
            // 属性の値の中の > を数えないよう、引用符の外で閉じる位置を探し直す
            let mut j = i + 1;
            let mut q: Option<char> = None;
            while j < b.len() {
                match (q, b[j]) {
                    (None, '"') => q = Some('"'),
                    (Some('"'), '"') => q = None,
                    (Some('"'), '<') => return Err(format!("raw < inside an attribute near {i}")),
                    (None, '>') => break,
                    _ => {}
                }
                j += 1;
            }
            if j >= b.len() || q.is_some() {
                return Err(format!("unterminated tag or quote near {i}"));
            }
            let _ = close;
            let tag: String = b[i + 1..j].iter().collect();
            if let Some(rest) = tag.strip_prefix('/') {
                let top = stack.pop().ok_or("closing tag without opening")?;
                if top != rest.trim() {
                    return Err(format!("mismatched </{rest}> for <{top}>"));
                }
            } else if !tag.ends_with('/') {
                let name: String = tag.chars().take_while(|c| !c.is_whitespace()).collect();
                if stack.is_empty() {
                    roots += 1;
                }
                stack.push(name);
            }
            i = j + 1;
        } else {
            if b[i] == '&' {
                let end = b[i..].iter().position(|c| *c == ';').ok_or("bare &")?;
                let ent: String = b[i..i + end + 1].iter().collect();
                // Graphviz は `-` を `&#45;` と書く（数値文字参照）
                let numeric = ent.strip_prefix("&#").is_some_and(|r| {
                    r.strip_suffix(';')
                        .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
                });
                if !numeric
                    && !["&amp;", "&lt;", "&gt;", "&quot;", "&apos;"].contains(&ent.as_str())
                {
                    return Err(format!("unknown entity {ent}"));
                }
            }
            i += 1;
        }
    }
    if !stack.is_empty() {
        return Err(format!("unclosed {stack:?}"));
    }
    if roots != 1 {
        return Err(format!("{roots} root elements"));
    }
    Ok(())
}

/// `<?xml …?>`・`<!DOCTYPE …>`・コメントを取り除く（Graphviz の SVG の頭）。
fn strip_prolog(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let end = if tail.starts_with("<?") {
            tail.find("?>").map(|e| e + 2)
        } else if tail.starts_with("<!--") {
            tail.find("-->").map(|e| e + 3)
        } else if tail.starts_with("<!DOCTYPE") {
            tail.find('>').map(|e| e + 1)
        } else {
            None
        };
        match end {
            Some(e) => rest = &tail[e..],
            None => {
                out.push('<');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}
