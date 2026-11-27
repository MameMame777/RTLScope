//! Yosys のセルからノードを作る（仕様書 §4.1〜§4.4）。

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;

use super::json::{Param, YCell, YModule, YNet};
use crate::fsm;
use super::pre::PreInfo;
use crate::netlist::{
    Bit, CellOp, FsmRaw, InPin, MemInfo, Netlist, Node, NodeKind, OutPin, PinKind, Side, fmt_const,
};

/// FF のピン：(Yosys のピン名, 図のラベル)。順は図の上からの並び。
/// `AD`（ALOAD のデータ）は仕様書には無いが、無いと `$aldff` の配線が欠けるので残す。
const FF_PIN_ORDER: [(&str, &str); 8] = [
    ("D", "D"),
    ("AD", "AD"),
    ("EN", "CE"),
    ("SRST", "R"),
    ("ARST", "CLR"),
    ("SET", "S"),
    ("CLR", "CLR"),
    ("ALOAD", "L"),
];

/// 段数に数えない（判断に使うだけの）FF のピン。
const CTRL_FF_PINS: [&str; 6] = ["EN", "SRST", "ARST", "SET", "CLR", "ALOAD"];

/// ネットの名前の候補 1 つ。
struct NetInfo {
    name: String,
    func: Option<String>,
    src: Option<String>,
    full: usize,
}

/// ビット番号 → それを持つ名前付きネット。同じビットに複数の名前が付く。
struct Owners {
    nets: Vec<NetInfo>,
    /// (ネットの添字, ネットの中の位置)。並びは netnames の並びのまま。
    /// 引くだけで回さないので、HashMap でも結果の並びには出ない
    by_bit: HashMap<u64, Vec<(usize, usize)>>,
}

type Score = (bool, bool, usize, Reverse<usize>);

impl Owners {
    fn new(m: &YModule) -> Self {
        let mut nets = Vec::new();
        let mut by_bit: HashMap<u64, Vec<(usize, usize)>> = HashMap::new();
        for (name, nn) in &m.netnames {
            if nn.hide_name != 0 {
                continue;
            }
            let ni = nets.len();
            nets.push(NetInfo {
                name: name.clone(),
                func: nn.attributes.get("func").map(Param::attr_text),
                src: src_of(&nn.attributes),
                full: nn.bits.len(),
            });
            for (i, b) in nn.bits.iter().enumerate() {
                if let Bit::Net(id) = b {
                    by_bit.entry(*id).or_default().push((ni, i));
                }
            }
        }
        Owners { nets, by_bit }
    }

    fn of(&self, b: &Bit) -> &[(usize, usize)] {
        match b {
            Bit::Net(id) => self.by_bit.get(id).map_or(&[], Vec::as_slice),
            _ => &[],
        }
    }

    /// 先頭ビットを持つネットのうち、最初に func 属性を持つものの func。
    fn first_func(&self, bits: &[Bit]) -> Option<String> {
        let b = bits.first()?;
        self.of(b)
            .iter()
            .find_map(|&(ni, _)| self.nets[ni].func.clone().filter(|f| !f.is_empty()))
    }

    /// 名前に選ぶネット（仕様書 §4.4）。
    ///
    /// 候補の優先順：func 属性あり → ポート名でない → 階層が深い → 名前が短い。同点は最初のもの。
    fn best_net(&self, bits: &[Bit], pre: &PreInfo) -> Option<usize> {
        let first = bits.first()?;
        let mut best: Option<(Score, usize)> = None;
        for &(ni, _) in self.of(first) {
            let n = &self.nets[ni];
            let score: Score = (
                n.func.is_some(),
                !pre.port_nets.contains(&n.name),
                n.name.matches('.').count(),
                Reverse(n.name.chars().count()),
            );
            // 厳密に大きいときだけ置き換える（同点は先に見たものが残る）
            if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
                best = Some((score, ni));
            }
        }
        best.map(|(_, ni)| ni)
    }

    /// FF の Q のビット列から `name[3:0]` のような名前と func を得る（仕様書 §4.4）。
    fn reg_label(&self, bits: &[Bit], pre: &PreInfo) -> (Option<String>, Option<String>) {
        let Some(ni) = self.best_net(bits, pre) else {
            return (None, None);
        };
        let net = &self.nets[ni];
        let idx: Vec<usize> = bits
            .iter()
            .flat_map(|b| self.of(b).iter())
            .filter(|(n2, _)| *n2 == ni)
            .map(|&(_, i)| i)
            .collect();
        let (Some(&lo), Some(&hi)) = (idx.iter().min(), idx.iter().max()) else {
            return (Some(net.name.clone()), net.func.clone());
        };
        let label = if lo == 0 && hi + 1 == net.full {
            net.name.clone()
        } else if lo == hi {
            format!("{}[{hi}]", net.name)
        } else {
            format!("{}[{hi}:{lo}]", net.name)
        };
        (Some(label), net.func.clone())
    }

    /// 1 ビットのネット名。`$` を含む内部名は使わず、候補のうち最も短いもの（同点は最初）。
    fn net_label(&self, b: &Bit) -> Option<String> {
        let cands = self.of(b);
        let best = cands
            .iter()
            .filter(|&&(ni, _)| !self.nets[ni].name.contains('$'))
            .min_by_key(|&&(ni, _)| self.nets[ni].name.chars().count())?;
        let net = &self.nets[best.0];
        Some(if net.full == 1 {
            net.name.clone()
        } else {
            format!("{}[{}]", net.name, best.1)
        })
    }
}

