//! ネットラベル（旗）の設定・名前・図の外とのつながり。
//!
//! 機能をまたぐ制御・遠い帰還・多分岐の配線は、線で描かずに旗（右向きの五角形。下のピンへは部品の左下に置く）で表す。
//! 同じ入力ピンに来る旗は 1 つにまとめる（連結 `{a, b}`）。旗と、FF などの上の名前は、図の範囲からの相対の名前にできる（`Shortener`）。
//! Python 版（`want_label`・`net_name`・`label_w`）と同じ規則で、設定はグローバル変数でなく `DrawSettings` で渡す。

use std::collections::{HashMap, HashSet};

use crate::netlist::{Bit, CellOp, Netlist, NodeId, NodeKind};
use crate::scene::Peer;

/// 受け側がこの数以上：機能をまたぐ・迂回する接続を旗にする（Python 版の `FANOUT_LABEL`）。
pub const FANOUT_LABEL: usize = 4;
/// 受け側がこの数以上：大域信号（`rst_n` など）として全部を旗にする（`FANOUT_GLOBAL`）。
pub const FANOUT_GLOBAL: usize = 8;
/// 後ろ向き・迂回配線でこの列数を超えるものは旗にする（`LONG_SPAN`）。
pub const LONG_SPAN: usize = 4;

/// どの接続を旗にするか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LabelMode {
    /// 機能をまたぐ制御・遠い帰還・多分岐だけ旗にする（既定）。
    #[default]
    Auto,
    /// 同じ機能の隣の列（経路 A）以外を全部旗にする。
    All,
    /// 全部線で描く（図の外とのつながりだけは旗）。
    None,
}

impl LabelMode {
    /// CLI の書き方（`auto`・`all`・`none`）から。
    pub fn parse(s: &str) -> Option<LabelMode> {
        match s {
            "auto" => Some(LabelMode::Auto),
            "all" => Some(LabelMode::All),
            "none" => Some(LabelMode::None),
            _ => None,
        }
    }
}

/// 旗と、FF・FSM・メモリの上の名前の出し方。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NameMode {
    /// 図の範囲からの相対の名前（範囲 `u_a.u_b` の図で `u_a.u_b.x` を `x` と書く）。既定。
    #[default]
    Short,
    /// 階層つきの全部の名前（`Schematic::net_name` と同じ）。
    Full,
}

impl NameMode {
    /// CLI の書き方（`short`・`full`）から。
    pub fn parse(s: &str) -> Option<NameMode> {
        match s {
            "short" => Some(NameMode::Short),
            "full" => Some(NameMode::Full),
            _ => None,
        }
    }
}

/// 描き方の設定。`Schematic` を作り直さず、変えて描き直せる（`Schematic::diagram_with` など）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawSettings {
    /// どの接続を旗にするか。
    pub labels: LabelMode,
    /// 受け側がこの数以上：機能をまたぐ・迂回する接続を旗にする。
    pub fanout_label: usize,
    /// 受け側がこの数以上：大域信号として全部を旗にする。
    pub fanout_global: usize,
    /// 後ろ向き・迂回配線でこの列数を超えるものは旗にする。
    pub long_span: usize,
    /// 名前の出し方（短く／全部）。
    pub names: NameMode,
}

impl Default for DrawSettings {
    fn default() -> Self {
        DrawSettings {
            labels: LabelMode::Auto,
            fanout_label: FANOUT_LABEL,
            fanout_global: FANOUT_GLOBAL,
            long_span: LONG_SPAN,
            names: NameMode::Short,
        }
    }
}

/// 描く範囲の外のネット 1 本（旗が表すネットの 1 つ）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtNet {
    /// ネットの駆動元（設計全体の添字）。画面が線と旗を同じネットとして引く鍵。
    pub src: NodeId,
    /// ネットの駆動元の出力ピン名。
    pub src_pin: String,
    /// 駆動元の名前（`Schematic::net_name`。階層つきの全部の名前）。
    pub name: String,
    /// 駆動元の出力ピンの幅（ビット数）。
    pub width: usize,
    /// 入力のとき、受け側のピンの中で、このネットのビットがある最上位の位置（連結の並び順に使う）。
    pub hi: Option<usize>,
    /// 入力のとき、受け側のピンのうち、このネットのビットの数。
    pub used: usize,
}

