//! 閲覧用の `index.html`：Markdown を HTML にし、`<img src="…svg">` を SVG の中身に置き換えた 1 ファイル。

use pulldown_cmark::{Options, Parser, html};

use crate::doc::OutFile;
use crate::overview::escape;

const CSS: &str = "body{font-family:-apple-system,Helvetica,'Hiragino Sans',sans-serif;max-width:1100px;margin:auto;padding:16px;line-height:1.6;color:#222}table{border-collapse:collapse;margin:8px 0;font-size:13px}th,td{border:1px solid #ccc;padding:3px 8px}th{background:#f3f3f3}.fig{overflow-x:auto;border:1px solid #ddd;margin:8px 0}.fig svg{display:block}blockquote{color:#555;border-left:4px solid #ddd;margin:0;padding-left:12px}h2{border-bottom:2px solid #ddd}";

/// `<?xml …?>` と `<!DOCTYPE …>` を除く（HTML の中に埋め込めるように）。
fn strip_prolog(svg: &str) -> String {
    let mut s = svg.to_string();
    for (open, close) in [("<?xml", "?>"), ("<!DOCTYPE", ">")] {
        while let Some(a) = s.find(open) {
            match s[a..].find(close) {
                Some(b) => s.replace_range(a..a + b + close.len(), ""),
                None => break,
            }
        }
    }
    s.trim_start().to_string()
}

/// Markdown から HTML を作り、図を埋め込む。
pub(crate) fn to_html(top: &str, md: &str, figures: &[OutFile]) -> String {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    let mut body = String::new();
    html::push_html(&mut body, Parser::new_ext(md, opts));
    let body = inline_svgs(&body, figures);
    format!(
        "<!DOCTYPE html><html lang='ja'><head><meta charset='utf-8'><meta name='viewport' content='width=device-width,initial-scale=1'><title>{} 設計書</title><style>{CSS}</style></head><body>{body}</body></html>",
        escape(top)
    )
}

/// `<img src="img/x.svg" alt="…" />` を、図の SVG の中身の `<div class="fig">` に置き換える。
/// 図が無い（`figures` に無い）ものは、そのまま残す。
fn inline_svgs(html: &str, figures: &[OutFile]) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(a) = rest.find("<img ") {
        out.push_str(&rest[..a]);
        let tail = &rest[a..];
        let Some(end) = tail.find('>') else {
            out.push_str(tail);
            return out;
        };
        let tag = &tail[..=end];
        let src = tag.find("src=\"").and_then(|i| {
            let from = i + 5;
            tag[from..].find('"').map(|j| &tag[from..from + j])
        });
        match src.and_then(|s| {
            figures.iter().find(|f| f.path == unescape_attr(s) && f.path.ends_with(".svg"))
        }) {
            Some(fig) => {
                out.push_str("<div class=\"fig\">");
                out.push_str(&strip_prolog(&fig.content));
                out.push_str("</div>");
            }
            None => out.push_str(tag),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

/// 属性値の `&amp;` だけを戻す（パスに `&` が入るとき）。
fn unescape_attr(s: &str) -> String {
    s.replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_without_a_figure_are_left_and_known_ones_are_embedded() {
        let figs = vec![OutFile {
            path: "img/a.svg".into(),
            content: "<?xml version=\"1.0\"?>\n<svg>A</svg>".into(),
        }];
        let html = to_html("t", "![a](img/a.svg)\n\n![無い](img/none.svg)\n", &figs);
        assert!(html.contains("<div class=\"fig\"><svg>A</svg></div>"), "{html}");
        // 図が無いものは、壊れたリンクのまま `<img>` を残す（黙って消さない）
        assert!(html.contains("<img src=\"img/none.svg\""), "{html}");
        assert!(!html.contains("<?xml"));
    }
}
