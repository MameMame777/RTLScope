//! Reading a WaveDrom description.
//!
//! WaveDrom files are as often JSON5 as JSON — keys without quotes, strings in
//! single quotes, comments, a comma before the closing bracket — so the text is
//! relaxed into JSON first ([`relax`]) rather than refused.

use serde_json::Value;

use crate::{Arrow, Axis, Chart, Lane, Row, Val};

/// Pixels per period at `hscale: 1`, as WaveDrom draws it.
const PERIOD_PX: f64 = 40.0;

/// A chart, and what in the description could not be drawn (each with where it was).
pub fn parse(text: &str) -> Result<(Chart, Vec<String>), String> {
    let value: Value = serde_json::from_str(text)
        .or_else(|_| serde_json::from_str(&relax(text)))
        .map_err(|e| format!("WaveDrom として読めない：{e}"))?;
    let signal = value.get("signal").and_then(Value::as_array).ok_or("signal の配列が無い")?;
    let mut warnings = Vec::new();
    let mut rows = Vec::new();
    for item in signal {
        row(item, 0, &mut rows, &mut warnings);
    }
    let hscale = value.pointer("/config/hscale").and_then(Value::as_f64).unwrap_or(1.0).max(0.25);
    let end = rows
        .iter()
        .filter_map(|r| match r {
            Row::Lane(l) => l.runs.last().map(|run| run.to),
            _ => None,
        })
        .fold(0.0, f64::max);
    let text_of = |key: &str| {
        value.pointer(&format!("/{key}/text")).and_then(Value::as_str).map(str::to_string)
    };
    if value.pointer("/head/text").is_some_and(|t| !t.is_string())
        || value.pointer("/foot/text").is_some_and(|t| !t.is_string())
    {
        warnings.push("head・foot の text は文字列だけ描く（飾りの書式は描かない）".to_string());
    }
    let mut arrows = Vec::new();
    for edge in value.get("edge").and_then(Value::as_array).into_iter().flatten() {
        match edge.as_str().and_then(arrow) {
            Some(a) => arrows.push(a),
            None => warnings.push(format!("edge の {edge} は読めない（\"a~>b 名前\" の形で書く）")),
        }
    }
    Ok((
        Chart {
            rows,
            start: 0.0,
            end,
            axis: Axis::Cycles,
            unit_px: PERIOD_PX * hscale,
            head: text_of("head"),
            foot: text_of("foot"),
            arrows,
        },
        warnings,
    ))
}

fn row(item: &Value, depth: usize, rows: &mut Vec<Row>, warnings: &mut Vec<String>) {
    match item {
        // ["名前", {...}, {...}]：グループ
        Value::Array(items) => {
            let mut rest = items.iter();
            match items.first().and_then(Value::as_str) {
                Some(name) => {
                    rest.next();
                    rows.push(Row::Group(name.to_string(), depth));
                }
                None => rows.push(Row::Group(String::new(), depth)),
            }
            for i in rest {
                row(i, depth + 1, rows, warnings);
            }
        }
        Value::Object(o) if o.is_empty() || !o.contains_key("wave") => rows.push(Row::Space),
        Value::Object(o) => {
            let name = o.get("name").and_then(Value::as_str).unwrap_or("").to_string();
            let wave = o.get("wave").and_then(Value::as_str).unwrap_or("");
            let data: Vec<String> = match o.get("data") {
                Some(Value::Array(a)) => a
                    .iter()
                    .map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))
                    .collect(),
                Some(Value::String(s)) => s.split_whitespace().map(str::to_string).collect(),
                _ => Vec::new(),
            };
            let period = o.get("period").and_then(Value::as_f64).unwrap_or(1.0).max(0.25);
            if o.contains_key("phase") {
                warnings.push(format!("{name}：phase は描かない（ずらさずに描く）"));
            }
            let mut lane = lane(&name, wave, &data, period, warnings);
            if let Some(node) = o.get("node").and_then(Value::as_str) {
                lane.nodes = node
                    .chars()
                    .enumerate()
                    .filter(|(_, c)| *c != '.')
                    .map(|(i, c)| (c, i as f64 * period))
                    .collect();
            }
            rows.push(Row::Lane(lane));
        }
        other => warnings.push(format!("signal の {other} は読めない")),
    }
}

/// One lane from its wave string.
pub fn lane(
    name: &str,
    wave: &str,
    data: &[String],
    period: f64,
    warnings: &mut Vec<String>,
) -> Lane {
    let mut lane = Lane { name: name.to_string(), ..Default::default() };
    let mut data = data.iter();
    for (i, c) in wave.chars().enumerate() {
        let from = i as f64 * period;
        let to = from + period;
        let val = match c {
            '.' | '|' => {
                if c == '|' {
                    lane.gaps.push(from + period / 2.0);
                }
                // 続き：前の値のまま延ばす（データは同じ帯のまま）。前が無ければ分からない値
                if let Some(run) = lane.runs.last_mut() {
                    run.to = to;
                    continue;
                }
                Val::X
            }
            '0' | 'l' | 'L' | 'd' => Val::Low,
            '1' | 'h' | 'H' | 'u' => Val::High,
            'x' => Val::X,
            'z' => Val::Z,
            '=' | '2'..='9' => Val::Data {
                text: data.next().cloned().unwrap_or_default(),
                color: c.to_digit(10).unwrap_or(0) as u8,
            },
            'p' | 'P' => Val::Clock { rise_first: true, arrow: c == 'P', period },
            'n' | 'N' => Val::Clock { rise_first: false, arrow: c == 'N', period },
            other => {
                warnings.push(format!(
                    "{name}：wave の {other:?}（{} 文字目）は描かない（x として描く）",
                    i + 1
                ));
                Val::X
            }
        };
        lane.push(from, to, val);
    }
    lane
}