/// 描く範囲の外とつながる旗 1 つ。範囲の外から入る配線は受け側のピン、外へ出る配線は駆動側のピンの旗で表す。
///
/// 入るものは受け側のピンごとに 1 つにまとめる（連結 `{a, b}` で複数の駆動元が 1 つのピンへ入っても、旗は 1 つ）。
/// 出るものは駆動元のピンごとに 1 つ。範囲で絞った図（`select`）が作り、`route` が旗の位置を決め、`scene` が `What::Flag` の図形にする。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtLink {
    /// 外から入るなら `true`、外へ出るなら `false`。
    pub input: bool,
    /// 描く範囲の中のノード（配置に使うネットリストの添字）。入るなら受け側、出るなら駆動側。
    pub node: NodeId,
    /// その入力ピン（入るとき）か出力ピン（出るとき）の名前。
    pub pin: String,
    /// 旗が表すネット。入るときは駆動元ごと（出現順）、出るときは 1 つ。
    pub nets: Vec<ExtNet>,
    /// 外側の相手（設計全体の添字と持ち主）。入るときは全部の駆動元、出るときは全部の受け手（出現順・重複なし）。
    pub peers: Vec<Peer>,
}

/// 名前の無い組み合わせ出力に付ける名前の表。`Schematic` を作るときに 1 回だけ決める。
///
/// ノードの並びの順に、名前の無い（または `$` を含む）出力ピンへ、型ごとの連番で `reduce_and_1`・`reduce_and_2`・`and_1` と付ける。
/// 何を先に描いたかに依らないので、全体の図・一部の図・設計書の表で、同じ信号はいつも同じ名前になる。
#[derive(Debug, Clone, Default)]
pub struct NetNames {
    /// (ノード, 出力ピン名) → 自動の名前（引くだけで回さない）
    auto: HashMap<(NodeId, String), String>,
}

/// 組み合わせセルの出力に付いている名前（`$` を含まないもの）。
fn given_name(n: &crate::netlist::Node) -> Option<&str> {
    n.net.as_deref().filter(|s| !s.is_empty() && !s.contains('$'))
}

impl NetNames {
    /// ネットリストから、自動の名前を決める。設計にもとからある名前（`and_1` という名前のネットなど）と同じになる番号は飛ばす。
    pub fn new(nl: &Netlist) -> NetNames {
        let mut taken: HashSet<String> = nl.nets.iter().map(|n| n.name.clone()).collect();
        for n in &nl.nodes {
            taken.insert(n.name.clone());
            if let Some(s) = given_name(n) {
                taken.insert(s.to_string());
            }
            for o in &n.outs {
                if let Some(l) = &o.label {
                    taken.insert(l.clone());
                }
            }
        }
        let mut auto: HashMap<(NodeId, String), String> = HashMap::new();
        let mut counter: HashMap<&str, usize> = HashMap::new();
        for (id, n) in nl.nodes.iter().enumerate() {
            if n.kind != NodeKind::Comb || given_name(n).is_some() {
                continue;
            }
            let ty = n.op.as_ref().map_or("cell", CellOp::type_name);
            for o in &n.outs {
                let c = counter.entry(ty).or_insert(0);
                let name = loop {
                    *c += 1;
                    let cand = format!("{ty}_{c}");
                    if !taken.contains(&cand) {
                        break cand;
                    }
                };
                auto.insert((id, o.name.clone()), name);
            }
        }
        NetNames { auto }
    }

    /// 信号（駆動ノードと出力ピン）の名前。旗や設計書の表に書く名前。
    ///
    /// 入力ポート・FF・メモリはその名前、FSM は出力の名前、名前の付いた組み合わせ出力はそのネット名、
    /// 名前の無いものは自動の名前（`reduce_and_1`）。
    pub fn name(&self, nl: &Netlist, node: NodeId, pin: &str) -> String {
        let n = &nl.nodes[node];
        match n.kind {
            NodeKind::Fsm => n
                .outs
                .iter()
                .find(|o| o.name == pin)
                .and_then(|o| o.label.clone())
                .unwrap_or_else(|| n.name.clone()),
            NodeKind::Comb => match given_name(n) {
                Some(s) => s.to_string(),
                None => self
                    .auto
                    .get(&(node, pin.to_string()))
                    .cloned()
                    .unwrap_or_else(|| n.name.clone()),
            },
            _ => n.name.clone(),
        }
    }
}

