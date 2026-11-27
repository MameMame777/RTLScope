//! 全体図（`overview.svg`）：機能（レーン）を帯にして、入力・段・出力の列に並べ、機能をまたぐ接続を矢印で描く。
//! Python 版の `overview_svg` の移植。SVG は自前の文字列で作る（座標は小数 1 桁まで。整数なら小数点を付けない）。

use std::collections::BTreeMap;

use rtl2sch::netlist::{NodeKind, PinKind};

use crate::trace::Ctx;

const COLW: f64 = 120.0;
const X0: f64 = 200.0;
const ROWG: f64 = 36.0;
/// 帯の色（Python 版の `PALETTE`）
const PALETTE: [&str; 7] =
    ["#eaf2fb", "#ebf6ed", "#fdf4e3", "#f6ebf5", "#e8f4f4", "#f9eeea", "#f0f0f8"];

/// 座標・長さの文字列。小数 1 桁に丸め、整数なら小数点を付けない。
fn n(x: f64) -> String {
    let r = (x * 10.0).round() / 10.0;
    if r.fract() == 0.0 { format!("{}", r as i64) } else { format!("{r:.1}") }
}

/// HTML・XML の文字参照（Python の `html.escape` と同じ 5 文字）。
pub(crate) fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#x27;"),
            c => o.push(c),
        }
    }
    o
}

struct Group {
    names: Vec<String>,
    z: u32,
}