/// `a~>b 名前`、`a-|>b`、`a<->b`：始点の1文字、矢印、終点の1文字、空白のあとに名前
fn arrow(text: &str) -> Option<Arrow> {
    let mut chars = text.chars();
    let from = chars.next()?;
    let rest: String = chars.collect();
    let shape: String = rest.chars().take_while(|c| "-~<>|".contains(*c)).collect();
    if shape.is_empty() {
        return None;
    }
    let after = &rest[shape.len()..];
    let to = after.chars().next()?;
    let label = after[to.len_utf8()..].trim().to_string();
    Some(Arrow { from, to, label, curved: shape.contains('~'), both: shape.starts_with('<') })
}

/// JSON5 → JSON：コメントを除き、一重引用符を二重に、引用符の無いキーを囲み、閉じ括弧の前のコンマを除く
pub fn relax(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '"' | '\'' => {
                let quote = c;
                out.push('"');
                i += 1;
                while i < chars.len() && chars[i] != quote {
                    match chars[i] {
                        '\\' if i + 1 < chars.len() => {
                            out.push('\\');
                            out.push(chars[i + 1]);
                            i += 2;
                            continue;
                        }
                        '"' => out.push_str("\\\""),
                        ch => out.push(ch),
                    }
                    i += 1;
                }
                out.push('"');
                i += 1;
            }
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i += 2;
            }
            ',' => {
                // 閉じ括弧の前のコンマ（間の空白とコメントは飛ばして見る）
                let mut j = i + 1;
                loop {
                    while j < chars.len() && chars[j].is_whitespace() {
                        j += 1;
                    }
                    if chars.get(j) == Some(&'/') && chars.get(j + 1) == Some(&'/') {
                        while j < chars.len() && chars[j] != '\n' {
                            j += 1;
                        }
                    } else if chars.get(j) == Some(&'/') && chars.get(j + 1) == Some(&'*') {
                        j += 2;
                        while j + 1 < chars.len() && !(chars[j] == '*' && chars[j + 1] == '/') {
                            j += 1;
                        }
                        j += 2;
                    } else {
                        break;
                    }
                }
                if !matches!(chars.get(j), Some(']' | '}')) {
                    out.push(',');
                }
                i += 1;
            }
            c if c.is_alphabetic() || c == '_' || c == '$' => {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$')
                {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let mut j = i;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                if chars.get(j) == Some(&':') {
                    out.push('"');
                    out.push_str(&word);
                    out.push('"');
                } else {
                    out.push_str(&word);
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lane_of(chart: &Chart, name: &str) -> Lane {
        chart.lanes().find(|l| l.name == name).cloned().unwrap()
    }

    #[test]
    fn a_handshake_reads_into_runs() {
        let (chart, warnings) = parse(
            r#"{ signal: [
                 { name: 'clk',   wave: 'p.....' },
                 { name: 'valid', wave: '01..0.' },
                 { name: 'data',  wave: 'x=.=x.', data: ['A', 'B'] },  // comment
               ],
               config: { hscale: 2 } }"#,
        )
        .unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(chart.end, 6.0);
        assert_eq!(chart.unit_px, 80.0);
        let clk = lane_of(&chart, "clk");
        assert_eq!(clk.runs.len(), 1, "a running clock is one run");
        let valid = lane_of(&chart, "valid");
        let v: Vec<_> = valid.runs.iter().map(|r| (r.from, r.to, r.val.clone())).collect();
        assert_eq!(v, vec![(0.0, 1.0, Val::Low), (1.0, 4.0, Val::High), (4.0, 6.0, Val::Low)]);
        let data = lane_of(&chart, "data");
        assert!(data.is_bus());
        assert_eq!(data.at(1.5), Some(&Val::Data { text: "A".into(), color: 0 }));
        assert_eq!(data.at(3.5), Some(&Val::Data { text: "B".into(), color: 0 }));
    }

    #[test]
    fn groups_spacers_gaps_and_arrows() {
        let (chart, warnings) = parse(
            r#"{"signal": [["bus", {"name": "a", "wave": "01|0", "node": ".x.y"}], {}],
                "edge": ["x~>y 3 cycles", "x-|>y"], "head": {"text": "Read"}}"#,
        )
        .unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(matches!(&chart.rows[0], Row::Group(n, 0) if n == "bus"));
        assert!(matches!(chart.rows[2], Row::Space));
        let a = lane_of(&chart, "a");
        assert_eq!(a.gaps, vec![2.5]);
        assert_eq!(a.nodes, vec![('x', 1.0), ('y', 3.0)]);
        assert_eq!(
            chart.arrows[0],
            Arrow { from: 'x', to: 'y', label: "3 cycles".into(), curved: true, both: false }
        );
        assert!(!chart.arrows[1].curved);
        assert_eq!(chart.head.as_deref(), Some("Read"));
    }

    #[test]
    fn what_cannot_be_drawn_is_said_by_where_it_was() {
        let (_, warnings) = parse(r#"{"signal": [{"name": "s", "wave": "0?1"}]}"#).unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("s") && warnings[0].contains("2 文字目"), "{warnings:?}");
    }

    #[test]
    fn json5_relaxes_into_json() {
        let v: Value =
            serde_json::from_str(&relax("{a: 'it\"s', b: [1, 2,], /* c */ d: true,}")).unwrap();
        assert_eq!(v["a"], "it\"s");
        assert_eq!(v["b"], serde_json::json!([1, 2]));
        assert_eq!(v["d"], true);
    }

    #[test]
    fn not_wavedrom_is_an_error() {
        assert!(parse("{}").is_err());
        assert!(parse("not json").is_err());
    }
}