/// 旗の中の文字の幅の目安（半角を 1 とする。U+024F を超える文字は全角で 1.75）。
fn text_units(text: &str) -> f64 {
    text.chars().map(|c| if (c as u32) < 0x250 { 1.0 } else { 1.75 }).sum()
}

/// 旗の幅（px）。書く文字（バス幅の ` [16]` を含む）で決める。半角だけなら Python 版の `label_w` と同じ（`6.2 × (文字数 + 5) + 14`）。
pub fn flag_width(text: &str) -> f64 {
    6.2 * (text_units(text) + 5.0) + 14.0
}

/// 旗に書く文字（バスなら ` [幅]` を足す）。
pub fn flag_text(name: &str, width: usize) -> String {
    if width > 1 { format!("{name} [{width}]") } else { name.to_string() }
}

/// 受け側のピンのビット列の中で、駆動元のビットがある位置（`(最上位の位置, 数)`）。連結の並び（上位ビットから）と幅の合計に使う。
pub fn pin_position(pin_bits: &[Bit], driver_bits: &[Bit]) -> (Option<usize>, usize) {
    let ids: HashSet<u64> = driver_bits
        .iter()
        .filter_map(|b| if let Bit::Net(i) = b { Some(*i) } else { None })
        .collect();
    let mut hi = None;
    let mut used = 0;
    for (p, b) in pin_bits.iter().enumerate() {
        if matches!(b, Bit::Net(i) if ids.contains(i)) {
            hi = Some(p);
            used += 1;
        }
    }
    (hi, used)
}

/// 1 つの旗にまとめるネット 1 つ分（表示する名前・幅・受け側のピンでの位置）。
#[derive(Debug, Clone)]
pub struct FlagPart {
    /// 旗に書く名前（短くしたあと）。
    pub name: String,
    /// 駆動元の出力ピンの幅。
    pub width: usize,
    /// 受け側のピンでの最上位の位置。
    pub hi: Option<usize>,
    /// 受け側のピンのうち、このネットのビットの数。
    pub used: usize,
}

/// 同じピンに来るネットをまとめた旗の文字と幅。1 つなら `a [16]`、複数なら SystemVerilog の連結の書き方で上位ビットから
/// `{a, b} [17]`（幅は、受け側のピンのうちそれぞれのビットの数の合計。取れなければそれぞれの幅の合計）。
///
/// 部分（まとめたあとの名前）が [`FLAG_MAX_PARTS`] 個を超えるときは、上位から [`FLAG_SHOWN_PARTS`] 個と `…+N` に縮める
/// （`{a, b, c, …+12} [16]`）。全部の名前は [`merged_flag_full`] の 3 つ目で引ける。
pub fn merged_flag(parts: &[FlagPart]) -> (String, usize) {
    let (text, width, _) = merged_flag_full(parts);
    (text, width)
}

/// 旗の連結がこの数より多い部分を持つとき、縮めて書く。
pub const FLAG_MAX_PARTS: usize = 3;
/// 縮めるときに残す、上位からの部分の数。
pub const FLAG_SHOWN_PARTS: usize = 3;

