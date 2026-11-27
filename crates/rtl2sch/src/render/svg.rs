//! Scene → SVG の文字列（自前。専用クレートは使わない）。
//!
//! SVG を知るのはこのファイルだけ。数値は小数 1 桁に丸めて `.0` を落とす
//! （`rtlscope-graph` の `svg.rs` と同じ前例）。文字は XML のエスケープをする。
//!
//! 図形ごとに「何の絵か」を `data-` 属性で出す：`data-node`（ノードの添字）・`data-net`（`駆動ノードの添字:出力ピン`）・
//! `data-lane`（レーン名）・`data-col`（列の添字）・`data-deco`（`title` か `legend`）・
//! 旗（ネットラベル）は配線と同じ `data-net` と `data-flag="1"`（同じピンにまとめた旗は、2 つ目のネットから `data-net2`・`data-net3`…）。選んだ範囲の外とのつながりの旗には `data-boundary`（向き `in`/`out`）と
//! `data-peers`（外側の相手を `ノードの添字@持ち主` のカンマ区切りで）も付く。
//! 画面でクリックされた図形から、ノード・ネット・レーン・列を引くのに使える。

use std::fmt::Write as _;

use crate::scene::{Anchor, Color, Decoration, LineCap, PathCmd, Scene, Shape, Style, What};

/// 日本語（見出し・凡例）が出る字体を後ろに並べる。先頭は Python 版と同じ。
const FONT_FAMILY: &str = "Helvetica, Arial, 'Yu Gothic', Meiryo, 'Noto Sans CJK JP', sans-serif";

/// 数値を小数 1 桁に丸め、`.0` を落とす。`-0` は `0`、NaN と無限大は `0`（壊れた SVG にしない）。
pub fn num(v: f64) -> String {
    if !v.is_finite() {
        return "0".to_string();
    }
    let s = format!("{v:.1}");
    let s = s.strip_suffix(".0").unwrap_or(&s);
    if s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// XML のエスケープ（`&` `<` `>` `"`）。
pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            // XML 1.0 で使えない制御文字は捨てる（出すと SVG が読めなくなる）
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => o.push(c),
        }
    }
    o
}

