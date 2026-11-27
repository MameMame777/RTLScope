//! 置き場所の書き方。出力（理由・警告・図の `data-loc`・ツールチップ）に、この PC の絶対パスを残さないための直し。
//!
//! Decision Hub の `dh-rtl`（`lib.rs` の `rel`・`scrub_root`・`rel_inside`・`relativize_locs`）からの移植。

use std::path::Path;

/// `root` からの相対パス（`/` 区切り）。外のものは、そのままのパス
pub fn rel(root: &Path, path: &Path) -> String {
    let p = path.strip_prefix(root).unwrap_or(path);
    p.to_string_lossy().replace('\\', "/")
}

/// 文の中の `root` の絶対パスを、`root` からの相対パスにする。`root` 自身は `.` に。
/// `\\?\` 付きの書き方・`/` 区切りの書き方も同じに直す
pub fn scrub_root(text: &str, root: &Path) -> String {
    let plain = root.to_string_lossy().to_string();
    let bare = plain.strip_prefix(r"\\?\").unwrap_or(&plain).to_string();
    let mut forms: Vec<String> = Vec::new();
    for raw in [plain.as_str(), bare.as_str()] {
        for f in [raw.replace('\\', "/"), raw.to_string(), raw.replace('/', "\\")] {
            let f = f.trim_end_matches(['/', '\\']).to_string();
            if !f.is_empty() && !forms.contains(&f) {
                forms.push(f);
            }
        }
    }
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    let mut out = text.to_string();
    for f in forms {
        for sep in ["/", "\\"] {
            out = out.replace(&format!(r"\\?\{f}{sep}"), "").replace(&format!("{f}{sep}"), "");
        }
        out = out.replace(&format!(r"\\?\{f}"), ".").replace(&f, ".");
    }
    out
}

/// `file`（`/` か `\` 区切り。絶対でも相対でも）を、`root` からの相対パス（`/` 区切り）にする。
/// 相対ならそのまま（`./` は外す）。絶対で `root` の中ならそこからの相対。`root` の外・`..` を含む・空は `None`
pub fn rel_inside(root: &Path, file: &str) -> Option<String> {
    let file = file.replace('\\', "/");
    let file = file.strip_prefix("./").unwrap_or(&file);
    let is_abs = Path::new(file).is_absolute()
        || file.starts_with('/')
        || file.as_bytes().get(1) == Some(&b':');
    if !is_abs {
        return if file.split('/').any(|c| c == "..") || file.is_empty() {
            None
        } else {
            Some(file.to_string())
        };
    }
    let root_s = root.to_string_lossy().replace('\\', "/");
    let root_s = root_s.strip_prefix("//?/").unwrap_or(&root_s).trim_end_matches('/').to_string();
    let file_s = file.strip_prefix("//?/").unwrap_or(file);
    // Windows はドライブ文字・大文字小文字を区別しない
    let head = file_s.get(..root_s.len())?;
    if head.eq_ignore_ascii_case(&root_s) && file_s[root_s.len()..].starts_with('/') {
        Some(file_s[root_s.len() + 1..].to_string())
    } else {
        None
    }
}

/// SVG・HTML の `data-loc="パス:行"` と `<title>名前 — パス:行:列</title>` の場所を、`root` からの相対パスにする。
/// RTLScope と Yosys は読んだファイルの絶対パスを持っていて、そのまま書くと PC が変わると中身が変わり、置き場所も漏れる。
/// `root` の外のパスは変えない
pub fn relativize_locs(svg: &str, root: &Path) -> String {
    relativize_titles(&relativize_data_locs(svg, root), root)
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn relativize_titles(svg: &str, root: &Path) -> String {
    const OPEN: &str = "<title>";
    const SEP: &str = " — ";
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(at) = rest.find(OPEN) {
        let (head, tail) = rest.split_at(at + OPEN.len());
        out.push_str(head);
        let Some(end) = tail.find("</title>") else {
            rest = tail;
            break;
        };
        let text = &tail[..end];
        match text.rsplit_once(SEP) {
            Some((name, place)) => {
                // 場所は `パス:行` か `パス:行:列`。パスにも `:` が入る（Windows のドライブ）ので、後ろの数字だけを切る
                let mut file = place;
                let mut numbers: Vec<&str> = Vec::new();
                while numbers.len() < 2 {
                    match file.rsplit_once(':') {
                        Some((f, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => {
                            numbers.insert(0, n);
                            file = f;
                        }
                        _ => break,
                    }
                }
                match (numbers.is_empty(), rel_inside(root, &unescape(file))) {
                    (false, Some(r)) => {
                        out.push_str(&format!("{name}{SEP}{}:{}", escape(&r), numbers.join(":")))
                    }
                    _ => out.push_str(text),
                }
            }
            None => out.push_str(text),
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

fn relativize_data_locs(svg: &str, root: &Path) -> String {
    const KEY: &str = "data-loc=\"";
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(at) = rest.find(KEY) {
        let (head, tail) = rest.split_at(at + KEY.len());
        out.push_str(head);
        let Some(end) = tail.find('"') else {
            rest = tail;
            break;
        };
        let value = &tail[..end];
        let relative = value.rsplit_once(':').and_then(|(file, line)| {
            rel_inside(root, &unescape(file)).map(|r| format!("{}:{line}", escape(&r)))
        });
        out.push_str(relative.as_deref().unwrap_or(value));
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations_inside_the_root_become_relative_and_others_stay() {
        let root = Path::new("C:/work/proj");
        let svg = r#"<g data-loc="C:\work\proj\rtl\a.sv:12"><title>u_a — C:/work/proj/rtl/a.sv:12:3</title></g><g data-loc="D:/else/b.sv:4"/>"#;
        let out = relativize_locs(svg, root);
        assert!(out.contains(r#"data-loc="rtl/a.sv:12""#), "{out}");
        assert!(out.contains("<title>u_a — rtl/a.sv:12:3</title>"), "{out}");
        assert!(out.contains(r#"data-loc="D:/else/b.sv:4""#), "{out}");
    }

    #[test]
    fn the_root_is_scrubbed_from_messages() {
        let root = Path::new(r"C:\work\proj");
        assert_eq!(scrub_root(r"C:\work\proj\rtl\a.sv を読めない", root), "rtl\\a.sv を読めない");
        assert_eq!(scrub_root("C:/work/proj/rtl/a.sv", root), "rtl/a.sv");
        assert_eq!(scrub_root(r"in C:\work\proj", root), "in .");
    }

    #[test]
    fn rel_inside_refuses_what_lies_outside() {
        let root = Path::new("C:/work/proj");
        assert_eq!(rel_inside(root, "./rtl/a.sv").as_deref(), Some("rtl/a.sv"));
        assert_eq!(rel_inside(root, "../x.sv"), None);
        assert_eq!(rel_inside(root, "c:/WORK/proj/a.sv").as_deref(), Some("a.sv"));
        assert_eq!(rel_inside(root, "C:/work/projX/a.sv"), None);
    }
}