/// ビット → それを出力に持つセル。同じビットを出力に持つセルが複数あれば、後のセルが勝つ（Python 版の `ydrv`）。
/// 引くだけで回さないので、`HashMap` でも結果の並びには出ない。
struct Drivers<'a> {
    by_bit: HashMap<u64, &'a YCell>,
}

impl<'a> Drivers<'a> {
    fn new(m: &'a YModule) -> Self {
        let mut by_bit = HashMap::new();
        for c in m.cells.values() {
            for (pin, dir) in &c.port_directions {
                if dir != "output" {
                    continue;
                }
                for b in c.connections.get(pin).map_or(&[][..], Vec::as_slice) {
                    if let Bit::Net(id) = b {
                        by_bit.insert(*id, c);
                    }
                }
            }
        }
        Drivers { by_bit }
    }

    fn empty() -> Self {
        Drivers {
            by_bit: HashMap::new(),
        }
    }
}

/// 入力名の長さの上限（文字数）。これを超えたら `in<i>` にする。FSM の幅は名前の長さで決まるので、
/// 式が長くなると図が実用の大きさを超える。60 は、名前のあるネットや `cnt==3'd3` のような式（20 文字前後）が
/// 余裕で通り、深さ 2 の式が両側に長い名前を持つ場合（`(a_long_name&!(b_long_name&c_long_name))` 程度）も
/// 通る長さとして決めた値。
const MAX_INPUT_NAME: usize = 60;

/// FSM の入力の名前を、ネット名か、駆動している論理の式にする（Python 版の `expr`・`vec`）。
struct Namer<'a> {
    owners: &'a Owners,
    drivers: &'a Drivers<'a>,
}

impl Namer<'_> {
    /// ビット 1 本の名前。ネット名があればそれ。無ければ駆動している論理を深さ 2 まで式にする。作れなければ `?`。
    /// 深さは `$eq` などの比較の入力でも 1 つ深くなる（`vec` 経由）。
    ///
    /// `$eq` などの比較 → `cnt==3'd3`、1 ビットの `$logic_not` / `$not` → `!x`、
    /// 1 ビットどうしの `$logic_and` / `$and` → `(a&b)`。
    fn expr(&self, b: &Bit, depth: u32) -> String {
        if let Some(l) = self.owners.net_label(b) {
            return l;
        }
        let Bit::Net(id) = b else {
            return "?".to_string();
        };
        if depth > 2 {
            return "?".to_string();
        }
        let Some(c) = self.drivers.by_bit.get(id) else {
            return "?".to_string();
        };
        let pin = |k: &str| c.connections.get(k).map_or(&[][..], Vec::as_slice);
        let op = match c.ty.as_str() {
            "$eq" => "==",
            "$ne" => "!=",
            "$lt" => "<",
            "$le" => "<=",
            "$gt" => ">",
            "$ge" => ">=",
            "$logic_not" | "$not" => {
                return match pin("A") {
                    [a] => format!("!{}", self.expr(a, depth + 1)),
                    _ => "?".to_string(),
                };
            }
            "$logic_and" | "$and" => {
                return match (pin("A"), pin("B")) {
                    ([a], [b2]) => format!(
                        "({}&{})",
                        self.expr(a, depth + 1),
                        self.expr(b2, depth + 1)
                    ),
                    _ => "?".to_string(),
                };
            }
            _ => return "?".to_string(),
        };
        format!(
            "{}{op}{}",
            self.vec(pin("A"), depth + 1),
            self.vec(pin("B"), depth + 1)
        )
    }

    /// ビット列の名前。全部定数なら定数の表記、先頭ビットで幅が一致するネットがあればその名前
    /// （`$` を含む内部名は使わない）、1 ビットなら式、それ以外は `?`。
    fn vec(&self, bits: &[Bit], depth: u32) -> String {
        if bits.iter().all(|b| !b.is_net()) {
            return fmt_const(bits);
        }
        if let Some(first) = bits.first() {
            for &(ni, i) in self.owners.of(first) {
                let net = &self.owners.nets[ni];
                if !net.name.contains('$') && i == 0 && net.full == bits.len() {
                    return net.name.clone();
                }
            }
        }
        match bits {
            // 深さを引き継ぐ（仕様書 §4.5「深さ 2 まで」）。Python 版は 0 に戻すので、比較の入力が別の式の出力だと
            // 制限が効かず、組み合わせループで名前が際限なく長くなる
            [b] => self.expr(b, depth),
            _ => "?".to_string(),
        }
    }

    /// `CTRL_IN` のビット i の名前。定数ならその文字、式にできなければ `in<i>`。
    fn input_name(&self, i: usize, b: &Bit) -> String {
        let name = match b.const_char() {
            Some(c) => c.to_string(),
            None => self.expr(b, 0),
        };
        if name == "?" || name.chars().count() > MAX_INPUT_NAME {
            format!("in{i}")
        } else {
            name
        }
    }
}