/// 全体図の SVG。
pub(crate) fn overview_svg(cx: &Ctx<'_>, title: &str) -> String {
    let nl = cx.nl;
    let an = cx.an;
    let lanes = &cx.lanes;
    let out_z = an.out_zone as usize;
    let max_stage = an.max_stage as usize;
    let colx = |z: usize| X0 + z as f64 * COLW;

    let mut in_ports: Vec<Vec<usize>> = vec![Vec::new(); lanes.len()];
    let mut out_ports: Vec<Vec<usize>> = vec![Vec::new(); lanes.len()];
    for (id, node) in nl.nodes.iter().enumerate() {
        let Some(l) = cx.lane_of[id] else { continue };
        match node.kind {
            NodeKind::In => in_ports[l].push(id),
            NodeKind::Out => out_ports[l].push(id),
            _ => {}
        }
    }
    for v in in_ports.iter_mut().chain(out_ports.iter_mut()) {
        v.sort_by(|a, b| nl.nodes[*a].name.cmp(&nl.nodes[*b].name));
    }
    let rowh: Vec<f64> = (0..lanes.len())
        .map(|l| f64::max(64.0, 15.0 * in_ports[l].len().max(out_ports[l].len()) as f64 + 28.0))
        .collect();
    let mut rowy = vec![0.0; lanes.len()];
    let mut y = 70.0;
    for l in 0..lanes.len() {
        rowy[l] = y;
        y += rowh[l] + ROWG;
    }
    let h = y + 20.0;
    let w = X0 + (out_z as f64 + 1.0) * COLW + 200.0;

    let mut out: Vec<String> = Vec::new();
    out.push(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" font-family=\"Helvetica, Arial, sans-serif\" font-size=\"11\">",
        n(w),
        n(h)
    ));
    out.push(
        "<defs><marker id=\"ad\" viewBox=\"0 0 10 10\" refX=\"9\" refY=\"5\" markerWidth=\"7\" markerHeight=\"7\" orient=\"auto\"><path d=\"M0,0L10,5L0,10z\" fill=\"#222\"/></marker><marker id=\"ac\" viewBox=\"0 0 10 10\" refX=\"9\" refY=\"5\" markerWidth=\"7\" markerHeight=\"7\" orient=\"auto\"><path d=\"M0,0L10,5L0,10z\" fill=\"#c0392b\"/></marker></defs>"
            .to_string(),
    );
    out.push("<rect width=\"100%\" height=\"100%\" fill=\"white\"/>".to_string());
    out.push(format!(
        "<text x=\"12\" y=\"22\" font-size=\"15\" font-weight=\"bold\">{}</text>",
        escape(title)
    ));
    out.push(
        "<line x1=\"14\" y1=\"37\" x2=\"44\" y2=\"37\" stroke=\"#222\" stroke-width=\"1.6\"/><text x=\"50\" y=\"41\" fill=\"#333\">データ</text><line x1=\"100\" y1=\"37\" x2=\"130\" y2=\"37\" stroke=\"#c0392b\" stroke-width=\"1.6\" stroke-dasharray=\"5,4\"/><text x=\"136\" y=\"41\" fill=\"#333\">制御</text>"
            .to_string(),
    );
    for z in 0..=out_z {
        let lab = if z == 0 {
            "入力".to_string()
        } else if z == out_z {
            "出力".to_string()
        } else {
            format!("{z}段目")
        };
        out.push(format!(
            "<text x=\"{}\" y=\"62\" text-anchor=\"middle\" font-weight=\"bold\">{lab}</text>",
            n(colx(z) + COLW / 2.0)
        ));
        if (1..=max_stage).contains(&z) {
            let fx = colx(z) + COLW - 16.0;
            out.push(format!(
                "<line x1=\"{0}\" y1=\"66\" x2=\"{0}\" y2=\"{1}\" stroke=\"#aaa\" stroke-dasharray=\"3,4\"/>",
                n(fx),
                n(h - 14.0)
            ));
        }
    }

    // 機能の帯
    let mut bar: Vec<Option<(f64, f64, f64, f64)>> = vec![None; lanes.len()];
    for (i, lane) in lanes.iter().enumerate() {
        let mem: Vec<usize> = (0..nl.nodes.len())
            .filter(|&id| {
                cx.lane_of[id] == Some(i)
                    && !matches!(nl.nodes[id].kind, NodeKind::In | NodeKind::Out)
            })
            .collect();
        if mem.is_empty() {
            continue;
        }
        let zs: Vec<usize> = mem.iter().map(|&id| an.zone[id] as usize).collect();
        let zmin = zs.iter().copied().min().unwrap_or(0);
        let zmax = zs.iter().copied().max().unwrap_or(0);
        let x1 = colx(zmin.max(1)) + 4.0;
        let x2 = colx(zmax) + COLW - 8.0;
        let y1 = rowy[i] + 8.0;
        let bh = rowh[i] - 16.0;
        bar[i] = Some((x1, y1, x2, y1 + bh));
        let ffs: Vec<usize> =
            mem.iter().copied().filter(|&id| nl.nodes[id].kind.is_state()).collect();
        let st: Vec<u32> = ffs.iter().map(|&id| an.stage[id]).collect();
        let mut badges: Vec<&str> = Vec::new();
        if ffs.iter().any(|&id| nl.nodes[id].kind == NodeKind::Fsm) {
            badges.push("FSM");
        }
        if ffs.iter().any(|&id| nl.nodes[id].kind == NodeKind::Mem) {
            badges.push("RAM");
        }
        if ffs.iter().any(|&id| an.looped[id]) {
            badges.push("⟲");
        }
        let rng = match (st.iter().min(), st.iter().max()) {
            (Some(a), Some(b)) if a == b => format!("{a}段"),
            (Some(a), Some(b)) => format!("{a}–{b}段"),
            _ => "組合せのみ".to_string(),
        };
        out.push(format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"8\" fill=\"{}\" stroke=\"#666\" stroke-width=\"1.4\"/>",
            n(x1),
            n(y1),
            n(x2 - x1),
            n(bh),
            PALETTE[i % PALETTE.len()]
        ));
        out.push(format!(
            "<text x=\"{}\" y=\"{}\" font-size=\"13\" font-weight=\"bold\">{}</text>",
            n(x1 + 10.0),
            n(y1 + 18.0),
            escape(lane)
        ));
        out.push(format!(
            "<text x=\"{}\" y=\"{}\" fill=\"#333\">FF {}個 / {}{}</text>",
            n(x1 + 10.0),
            n(y1 + 34.0),
            ffs.len(),
            rng,
            if badges.is_empty() { String::new() } else { format!("  {}", badges.join(" ")) }
        ));
        for (j, &id) in in_ports[i].iter().enumerate() {
            let yy = rowy[i] + 20.0 + j as f64 * 15.0;
            let node = &nl.nodes[id];
            let width = node.outs.first().map_or(1, |o| o.bits.len());
            out.push(format!(
                "<text x=\"{}\" y=\"{}\" text-anchor=\"end\">{} [{}]</text>",
                n(X0 - 14.0),
                n(yy),
                escape(&node.name),
                width
            ));
            out.push(format!(
                "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#222\" marker-end=\"url(#ad)\"/>",
                n(X0 - 10.0),
                n(yy - 4.0),
                n(x1),
                n(yy - 4.0)
            ));
        }
        for (j, &id) in out_ports[i].iter().enumerate() {
            let yy = rowy[i] + 20.0 + j as f64 * 15.0;
            let ox = colx(out_z) + COLW + 10.0;
            let node = &nl.nodes[id];
            out.push(format!(
                "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#222\" marker-end=\"url(#ad)\"/>",
                n(x2),
                n(yy - 4.0),
                n(ox),
                n(yy - 4.0)
            ));
            let width = node.ins.first().map_or(1, |p| p.bits.len());
            out.push(format!(
                "<text x=\"{}\" y=\"{}\">{} [{}]</text>",
                n(ox + 6.0),
                n(yy),
                escape(&node.name),
                width
            ));
        }
    }

    // 機能をまたぐ接続（ネット単位）を (送り元, 受け側, 種類) でまとめる。辺は (送り元の領域, 送り元のセル名) の順に見る
    let mut edge_order: Vec<usize> = (0..nl.edges.len()).collect();
    edge_order.sort_by(|&a, &b| {
        let (ea, eb) = (&nl.edges[a], &nl.edges[b]);
        (an.zone[ea.src], &nl.nodes[ea.src].id).cmp(&(an.zone[eb.src], &nl.nodes[eb.src].id))
    });
    let mut keys: Vec<(usize, usize, PinKind)> = Vec::new();
    let mut groups: BTreeMap<(usize, usize, bool), Group> = BTreeMap::new();
    let mut first_seen: BTreeMap<(usize, usize, bool), usize> = BTreeMap::new();
    for ei in edge_order {
        let e = &nl.edges[ei];
        let (Some(ls), Some(ld)) = (cx.lane_of[e.src], cx.lane_of[e.dst]) else { continue };
        if ls == ld || bar[ls].is_none() || bar[ld].is_none() {
            continue;
        }
        if nl.nodes[e.src].kind == NodeKind::In || nl.nodes[e.dst].kind == NodeKind::Out {
            continue;
        }
        let data = e.dkind == PinKind::Data;
        let key = (ls, ld, data);
        let g = groups.entry(key).or_insert_with(|| {
            first_seen.insert(key, keys.len());
            keys.push((ls, ld, e.dkind));
            Group { names: Vec::new(), z: an.zone[e.src] }
        });
        let nm = cx.name_pin(e.src, &e.spin);
        if !g.names.contains(&nm) {
            g.names.push(nm);
        }
    }
    // 並び：(送り元の機能の位置, 送り元の領域)。同じなら見つけた順
    let mut order: Vec<(usize, usize, bool)> =
        keys.iter().map(|&(a, b, k)| (a, b, k == PinKind::Data)).collect();
    order.sort_by_key(|k| (k.0, groups[k].z, first_seen[k]));

    // 矢印の配置：縦線どうしが 16px 以内に重ならないよう x をずらし、横線（と文字）は送り元の帯からの順番で段違いにする
    let mut taken: Vec<f64> = Vec::new();
    let mut order_from: BTreeMap<(usize, bool), usize> = BTreeMap::new();
    for key in order {
        let (ls, ld, data) = key;
        let g = &groups[&key];
        let (sx1, sy1, sx2, sy2) = bar[ls].unwrap_or_default();
        let (dx1, dy1, dx2, dy2) = bar[ld].unwrap_or_default();
        let x0 = (colx(g.z as usize) + COLW - 16.0).max(sx1 + 14.0).min(sx2 - 14.0);
        let mut xs = x0;
        for k in 1..40usize {
            if !taken.iter().any(|t| (xs - t).abs() < 16.0) {
                break;
            }
            let sign = if k % 2 == 1 { 1.0 } else { -1.0 };
            let cand = x0 + 16.0 * k.div_ceil(2) as f64 * sign;
            if sx1 + 14.0 <= cand && cand <= sx2 - 14.0 {
                xs = cand;
            }
        }
        taken.push(xs);
        let xd = xs.max(dx1 + 14.0).min(dx2 - 14.0);
        let down = rowy[ld] > rowy[ls];
        let ys = if down { sy2 } else { sy1 };
        let yd = if down { dy1 } else { dy2 };
        let idx = *order_from.entry((ls, down)).and_modify(|v| *v += 1).or_insert(0);
        let ym = ys + if down { 14.0 + 14.0 * idx as f64 } else { -(14.0 + 14.0 * idx as f64) };
        let (col, dash, mk) =
            if data { ("#222", "", "ad") } else { ("#c0392b", " stroke-dasharray=\"5,4\"", "ac") };
        out.push(format!(
            "<path d=\"M{},{} L{},{} L{},{} L{},{}\" fill=\"none\" stroke=\"{col}\" stroke-width=\"1.6\"{dash} marker-end=\"url(#{mk})\"/>",
            n(xs),
            n(ys),
            n(xs),
            n(ym),
            n(xd),
            n(ym),
            n(xd),
            n(yd)
        ));
        let lab = {
            let head = g.names.iter().take(2).cloned().collect::<Vec<_>>().join(", ");
            if g.names.len() > 2 { format!("{head} 他{}", g.names.len() - 2) } else { head }
        };
        let tx = xs.max(xd) + 5.0;
        out.push(format!(
            "<text x=\"{}\" y=\"{}\" font-size=\"10\" fill=\"{col}\" stroke=\"white\" stroke-width=\"3.5\" paint-order=\"stroke\">{}</text>",
            n(tx),
            n(ym - 3.0),
            escape(&lab)
        ));
    }
    out.push("</svg>".to_string());
    out.join("\n")
}