/// [`merged_flag`] と同じで、縮めたときだけ、全部の名前を書いた文字を 3 つ目に返す（SVG の `<title>` に入れる）。
pub fn merged_flag_full(parts: &[FlagPart]) -> (String, usize, Option<String>) {
    if let [p] = parts {
        return (flag_text(&p.name, p.width), p.width, None);
    }
    // 同じ名前の別のネット（1 ビットずつ別のセルが駆動する同じ名前のバス）は、1 つの名前にまとめる（ビット数は足す）
    let mut merged: Vec<FlagPart> = Vec::new();
    for p in parts {
        let bits = if p.used > 0 { p.used } else { p.width };
        match merged.iter_mut().find(|m| m.name == p.name) {
            Some(m) => {
                m.hi = m.hi.max(p.hi);
                m.used += bits;
            }
            None => {
                merged.push(FlagPart { name: p.name.clone(), width: p.width, hi: p.hi, used: bits })
            }
        }
    }
    let parts = &merged[..];
    if let [p] = parts {
        return (flag_text(&p.name, p.used), p.used, None);
    }
    let mut order: Vec<usize> = (0..parts.len()).collect();
    // 上位ビットから。位置が取れないものは最後（出現順）
    order.sort_by(|&a, &b| match (parts[a].hi, parts[b].hi) {
        (Some(x), Some(y)) => y.cmp(&x),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    let names = squeeze_bits(order.iter().map(|&i| parts[i].name.as_str()));
    let total: usize = parts.iter().map(|p| p.used).sum();
    let full = format!("{{{}}}", names.join(", "));
    if names.len() > FLAG_MAX_PARTS {
        let shown = &names[..FLAG_SHOWN_PARTS];
        let body = format!("{{{}, …+{}}}", shown.join(", "), names.len() - FLAG_SHOWN_PARTS);
        return (flag_text(&body, total), total, Some(flag_text(&full, total)));
    }
    (flag_text(&full, total), total, None)
}

/// `base[i]` の形の名前が、上位ビットから 1 ずつ下がって続くときは、`base[hi:lo]` 1 つにまとめる
/// （1 ビットずつに分かれたレジスタ `r[3], r[2], r[1], r[0]` を `r[3:0]` と書く）。ほかの名前はそのまま。
fn squeeze_bits<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    fn split(n: &str) -> Option<(&str, usize)> {
        let body = n.strip_suffix(']')?;
        let (base, idx) = body.rsplit_once('[')?;
        if base.is_empty() || idx.is_empty() || !idx.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some((base, idx.parse().ok()?))
    }
    // (名前, 範囲にできるとき (base, 上位の添字, 下位の添字))
    type Run = Option<(String, usize, usize)>;
    let mut out: Vec<(String, Run)> = Vec::new();
    for n in names {
        let cur = split(n);
        if let (Some((base, i)), Some((_, Some((b, _, lo))))) = (cur, out.last_mut())
            && b == base
            && *lo == i + 1
        {
            *lo = i;
            continue;
        }
        out.push((n.to_string(), cur.map(|(b, i)| (b.to_string(), i, i))));
    }
    out.into_iter()
        .map(|(name, run)| match run {
            Some((b, hi, lo)) if hi != lo => format!("{b}[{hi}:{lo}]"),
            _ => name,
        })
        .collect()
}

/// 名前を、図の範囲からの相対の名前にする表。範囲 `prefix`（階層名。空なら短くしない）の下の名前から `prefix.` を取る。
///
/// 短くした結果が、同じ図の別の名前と同じ文字になるときは、どちらも短くしない（1 枚の図の中で、同じ文字の旗は必ず同じネット）。
#[derive(Debug, Clone, Default)]
pub struct Shortener {
    /// 全部の名前 → 図に書く名前（短くしたものだけ）。
    map: HashMap<String, String>,
}

impl Shortener {
    /// 何も短くしない（`NameMode::Full`）。
    pub fn identity() -> Shortener {
        Shortener::default()
    }

    /// 図に出る全部の名前 `names` から、範囲 `prefix` の表を作る。
    pub fn new<I: IntoIterator<Item = String>>(prefix: &str, names: I) -> Shortener {
        if prefix.is_empty() {
            return Shortener::default();
        }
        let strip = |f: &str| -> Option<String> {
            f.strip_prefix(prefix)
                .and_then(|r| r.strip_prefix('.'))
                .filter(|r| !r.is_empty())
                .map(str::to_string)
        };
        let uniq: Vec<String> = {
            let mut seen = HashSet::new();
            names.into_iter().filter(|n| seen.insert(n.clone())).collect()
        };
        let mut pinned: HashSet<&str> = HashSet::new();
        loop {
            let mut groups: HashMap<String, Vec<&str>> = HashMap::new();
            for f in &uniq {
                let shown = if pinned.contains(f.as_str()) { None } else { strip(f) };
                groups.entry(shown.unwrap_or_else(|| f.clone())).or_default().push(f.as_str());
            }
            let mut grew = false;
            for members in groups.values().filter(|m| m.len() > 1) {
                for &m in members {
                    grew |= pinned.insert(m);
                }
            }
            if !grew {
                break;
            }
        }
        let mut map = HashMap::new();
        for f in &uniq {
            if !pinned.contains(f.as_str())
                && let Some(s) = strip(f)
            {
                map.insert(f.clone(), s);
            }
        }
        Shortener { map }
    }

    /// 図に書く名前。表に無い名前（短くしないもの）はそのまま。
    pub fn apply(&self, full: &str) -> String {
        self.map.get(full).cloned().unwrap_or_else(|| full.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_width_matches_python_for_ascii() {
        // Python: 6.2 * (len + 5) + 14
        assert!((flag_width("clk") - (6.2 * 8.0 + 14.0)).abs() < 1e-9);
        assert!(flag_width("a [16]") > flag_width("a"));
    }

    #[test]
    fn shortener_strips_the_scope_and_keeps_clashes_full() {
        let sh = Shortener::new(
            "u_dp",
            [
                "u_dp.full".to_string(),
                "full".to_string(),
                "u_dp.a".to_string(),
                "u_x.b".to_string(),
            ],
        );
        assert_eq!(sh.apply("u_dp.a"), "a");
        assert_eq!(sh.apply("u_dp.full"), "u_dp.full");
        assert_eq!(sh.apply("full"), "full");
        assert_eq!(sh.apply("u_x.b"), "u_x.b");
        assert_eq!(sh.apply("u_dpx.q"), "u_dpx.q");
    }

    #[test]
    fn merged_flag_lists_the_top_bits_first() {
        let p =
            |n: &str, hi, used| FlagPart { name: n.to_string(), width: used, hi: Some(hi), used };
        assert_eq!(merged_flag(&[p("lo", 3, 4), p("hi", 16, 1)]), ("{hi, lo} [5]".to_string(), 5));
        assert_eq!(merged_flag(&[p("a", 15, 16)]), ("a [16]".to_string(), 16));
    }

    #[test]
    fn single_bit_registers_are_squeezed_into_a_range() {
        let p =
            |n: &str, hi: usize| FlagPart { name: n.to_string(), width: 1, hi: Some(hi), used: 1 };
        let parts = [p("r[3]", 9), p("r[2]", 8), p("r[1]", 7), p("x", 6), p("r[0]", 5)];
        assert_eq!(merged_flag(&parts).0, "{r[3:1], x, r[0]} [5]");
    }

    #[test]
    fn long_concatenations_are_shortened_and_keep_the_full_text() {
        let p =
            |n: &str, hi: usize| FlagPart { name: n.to_string(), width: 1, hi: Some(hi), used: 1 };
        let parts: Vec<FlagPart> = (0..16).map(|i| p(&format!("s{i}"), 15 - i)).collect();
        let (text, width, full) = merged_flag_full(&parts);
        assert_eq!(text, "{s0, s1, s2, …+13} [16]");
        assert_eq!(width, 16);
        assert!(
            full.as_deref()
                .is_some_and(|f| f.starts_with("{s0, s1, s2, s3, ") && f.ends_with("s15} [16]"))
        );
        // 3 個までは縮めない
        let three: Vec<FlagPart> = (0..3).map(|i| p(&format!("s{i}"), 2 - i)).collect();
        assert_eq!(merged_flag_full(&three), ("{s0, s1, s2} [3]".to_string(), 3, None));
        // 1 ビットずつ分かれた名前は先にまとめるので、まとめたあとの数で決める
        let bits: Vec<FlagPart> = (0..16).map(|i| p(&format!("r[{}]", 15 - i), 15 - i)).collect();
        assert_eq!(merged_flag_full(&bits), ("{r[15:0]} [16]".to_string(), 16, None));
    }

    #[test]
    fn equal_names_are_written_once() {
        let p = |hi: usize| FlagPart { name: "q_m".to_string(), width: 9, hi: Some(hi), used: 1 };
        assert_eq!(merged_flag(&[p(2), p(1), p(0)]), ("q_m [3]".to_string(), 3));
    }

    #[test]
    fn mode_parses() {
        assert_eq!(LabelMode::parse("auto"), Some(LabelMode::Auto));
        assert_eq!(LabelMode::parse("all"), Some(LabelMode::All));
        assert_eq!(LabelMode::parse("none"), Some(LabelMode::None));
        assert_eq!(LabelMode::parse("x"), None);
    }
}