fn cell_op(ty: &str) -> CellOp {
    match ty {
        "$mux" | "$_MUX_" => CellOp::Mux,
        "$pmux" => CellOp::Pmux,
        "$add" => CellOp::Add,
        "$sub" => CellOp::Sub,
        "$mul" => CellOp::Mul,
        "$neg" => CellOp::Neg,
        "$and" | "$_AND_" => CellOp::And,
        "$logic_and" => CellOp::LogicAnd,
        "$reduce_and" => CellOp::ReduceAnd,
        "$or" | "$_OR_" => CellOp::Or,
        "$logic_or" => CellOp::LogicOr,
        "$reduce_or" => CellOp::ReduceOr,
        "$reduce_bool" => CellOp::ReduceBool,
        "$xor" => CellOp::Xor,
        "$xnor" => CellOp::Xnor,
        "$reduce_xor" => CellOp::ReduceXor,
        "$reduce_xnor" => CellOp::ReduceXnor,
        "$not" | "$_NOT_" => CellOp::Not,
        "$logic_not" => CellOp::LogicNot,
        "$eq" => CellOp::Eq,
        "$ne" => CellOp::Ne,
        "$lt" => CellOp::Lt,
        "$le" => CellOp::Le,
        "$gt" => CellOp::Gt,
        "$ge" => CellOp::Ge,
        "$eqx" => CellOp::Eqx,
        "$nex" => CellOp::Nex,
        other => CellOp::Other(other.to_string()),
    }
}

/// FF の判定：Q を持ち、型名に `ff` を含むもの（仕様書 §4.2 のとおり）。
///
/// Python 版は `dlatch` と `_DFF` を含む型も FF にするが、依頼者が 2026-11-22 に「ラッチは FF ではない」と決めた。
/// ラッチは段数に数えず、FF の列にも置かず、組み合わせ側の「その他」のノード（矩形に型名）になる。
fn is_ff(c: &YCell) -> bool {
    c.connections.contains_key("Q") && c.ty.contains("ff")
}

fn ff_pin_kind(pin: &str) -> PinKind {
    if CTRL_FF_PINS.contains(&pin) {
        PinKind::Control
    } else {
        PinKind::Data
    }
}

fn int_param(prm: &IndexMap<String, Param>, key: &str) -> i64 {
    prm.get(key).map_or(0, Param::as_int)
}

fn ff_node(
    cname: &str,
    params: &IndexMap<String, Param>,
    cell_attrs: &IndexMap<String, Param>,
    conn: &IndexMap<String, Vec<Bit>>,
    owners: &Owners,
    pre: &PreInfo,
) -> Node {
    let q = conn.get("Q").map_or(&[][..], Vec::as_slice);
    let (name, func) = owners.reg_label(q, pre);
    let mut n = Node::new(cname, NodeKind::Ff, name.unwrap_or_else(|| cname.to_string()));
    n.func = func;
    // 名前に選んだネットの src（宣言の行に近い）。無ければセルの src。分割した FF は同じ src を共有する
    n.src = owners
        .best_net(q, pre)
        .and_then(|ni| owners.nets[ni].src.clone())
        .or_else(|| src_of(cell_attrs));
    for (pin, label) in FF_PIN_ORDER {
        if let Some(bits) = conn.get(pin) {
            // *_POLARITY が 0 のピンは反転入力（○）
            let inverted = params
                .get(&format!("{pin}_POLARITY"))
                .is_some_and(|p| p.as_int() == 0);
            n.ins.push(InPin {
                name: pin.to_string(),
                bits: bits.clone(),
                side: Side::Left,
                label: label.to_string(),
                inverted,
                kind: ff_pin_kind(pin),
            });
        }
    }
    n.outs.push(OutPin {
        name: "Q".to_string(),
        bits: q.to_vec(),
        label: None,
    });
    n.clk = conn
        .get("CLK")
        .or_else(|| conn.get("C"))
        .cloned()
        .unwrap_or_default();
    n.reset_value = ["SRST_VALUE", "ARST_VALUE"]
        .iter()
        .filter_map(|k| params.get(*k).map(Param::text))
        .find(|v| !v.is_empty());
    n
}

/// D のビットに同じセルの Q のビットが直結しているか（シフトレジスタ）。
fn is_shift_register(conn: &IndexMap<String, Vec<Bit>>) -> bool {
    let (Some(d), Some(q)) = (conn.get("D"), conn.get("Q")) else {
        return false;
    };
    let qs: HashSet<&Bit> = q.iter().filter(|b| b.is_net()).collect();
    d.iter().any(|b| b.is_net() && qs.contains(b))
}