fn color(c: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

fn path_data(cmds: &[PathCmd]) -> String {
    let mut d = String::new();
    for (i, c) in cmds.iter().enumerate() {
        if i > 0 {
            d.push(' ');
        }
        match *c {
            PathCmd::MoveTo(x, y) => {
                let _ = write!(d, "M{},{}", num(x), num(y));
            }
            PathCmd::LineTo(x, y) => {
                let _ = write!(d, "L{},{}", num(x), num(y));
            }
            PathCmd::QuadTo { cx, cy, x, y } => {
                let _ = write!(d, "Q{},{} {},{}", num(cx), num(cy), num(x), num(y));
            }
            PathCmd::ArcTo {
                rx,
                ry,
                rotation,
                large,
                sweep,
                x,
                y,
            } => {
                let _ = write!(
                    d,
                    "A{},{} {} {} {} {},{}",
                    num(rx),
                    num(ry),
                    num(rotation),
                    u8::from(large),
                    u8::from(sweep),
                    num(x),
                    num(y)
                );
            }
            PathCmd::Close => d.push('Z'),
        }
    }
    d
}

/// 塗り・線・不透明度・線端の属性（先頭に空白つき）。
fn style_attrs(s: &Style) -> String {
    let mut a = String::new();
    match s.fill {
        Some(c) => {
            let _ = write!(a, " fill=\"{}\"", color(c));
        }
        None => a.push_str(" fill=\"none\""),
    }
    if let Some(c) = s.stroke {
        let _ = write!(
            a,
            " stroke=\"{}\" stroke-width=\"{}\"",
            color(c),
            num(s.stroke_width)
        );
        if s.cap == LineCap::Square {
            a.push_str(" stroke-linecap=\"square\"");
        }
    }
    if s.opacity < 1.0 {
        // 不透明度は小数 2 桁（0.1 など）。座標とは桁が違うので `num` は使わない
        let o = format!("{:.2}", s.opacity);
        let o = o.trim_end_matches('0').trim_end_matches('.');
        let _ = write!(a, " opacity=\"{o}\"");
    }
    a
}

/// 縮めて書いた旗の、全部の名前。
fn flag_title(w: &What) -> Option<&str> {
    match w {
        What::Flag { title: Some(t), .. } => Some(t),
        _ => None,
    }
}

fn what_attrs(w: &What) -> String {
    match w {
        What::Node(i) => format!(" data-node=\"{i}\""),
        What::Net { src, pin } => format!(" data-net=\"{src}:{}\"", escape(pin)),
        What::Lane(name) => format!(" data-lane=\"{}\"", escape(name)),
        What::Column { index, .. } => format!(" data-col=\"{index}\""),
        What::Decoration(Decoration::Title) => " data-deco=\"title\"".to_string(),
        What::Decoration(Decoration::Legend) => " data-deco=\"legend\"".to_string(),
        What::Flag { nets, boundary, .. } => {
            // 鍵は 1 つ目を `data-net`、2 つ目からを `data-net2`・`data-net3`… に書く（鍵の中の文字で区切らずに済む）
            let mut a = String::new();
            for (k, (src, pin)) in nets.iter().enumerate() {
                let attr = if k == 0 { "data-net".to_string() } else { format!("data-net{}", k + 1) };
                a.push_str(&format!(" {attr}=\"{src}:{}\"", escape(pin)));
            }
            a.push_str(" data-flag=\"1\"");
            if let Some(bd) = boundary {
                let peers: Vec<String> = bd.peers.iter().map(|p| format!("{}@{}", p.node, p.owner)).collect();
                a.push_str(&format!(
                    " data-boundary=\"{}\" data-peers=\"{}\"",
                    if bd.input { "in" } else { "out" },
                    escape(&peers.join(","))
                ));
            }
            a
        }
    }
}

/// Scene を SVG の文字列にする。
pub fn render(scene: &Scene) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" font-family=\"{}\" font-size=\"11\">",
        num(scene.width),
        num(scene.height),
        escape(FONT_FAMILY)
    );
    let _ = writeln!(
        s,
        "<rect width=\"100%\" height=\"100%\" fill=\"{}\"/>",
        color(scene.background)
    );
    for item in &scene.items {
        let w = what_attrs(&item.what);
        match &item.shape {
            Shape::Rect {
                x,
                y,
                w: rw,
                h,
                rx,
                style,
            } => {
                let r = if *rx > 0.0 {
                    format!(" rx=\"{}\"", num(*rx))
                } else {
                    String::new()
                };
                let _ = writeln!(
                    s,
                    "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"{r}{}{w}/>",
                    num(*x),
                    num(*y),
                    num(*rw),
                    num(*h),
                    style_attrs(style)
                );
            }
            Shape::Path { cmds, style } => {
                // 縮めて書いた旗は、旗の形に全部の名前の `<title>`（ポインタを置くと出る）を持たせる
                match flag_title(&item.what) {
                    Some(t) => {
                        let _ = writeln!(
                            s,
                            "<path d=\"{}\"{}{w}><title>{}</title></path>",
                            path_data(cmds),
                            style_attrs(style),
                            escape(t)
                        );
                    }
                    None => {
                        let _ = writeln!(s, "<path d=\"{}\"{}{w}/>", path_data(cmds), style_attrs(style));
                    }
                }
            }
            Shape::Line {
                x1,
                y1,
                x2,
                y2,
                style,
            } => {
                let _ = writeln!(
                    s,
                    "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"{}{w}/>",
                    num(*x1),
                    num(*y1),
                    num(*x2),
                    num(*y2),
                    style_attrs(style)
                );
            }
            Shape::Circle { cx, cy, r, style } => {
                let _ = writeln!(
                    s,
                    "<circle cx=\"{}\" cy=\"{}\" r=\"{}\"{}{w}/>",
                    num(*cx),
                    num(*cy),
                    num(*r),
                    style_attrs(style)
                );
            }
            Shape::Text {
                x,
                y,
                text,
                anchor,
                size,
                bold,
                color: c,
            } => {
                let anchor = match anchor {
                    Anchor::Start => "",
                    Anchor::Middle => " text-anchor=\"middle\"",
                    Anchor::End => " text-anchor=\"end\"",
                };
                let bold = if *bold { " font-weight=\"bold\"" } else { "" };
                let fill = if *c == Color::BLACK {
                    String::new()
                } else {
                    format!(" fill=\"{}\"", color(*c))
                };
                let tip = flag_title(&item.what).map_or(String::new(), |t| format!("<title>{}</title>", escape(t)));
                let _ = writeln!(
                    s,
                    "<text x=\"{}\" y=\"{}\"{anchor} font-size=\"{}\"{bold}{fill}{w}>{tip}{}</text>",
                    num(*x),
                    num(*y),
                    num(*size),
                    escape(text)
                );
            }
            Shape::RichText { x, y, runs, size } => {
                let mut body = String::new();
                for (i, (t, c)) in runs.iter().enumerate() {
                    if i == 0 {
                        body.push_str(&escape(t));
                    } else {
                        let _ = write!(body, "<tspan fill=\"{}\">{}</tspan>", color(*c), escape(t));
                    }
                }
                let fill = runs.first().map_or(String::new(), |(_, c)| format!(" fill=\"{}\"", color(*c)));
                let _ = writeln!(
                    s,
                    "<text x=\"{}\" y=\"{}\" font-size=\"{}\"{fill}{w}>{body}</text>",
                    num(*x),
                    num(*y),
                    num(*size)
                );
            }
        }
    }
    s.push_str("</svg>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Item;

    #[test]
    fn numbers_are_rounded_to_one_decimal_and_lose_a_trailing_zero() {
        assert_eq!(num(52.0), "52");
        assert_eq!(num(52.04), "52");
        assert_eq!(num(52.06), "52.1");
        assert_eq!(num(-0.04), "0");
        assert_eq!(num(0.0), "0");
        assert_eq!(num(10.5), "10.5");
        assert_eq!(num(f64::NAN), "0");
        assert_eq!(num(f64::INFINITY), "0");
    }

    #[test]
    fn text_is_escaped() {
        assert_eq!(escape("a<b&c\"d>e"), "a&lt;b&amp;c&quot;d&gt;e");
        assert_eq!(escape("a\u{1}b"), "ab");
    }

    #[test]
    fn a_name_with_markup_characters_does_not_break_the_svg() {
        let scene = Scene {
            width: 100.0,
            height: 50.0,
            background: Color::WHITE,
            items: vec![
                Item {
                    what: What::Lane("a\"<b>&".to_string()),
                    shape: Shape::Text {
                        x: 1.04,
                        y: 2.0,
                        text: "x<y & \"z\"".to_string(),
                        anchor: Anchor::Middle,
                        size: 11.0,
                        bold: true,
                        color: Color::hex(0x0066cc),
                    },
                },
                Item {
                    what: What::Net {
                        src: 3,
                        pin: "Q<0>".to_string(),
                    },
                    shape: Shape::Circle {
                        cx: 1.0,
                        cy: 2.0,
                        r: 3.2,
                        style: Style::default(),
                    },
                },
            ],
        };
        let svg = render(&scene);
        assert!(svg.contains(">x&lt;y &amp; &quot;z&quot;</text>"), "{svg}");
        assert!(svg.contains("data-lane=\"a&quot;&lt;b&gt;&amp;\""), "{svg}");
        assert!(svg.contains("data-net=\"3:Q&lt;0&gt;\""), "{svg}");
        assert!(svg.contains(
            "<text x=\"1\" y=\"2\" text-anchor=\"middle\" font-size=\"11\" font-weight=\"bold\" fill=\"#0066cc\""
        ));
    }
}