/// Yosys の `src` 属性（元のコードの位置）。
fn src_of(attrs: &IndexMap<String, Param>) -> Option<String> {
    attrs.get("src").map(Param::attr_text).filter(|s| !s.is_empty())
}

fn net_attr_func(nn: &YNet) -> Option<String> {
    nn.attributes.get("func").map(Param::attr_text)
}

/// 先頭から、空でない最初のもの（Python の `a or b or c`）。
fn first_nonempty(opts: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    opts.into_iter().flatten().find(|s| !s.is_empty())
}

/// `$fsm` をノードにする。表の解読（`fsm::decode`）の結果は `Node::fsm_info` に入り、
/// 入力ピンの名前（ネット名・式・`in<i>`）と出力の名前（ネット名か遷移表から決めた名前）にも使う。
fn fsm_node(
    cname: &str,
    c: &YCell,
    m: &YModule,
    owners: &Owners,
    drivers: &Drivers<'_>,
    pre: &PreInfo,
) -> Node {
    let prm = &c.parameters;
    let conn = &c.connections;
    let name = prm.get("NAME").map_or_else(
        || cname.to_string(),
        |p| p.attr_text().trim_start_matches('\\').to_string(),
    );
    let mut n = Node::new(cname, NodeKind::Fsm, name.clone());

    // 状態の名前：FSM 抽出で元の state 信号は消えるので、残っていればそのネット、
    // 無ければ flatten 前の enum_value_<符号> 属性から取る
    let nn = m.netnames.get(&name);
    let mut enum_names: IndexMap<String, String> = nn
        .map(|nn| {
            nn.attributes
                .iter()
                .filter_map(|(k, v)| {
                    k.strip_prefix("enum_value_").map(|code| {
                        (
                            code.to_string(),
                            v.attr_text().trim_start_matches('\\').to_string(),
                        )
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    if enum_names.is_empty() {
        enum_names = pre.enums.get(&name).cloned().unwrap_or_default();
    }
    let raw = FsmRaw {
        params: prm.iter().map(|(k, v)| (k.clone(), v.text())).collect(),
        enum_names,
    };

    let ctrl_in_bits = conn.get("CTRL_IN").map_or(&[][..], Vec::as_slice);
    let ctrl_out_bits = conn.get("CTRL_OUT").map_or(&[][..], Vec::as_slice);
    let namer = Namer { owners, drivers };
    let input_names: Vec<String> = ctrl_in_bits
        .iter()
        .enumerate()
        .map(|(i, b)| namer.input_name(i, b))
        .collect();
    // 出力のネット名（`$` を含む内部名は使わない）。無いものは遷移表から決める
    let output_nets: Vec<Option<String>> = ctrl_out_bits
        .iter()
        .map(|b| owners.net_label(b))
        .collect();
    let info = fsm::decode(&name, &raw, &input_names, &output_nets);

    for (i, b) in ctrl_in_bits.iter().enumerate() {
        n.ins.push(InPin {
            name: format!("I{i}"),
            bits: vec![*b],
            side: Side::Left,
            label: input_names[i].clone(),
            inverted: false,
            kind: PinKind::Control,
        });
    }
    if let Some(arst) = conn.get("ARST") {
        let pol = prm.get("ARST_POLARITY").map_or(1, Param::as_int);
        n.ins.push(InPin {
            name: "ARST".to_string(),
            bits: arst.clone(),
            side: Side::Left,
            label: "CLR".to_string(),
            inverted: pol == 0,
            kind: PinKind::Control,
        });
    }
    for (j, b) in ctrl_out_bits.iter().enumerate() {
        n.outs.push(OutPin {
            name: format!("O{j}"),
            bits: vec![*b],
            label: info.outputs.get(j).map(|o| o.label.clone()),
        });
    }
    n.fsm_info = Some(info);
    n.src = nn.and_then(|nn| src_of(&nn.attributes)).or_else(|| src_of(&c.attributes));
    n.func = first_nonempty([
        owners.first_func(ctrl_out_bits),
        nn.and_then(net_attr_func),
        pre.funcs.get(&name).cloned(),
    ]);
    n
}

fn mem_node(cname: &str, c: &YCell, m: &YModule, owners: &Owners) -> Node {
    let prm = &c.parameters;
    let conn = &c.connections;
    let memid = prm.get("MEMID").map_or_else(
        || cname.to_string(),
        |p| p.attr_text().trim_start_matches('\\').to_string(),
    );
    let mut n = Node::new(cname, NodeKind::Mem, memid.clone());
    n.src = m
        .netnames
        .get(&memid)
        .and_then(|nn| src_of(&nn.attributes))
        .or_else(|| src_of(&c.attributes));
    n.mem = Some(MemInfo {
        depth: u64::try_from(int_param(prm, "SIZE")).unwrap_or(0),
        width: u64::try_from(int_param(prm, "WIDTH")).unwrap_or(0),
        sync_read: prm.get("RD_CLK_ENABLE").is_some_and(|p| p.as_int() != 0),
    });
    for (pin, label) in [
        ("WR_DATA", "WD"),
        ("WR_ADDR", "WA"),
        ("WR_EN", "WE"),
        ("RD_ADDR", "RA"),
        ("RD_EN", "RE"),
    ] {
        let Some(bits) = conn.get(pin) else { continue };
        // 定数だけのピン（常に読む RD_EN など）は描かない
        if !bits.iter().any(Bit::is_net) {
            continue;
        }
        let mut bits = bits.clone();
        // ビットごとの書き込み許可が全部同じ信号なら 1 本にまとめる
        if pin == "WR_EN" && bits.iter().all(|b| *b == bits[0]) {
            bits.truncate(1);
        }
        n.ins.push(InPin {
            name: pin.to_string(),
            bits,
            side: Side::Left,
            label: label.to_string(),
            inverted: false,
            // 書き込みデータだけがデータ。アドレスと許可は選択なので制御
            kind: if pin == "WR_DATA" {
                PinKind::Data
            } else {
                PinKind::Control
            },
        });
    }
    let rd = conn.get("RD_DATA").cloned().unwrap_or_default();
    n.func = owners.first_func(&rd);
    n.outs.push(OutPin {
        name: "RD_DATA".to_string(),
        bits: rd,
        label: Some("RD".to_string()),
    });
    n
}

fn comb_node(cname: &str, c: &YCell, owners: &Owners) -> Node {
    let conn = &c.connections;
    let prm = &c.parameters;
    let op = cell_op(&c.ty);
    let mut n = Node::new(cname, NodeKind::Comb, cname);
    let get = |k: &str| conn.get(k).cloned().unwrap_or_default();
    let left = |name: String, bits: Vec<Bit>, label: String| InPin {
        name,
        bits,
        side: Side::Left,
        label,
        inverted: false,
        kind: PinKind::Data,
    };
    let select = |bits: Vec<Bit>| InPin {
        name: "S".to_string(),
        bits,
        side: Side::Bottom,
        label: String::new(),
        inverted: false,
        kind: PinKind::Control,
    };
    match op {
        CellOp::Pmux => {
            let w = usize::try_from(int_param(prm, "WIDTH")).unwrap_or(0);
            let sw = usize::try_from(int_param(prm, "S_WIDTH")).unwrap_or(0);
            n.ins.push(left("A".into(), get("A"), "d".into()));
            let b = get("B");
            for i in 0..sw {
                let slice = b
                    .get(i * w..(i + 1) * w)
                    .map(<[Bit]>::to_vec)
                    .unwrap_or_default();
                n.ins.push(left(format!("B{i}"), slice, i.to_string()));
            }
            n.ins.push(select(get("S")));
        }
        CellOp::Mux => {
            n.ins.push(left("A".into(), get("A"), "0".into()));
            n.ins.push(left("B".into(), get("B"), "1".into()));
            n.ins.push(select(get("S")));
        }
        _ => {
            let mut pins: Vec<&String> = conn.keys().collect();
            pins.sort();
            for pin in pins {
                if c.port_directions.get(pin).is_some_and(|d| d == "input") {
                    n.ins.push(left(pin.clone(), get(pin), String::new()));
                }
            }
        }
    }
    let mut pins: Vec<&String> = conn.keys().collect();
    pins.sort();
    for pin in pins {
        if c.port_directions.get(pin).is_some_and(|d| d == "output") {
            n.outs.push(OutPin {
                name: pin.clone(),
                bits: get(pin),
                label: None,
            });
        }
    }
    // 出力ネットの func 属性（複数あれば最後のもの）
    for pin in &n.outs {
        for b in &pin.bits {
            for &(ni, _) in owners.of(b) {
                if let Some(f) = &owners.nets[ni].func {
                    n.func = Some(f.clone());
                }
            }
        }
    }
    // 名前付きの出力ネット（assign の wire など）は図に添える。出力ピンが複数なら後のものが勝つ
    for pin in &n.outs {
        let cands = pin.bits.first().map_or(&[][..], |b| owners.of(b));
        if let Some(&(ni, _)) = cands
            .iter()
            .min_by_key(|&&(ni, _)| owners.nets[ni].name.chars().count())
        {
            n.net = Some(owners.nets[ni].name.clone());
        }
    }
    n.written_in = written_in(cname);
    n.src = src_of(&c.attributes);
    n.op = Some(op);
    n
}

/// セル名 `$flatten\<inst>.$…` の `<inst>`（入れ子は `a.b`）。flatten で消える「書かれたモジュール」の手がかり。
pub(super) fn written_in(cname: &str) -> Option<String> {
    let rest = cname.strip_prefix("$flatten\\")?;
    let path = rest.split(".$").next().unwrap_or("").replace('\\', "");
    (!path.is_empty()).then_some(path)
}

/// 1 つの FF セルを 1 ビットずつの FF に分ける。D・Q とリセット値だけをビットで切り出し、
/// CE などの制御ピンは共有する。
fn split_shift_register(
    cname: &str,
    c: &YCell,
    owners: &Owners,
    pre: &PreInfo,
    nodes: &mut Vec<Node>,
) {
    let q = c.connections.get("Q").cloned().unwrap_or_default();
    let d = c.connections.get("D").cloned().unwrap_or_default();
    for (i, qb) in q.iter().enumerate() {
        let mut conn = c.connections.clone();
        conn.insert("D".to_string(), d.get(i).map(|b| vec![*b]).unwrap_or_default());
        conn.insert("Q".to_string(), vec![*qb]);
        let mut prm = c.parameters.clone();
        for k in ["SRST_VALUE", "ARST_VALUE"] {
            if let Some(v) = c.parameters.get(k) {
                let text = v.text();
                let chars: Vec<char> = text.chars().collect();
                // 幅が Q と同じなら、このビットの値だけを取り出す（文字列は MSB が先頭）
                if chars.len() == q.len()
                    && let Some(ch) = chars.get(chars.len() - 1 - i)
                {
                    prm.insert(k.to_string(), Param::Str(ch.to_string()));
                }
            }
        }
        nodes.push(ff_node(
            &format!("{cname}#{i}"),
            &prm,
            &c.attributes,
            &conn,
            owners,
            pre,
        ));
    }
}

/// flatten 後のモジュールからネットリストを作る。
pub fn build_netlist(top: &str, m: &YModule, pre: &PreInfo) -> Netlist {
    let owners = Owners::new(m);
    // FSM の入力を式にするときだけ要る
    let drivers = if m.cells.values().any(|c| c.ty == "$fsm") {
        Drivers::new(m)
    } else {
        Drivers::empty()
    };
    let mut nodes: Vec<Node> = Vec::new();

    for (pname, p) in &m.ports {
        match p.direction.as_str() {
            "input" => {
                let mut n = Node::new(format!("in:{pname}"), NodeKind::In, pname.clone());
                n.src = m.netnames.get(pname).and_then(|nn| src_of(&nn.attributes));
                n.outs.push(OutPin {
                    name: "Y".to_string(),
                    bits: p.bits.clone(),
                    label: None,
                });
                nodes.push(n);
            }
            "output" => {
                let mut n = Node::new(format!("out:{pname}"), NodeKind::Out, pname.clone());
                n.src = m.netnames.get(pname).and_then(|nn| src_of(&nn.attributes));
                n.ins.push(InPin {
                    name: "A".to_string(),
                    bits: p.bits.clone(),
                    side: Side::Left,
                    label: String::new(),
                    inverted: false,
                    kind: PinKind::Data,
                });
                nodes.push(n);
            }
            _ => {}
        }
    }

    for (cname, c) in &m.cells {
        if c.ty == "$scopeinfo" {
            continue;
        }
        if c.ty == "$fsm" {
            nodes.push(fsm_node(cname, c, m, &owners, &drivers, pre));
        } else if c.ty == "$mem_v2" || c.ty == "$mem" {
            nodes.push(mem_node(cname, c, m, &owners));
        } else if is_ff(c) && is_shift_register(&c.connections) {
            split_shift_register(cname, c, &owners, pre, &mut nodes);
        } else if is_ff(c) {
            nodes.push(ff_node(
                cname,
                &c.parameters,
                &c.attributes,
                &c.connections,
                &owners,
                pre,
            ));
        } else {
            nodes.push(comb_node(cname, c, &owners));
        }
    }
    let mut nl = Netlist::new(top, nodes);
    nl.instances = pre.instances.clone();
    nl.nets = super::owner::net_names(m, pre);
    super::owner::assign_owners(&mut nl);
    tidy_names(&mut nl);
    nl
}

/// 図・表に出る名前（ノード名・ピンの表示名・ネット名）から、`$func$` の後ろのソースのパスのフォルダを取る。
/// 持ち主の決定（名前の接頭辞）が済んだあとにする。
fn tidy_names(nl: &mut Netlist) {
    use crate::frontend::tidy_name;
    let fix = |s: &mut String| {
        if s.contains("$func$") {
            *s = tidy_name(s);
        }
    };
    for n in &mut nl.nodes {
        fix(&mut n.name);
        if let Some(s) = n.net.as_mut() {
            fix(s);
        }
        for p in &mut n.ins {
            fix(&mut p.label);
        }
        for o in &mut n.outs {
            if let Some(s) = o.label.as_mut() {
                fix(s);
            }
        }
    }
    for net in &mut nl.nets {
        fix(&mut net.name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owners_of(json: &str) -> Owners {
        let m: YModule = serde_json::from_str(json).expect("test json");
        Owners::new(&m)
    }

    #[test]
    fn written_in_names_the_instance() {
        assert_eq!(written_in("$flatten\\u_dp.$add$x.sv:3$4").as_deref(), Some("u_dp"));
        assert_eq!(
            written_in("$flatten\\u_a.\\u_b.$eq$x.sv:3$4").as_deref(),
            Some("u_a.u_b")
        );
        assert_eq!(written_in("$add$x.sv:3$4"), None);
    }

    /// 同じビットを持つ名前が複数あるとき、ポート名を下げる（sat_r が u_fifo.wr_data にならない）。
    #[test]
    fn register_name_lowers_port_names() {
        // ポート名（u_fifo.wd）のほうが短いので、下げる規則が無ければそちらが選ばれる
        let owners = owners_of(
            r#"{"netnames":{
                "u_fifo.wd": {"bits":[5,6,7], "attributes":{}},
                "u_dp.sat_r": {"bits":[5,6,7], "attributes":{}}
            }}"#,
        );
        let bits = [Bit::Net(5), Bit::Net(6), Bit::Net(7)];
        let none = PreInfo::default();
        assert_eq!(owners.reg_label(&bits, &none).0.as_deref(), Some("u_fifo.wd"));
        let mut pre = PreInfo::default();
        pre.port_nets.insert("u_fifo.wd".to_string());
        assert_eq!(owners.reg_label(&bits, &pre).0.as_deref(), Some("u_dp.sat_r"));
    }

    #[test]
    fn register_name_priorities_and_slices() {
        let owners = owners_of(
            r#"{"netnames":{
                "deep.er.name": {"bits":[1,2,3,4], "attributes":{}},
                "v": {"bits":[1,2,3,4], "attributes":{"func":"ctrl"}}
            }}"#,
        );
        let pre = PreInfo::default();
        let all = [Bit::Net(1), Bit::Net(2), Bit::Net(3), Bit::Net(4)];
        // func を持つものは、階層が深い候補にも勝つ
        let (label, func) = owners.reg_label(&all, &pre);
        assert_eq!(label.as_deref(), Some("v"));
        assert_eq!(func.as_deref(), Some("ctrl"));
        // 一部だけなら name[hi:lo] / name[i]
        assert_eq!(
            owners.reg_label(&[Bit::Net(2), Bit::Net(3)], &pre).0.as_deref(),
            Some("v[2:1]")
        );
        assert_eq!(owners.reg_label(&[Bit::Net(3)], &pre).0.as_deref(), Some("v[2]"));
        // 候補が無ければ名前なし（呼び出し側がセル名で補う）
        assert_eq!(owners.reg_label(&[Bit::Net(99)], &pre), (None, None));
        assert_eq!(owners.reg_label(&[Bit::Zero], &pre), (None, None));
    }

    #[test]
    fn register_name_ties_go_to_the_first_candidate() {
        let owners = owners_of(
            r#"{"netnames":{
                "ab": {"bits":[1], "attributes":{}},
                "cd": {"bits":[1], "attributes":{}}
            }}"#,
        );
        let label = owners.reg_label(&[Bit::Net(1)], &PreInfo::default()).0;
        assert_eq!(label.as_deref(), Some("ab"));
    }

    /// 式の名前の試験用の小さなモジュール。1 ビットのネット x(10) a(50) b(51) と、cnt(20..22)、
    /// 4 つ続く !（10→11→12→13→14）、比較 cnt==3'd3（→30）、a&b（→31）、a^b（→32）、
    /// 互いを入力にする 2 つの比較（→40, →41）。
    const EXPR_MODULE: &str = r#"{
      "netnames": {
        "x":   {"hide_name":0, "bits":[10], "attributes":{}},
        "cnt": {"hide_name":0, "bits":[20,21,22], "attributes":{}},
        "a":   {"hide_name":0, "bits":[50], "attributes":{}},
        "b":   {"hide_name":0, "bits":[51], "attributes":{}},
        "$internal": {"hide_name":1, "bits":[60], "attributes":{}},
        "a_very_long_signal_name_for_testing_the_limit_1": {"hide_name":0, "bits":[80], "attributes":{}},
        "a_very_long_signal_name_for_testing_the_limit_2": {"hide_name":0, "bits":[81], "attributes":{}}
      },
      "cells": {
        "n1": {"type":"$logic_not","port_directions":{"A":"input","Y":"output"},"connections":{"A":[10],"Y":[11]}},
        "n2": {"type":"$logic_not","port_directions":{"A":"input","Y":"output"},"connections":{"A":[11],"Y":[12]}},
        "n3": {"type":"$not","port_directions":{"A":"input","Y":"output"},"connections":{"A":[12],"Y":[13]}},
        "n4": {"type":"$logic_not","port_directions":{"A":"input","Y":"output"},"connections":{"A":[13],"Y":[14]}},
        "e1": {"type":"$eq","port_directions":{"A":"input","B":"input","Y":"output"},"connections":{"A":[20,21,22],"B":["1","1","0"],"Y":[30]}},
        "g1": {"type":"$logic_and","port_directions":{"A":"input","B":"input","Y":"output"},"connections":{"A":[50],"B":[51],"Y":[31]}},
        "x1": {"type":"$xor","port_directions":{"A":"input","B":"input","Y":"output"},"connections":{"A":[50],"B":[51],"Y":[32]}},
        "l1": {"type":"$lt","port_directions":{"A":"input","B":"input","Y":"output"},"connections":{"A":[21,22],"B":["1","0"],"Y":[33]}},
        "c1": {"type":"$ge","port_directions":{"A":"input","B":"input","Y":"output"},"connections":{"A":[41],"B":[10],"Y":[40]}},
        "c2": {"type":"$ge","port_directions":{"A":"input","B":"input","Y":"output"},"connections":{"A":[40],"B":[10],"Y":[41]}},
        "q0": {"type":"$eq","port_directions":{"A":"input","B":"input","Y":"output"},"connections":{"A":[50],"B":[51],"Y":[70]}},
        "q1": {"type":"$eq","port_directions":{"A":"input","B":"input","Y":"output"},"connections":{"A":[70],"B":[50],"Y":[71]}},
        "q2": {"type":"$eq","port_directions":{"A":"input","B":"input","Y":"output"},"connections":{"A":[71],"B":[50],"Y":[72]}},
        "q3": {"type":"$eq","port_directions":{"A":"input","B":"input","Y":"output"},"connections":{"A":[72],"B":[50],"Y":[73]}},
        "q4": {"type":"$eq","port_directions":{"A":"input","B":"input","Y":"output"},"connections":{"A":[80],"B":[81],"Y":[82]}}
      }
    }"#;

    fn name_of(b: &Bit) -> String {
        let m: YModule = serde_json::from_str(EXPR_MODULE).expect("test json");
        let owners = Owners::new(&m);
        let drivers = Drivers::new(&m);
        Namer { owners: &owners, drivers: &drivers }.input_name(5, b)
    }

    #[test]
    fn fsm_input_names_are_net_names_or_short_expressions() {
        // ネット名があればそれ
        assert_eq!(name_of(&Bit::Net(10)), "x");
        // 比較は 左==右（名前の付いたベクタは名前、定数は 3'd3）
        assert_eq!(name_of(&Bit::Net(30)), "cnt==3'd3");
        // 1 ビットの NOT・AND
        assert_eq!(name_of(&Bit::Net(11)), "!x");
        assert_eq!(name_of(&Bit::Net(31)), "(a&b)");
        // 式にできない論理（XOR）は in<i>
        assert_eq!(name_of(&Bit::Net(32)), "in5");
        // 内部名（$ を含む）だけのネットは名前にならない
        assert_eq!(name_of(&Bit::Net(60)), "in5");
        // 定数の入力はその文字
        assert_eq!(name_of(&Bit::One), "1");
        assert_eq!(name_of(&Bit::Zero), "0");
    }

    #[test]
    fn expressions_stop_at_depth_two() {
        // 14 = !13、13 = !12、12 = !11、11 = !x。深さ 0・1・2 の入力までは式にする
        assert_eq!(name_of(&Bit::Net(12)), "!!x");
        // 名前のあるネット（x）は、深さが 3 になっても名前を使う
        assert_eq!(name_of(&Bit::Net(13)), "!!!x");
        // 深さ 3 の入力（11）は、名前が無いので式にせず ? にする
        assert_eq!(name_of(&Bit::Net(14)), "!!!?");
    }

    /// 比較の入れ子も、深さ 2 までで止まる（仕様書 §4.5）。Python 版は `vec` で深さを 0 に戻すので際限なく深くなる。
    /// 70 = a==b、71 = 70==a、72 = 71==a、73 = 72==a（どれも名前の無い比較の出力）
    #[test]
    fn nested_comparisons_stop_at_depth_two() {
        assert_eq!(name_of(&Bit::Net(70)), "a==b");
        // 2 段までは式になる
        assert_eq!(name_of(&Bit::Net(71)), "a==b==a");
        assert_eq!(name_of(&Bit::Net(72)), "a==b==a==a");
        // 3 段目の入力（深さ 3 の名前の無いネット）は ? になる。全体が ? だけのときに限って in<i> にする（Python 版と同じ）
        let s = name_of(&Bit::Net(73));
        assert_eq!(s, "?==a==a==a");
    }

    /// 出来た名前が 60 文字を超えたら in<i> にする（FSM の幅が実用の大きさを超えないように）。
    #[test]
    fn a_name_over_sixty_characters_becomes_in_i() {
        // 82 = L1==L2（47 + 2 + 47 文字）
        assert_eq!(name_of(&Bit::Net(82)), "in5");
        assert!(name_of(&Bit::Net(80)).chars().count() <= MAX_INPUT_NAME);
    }

    #[test]
    fn a_comparison_part_without_a_whole_net_name_is_a_question_mark() {
        // A=[21,22] は cnt の一部（先頭ビットの位置が 0 でない）なので名前にならず、2 ビットなので式にもならない
        assert_eq!(name_of(&Bit::Net(33)), "?<2'd1");
    }

    #[test]
    fn mutually_dependent_comparisons_terminate() {
        // 比較の入力が別の比較の出力で、それが元の比較の出力…と続く（組み合わせループ）。無限に降りない
        let s = name_of(&Bit::Net(40));
        assert!(s.contains('?') && s.len() < MAX_INPUT_NAME, "{s}");
    }
}
