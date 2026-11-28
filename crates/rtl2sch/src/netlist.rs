//! フロントエンドと解析・描画の境目になるネットリスト。
//!
//! 解析より後ろは Yosys のセル名（`$add` など）を見ない。フロントエンドが `CellOp` と
//! ピンの data/control の区別まで済ませて渡すので、別のフロントエンド（slang など）は
//! この型を作るだけで済む。

use indexmap::IndexMap;

use crate::fsm::FsmInfo;

/// ノードの添字（`Netlist::nodes` の位置）。
pub type NodeId = usize;

/// 配線の 1 ビット。Yosys の JSON は整数（ネット番号）か `"0" "1" "x" "z"` で書く。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bit {
    /// ネット（Yosys のネット番号）
    Net(u64),
    /// 定数 0
    Zero,
    /// 定数 1
    One,
    /// 不定（x）
    X,
    /// ハイインピーダンス（z）
    Z,
}

impl Bit {
    /// ネット（定数でない）か。
    pub fn is_net(&self) -> bool {
        matches!(self, Bit::Net(_))
    }

    /// 定数ビットの 1 文字。ネットは `None`。
    pub fn const_char(&self) -> Option<char> {
        match self {
            Bit::Net(_) => None,
            Bit::Zero => Some('0'),
            Bit::One => Some('1'),
            Bit::X => Some('x'),
            Bit::Z => Some('z'),
        }
    }
}

/// ノードの種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// 入力ポート
    In,
    /// 出力ポート
    Out,
    /// FF（`$dff` 系）
    Ff,
    /// `$fsm`
    Fsm,
    /// `$mem_v2` / `$mem`
    Mem,
    /// 組み合わせ
    Comb,
}

impl NodeKind {
    /// 段数を持つもの（FF・FSM・メモリ）。Python 版の `kind == "ff"`。
    pub fn is_state(&self) -> bool {
        matches!(self, NodeKind::Ff | NodeKind::Fsm | NodeKind::Mem)
    }
}

/// 組み合わせセルの種類。描画の記号を選ぶのに足りる粒度にしてある。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellOp {
    /// 選択器 `$mux`
    Mux,
    /// 並列選択器 `$pmux`
    Pmux,
    /// 加算 `$add`
    Add,
    /// 減算 `$sub`
    Sub,
    /// 乗算 `$mul`
    Mul,
    /// 符号反転 `$neg`
    Neg,
    /// ビットごとの AND `$and`
    And,
    /// 論理 AND `$logic_and`
    LogicAnd,
    /// 縮約 AND `$reduce_and`
    ReduceAnd,
    /// ビットごとの OR `$or`
    Or,
    /// 論理 OR `$logic_or`
    LogicOr,
    /// 縮約 OR `$reduce_or`
    ReduceOr,
    /// 縮約の真偽 `$reduce_bool`
    ReduceBool,
    /// ビットごとの XOR `$xor`
    Xor,
    /// ビットごとの XNOR `$xnor`
    Xnor,
    /// 縮約 XOR `$reduce_xor`
    ReduceXor,
    /// 縮約 XNOR `$reduce_xnor`
    ReduceXnor,
    /// ビットごとの NOT `$not`
    Not,
    /// 論理 NOT `$logic_not`
    LogicNot,
    /// 等しい `$eq`
    Eq,
    /// 等しくない `$ne`
    Ne,
    /// 小さい `$lt`
    Lt,
    /// 以下 `$le`
    Le,
    /// 大きい `$gt`
    Gt,
    /// 以上 `$ge`
    Ge,
    /// x を含めて等しい `$eqx`
    Eqx,
    /// x を含めて等しくない `$nex`
    Nex,
    /// 上のどれでもないセル。型名をそのまま持つ（描画では矩形に型名を書く）。
    Other(String),
}

impl CellOp {
    /// Yosys のセルの型名から先頭の `$` を除いたもの（`reduce_and`・`mux`・`add`。`Other` は持っている型名のまま）。
    /// 名前の無い組み合わせ出力に自動で付ける名前（`reduce_and_1`）の型の部分に使う。
    pub fn type_name(&self) -> &str {
        match self {
            CellOp::Mux => "mux",
            CellOp::Pmux => "pmux",
            CellOp::Add => "add",
            CellOp::Sub => "sub",
            CellOp::Mul => "mul",
            CellOp::Neg => "neg",
            CellOp::And => "and",
            CellOp::LogicAnd => "logic_and",
            CellOp::ReduceAnd => "reduce_and",
            CellOp::Or => "or",
            CellOp::LogicOr => "logic_or",
            CellOp::ReduceOr => "reduce_or",
            CellOp::ReduceBool => "reduce_bool",
            CellOp::Xor => "xor",
            CellOp::Xnor => "xnor",
            CellOp::ReduceXor => "reduce_xor",
            CellOp::ReduceXnor => "reduce_xnor",
            CellOp::Not => "not",
            CellOp::LogicNot => "logic_not",
            CellOp::Eq => "eq",
            CellOp::Ne => "ne",
            CellOp::Lt => "lt",
            CellOp::Le => "le",
            CellOp::Gt => "gt",
            CellOp::Ge => "ge",
            CellOp::Eqx => "eqx",
            CellOp::Nex => "nex",
            CellOp::Other(t) => t.trim_start_matches('$'),
        }
    }
}

/// ピンの辺。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// 左（入力 L）
    Left,
    /// 下（入力 B。MUX の選択）
    Bottom,
}

/// 段数を数える経路か、判断に使うだけの経路か。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PinKind {
    /// 段数を数える経路（データ）
    Data,
    /// 段数を数えない経路（選択・許可・リセットなどの制御）
    Control,
}

/// 入力ピン 1 本。
#[derive(Debug, Clone)]
pub struct InPin {
    /// Yosys のピン名（`A` `D` `Q` など）。
    pub name: String,
    /// つながっているビット（LSB が先頭）。
    pub bits: Vec<Bit>,
    /// ピンを置く辺。
    pub side: Side,
    /// 図に書くピン名（`CE` `R` など）。無ければ空。
    pub label: String,
    /// 反転入力（○）か。
    pub inverted: bool,
    /// 段数を数える経路か、制御か。
    pub kind: PinKind,
}

/// 出力ピン 1 本。
#[derive(Debug, Clone)]
pub struct OutPin {
    /// Yosys のピン名（`A` `D` `Q` など）。
    pub name: String,
    /// つながっているビット（LSB が先頭）。
    pub bits: Vec<Bit>,
    /// 図に書く出力名（メモリの `RD`、FSM の出力の名前）。
    pub label: Option<String>,
}

/// メモリのまとめ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemInfo {
    /// 語数（深さ）。
    pub depth: u64,
    /// 1 語のビット数。
    pub width: u64,
    /// 読み出しが同期か（`RD_CLK_ENABLE` が 0 でない）
    pub sync_read: bool,
}

/// `$fsm` の生の情報（解読の入力）。表の解読は `fsm::decode` がして、結果は `Node::fsm_info` に入る。
#[derive(Debug, Clone, Default)]
pub struct FsmRaw {
    /// セルのパラメータ（文字列のまま。`STATE_TABLE` `TRANS_TABLE` など）
    pub params: IndexMap<String, String>,
    /// 状態の符号（文字列）→ enum 名。flatten 前の JSON から集めたもの。
    pub enum_names: IndexMap<String, String>,
}

/// トップ（どのインスタンスにも入らない論理）を指す持ち主の名前。選ぶときも `.` と書く。
pub const TOP_OWNER: &str = ".";

/// ノードの持ち主（インスタンスの階層名）を、何から決めたか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OwnerBasis {
    /// 名前から決まった（`$flatten\u_dp.$…` の接頭辞・レジスタ名や FSM・メモリ名の階層・
    /// 接頭辞の無い素の名前 = トップ）。インスタンスが無い設計は、持ち主がトップしか無いのでこれ。
    #[default]
    Name,
    /// 名前に手がかりが無い（Yosys の最適化が作った `$auto$…` のセルなど）ので、つながり先の持ち主で決めた
    /// （まず出力側のノードの多数決、無ければ入力側）。
    Neighbors,
    /// 名前にもつながりにも手がかりが無く、トップにした。
    Top,
}

/// インスタンス 1 つ（flatten 前の階層から集めたもの）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    /// 階層名（`u_dp`、入れ子は `u_a.u_b`）。選ぶときの名前。
    pub path: String,
    /// Yosys のモジュール名（パラメータ付きは `$paramod\mod\W=s32'0…01000` のような形）。
    pub module: String,
    /// 元のモジュール名（`$paramod…` の飾りを外したもの。パラメータが無ければ `module` と同じ）。
    pub base_module: String,
    /// 親のインスタンスの階層名。トップの直下なら `.`。
    pub parent: String,
}

/// 名前付きのネット（flatten 後の `netnames` のうち、隠れていない名前）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetName {
    /// ネットの名前（`u_dp.in_valid` のような階層名つき）。
    pub name: String,
    /// ネットのビット（LSB が先頭）。
    pub bits: Vec<Bit>,
    /// ネットを持つインスタンス（名前の最も長い接頭辞が当たるもの）。無ければ `.`。
    pub owner: String,
    /// インスタンスのポートに当たるネットか（`u_dp.in_valid`。トップの本物のポートは含まない）。
    pub instance_port: bool,
}

/// 回路のノード 1 つ（FF・FSM・メモリ・組み合わせセル・入出力ポート）。
#[derive(Debug, Clone)]
pub struct Node {
    /// セル名（ポートは `in:名前` / `out:名前`、分割した FF は `セル名#i`）
    pub id: String,
    /// ノードの種類。
    pub kind: NodeKind,
    /// 組み合わせセルの種類。それ以外のノードでは `None`。
    pub op: Option<CellOp>,
    /// 図に書く名前（FF ならレジスタ名）
    pub name: String,
    /// 入力ピン（描く順）。
    pub ins: Vec<InPin>,
    /// 出力ピン。
    pub outs: Vec<OutPin>,
    /// 機能名（`(* func = "…" *)` 属性。無ければ `None`）。
    pub func: Option<String>,
    /// 名前付きの出力ネット（組み合わせセルだけ）
    pub net: Option<String>,
    /// リセット値（`SRST_VALUE` / `ARST_VALUE` の文字列。FF だけ）
    pub reset_value: Option<String>,
    /// メモリの情報（メモリのノードだけ）。
    pub mem: Option<MemInfo>,
    /// `$fsm` を解読した結果（状態・遷移・入力名・出力名・リセット状態）。`$fsm` のノードだけ。
    /// 生のパラメータ（`FsmRaw`）は解読の入力としてフロントエンドの中だけで使い、ノードには残さない
    pub fsm_info: Option<FsmInfo>,
    /// 組み合わせセルを書いたモジュール階層（`$flatten\u_dp.$add…` なら `u_dp`）
    pub written_in: Option<String>,
    /// 元のコードの位置（Yosys の `src` 属性。`ファイル:行.列-行.列`。複数なら `|` でつながったまま）。
    /// Yosys が書いたままの文字列で、変換しない（相対パスで回せば相対、絶対パスなら絶対）。
    /// FF・FSM・メモリは名前に選んだネットの `src`（宣言の行に近い）、無ければセルの `src`。
    /// 組み合わせセルはセルの `src`、ポートはポートのネットの `src`。
    pub src: Option<String>,
    /// 持ち主のインスタンスの階層名（トップは `.`）。選んで描くときに、どのインスタンスの部品かを引く。
    /// ポートは `.` のまま（ポートはインスタンスのものではない）。
    pub owner: String,
    /// `owner` を何から決めたか。
    pub owner_basis: OwnerBasis,
    /// クロックにつながるビット（FF だけ。`CLK` か `C`。無ければ空）。設計書が「クロック何系統か」を数えるのに使う。
    pub clk: Vec<Bit>,
}

impl Node {
    /// ピンも属性も空のノードを作る。
    pub fn new(id: impl Into<String>, kind: NodeKind, name: impl Into<String>) -> Self {
        Node {
            id: id.into(),
            kind,
            op: None,
            name: name.into(),
            ins: Vec::new(),
            outs: Vec::new(),
            func: None,
            net: None,
            reset_value: None,
            mem: None,
            fsm_info: None,
            written_in: None,
            src: None,
            owner: TOP_OWNER.to_string(),
            owner_basis: OwnerBasis::Name,
            clk: Vec::new(),
        }
    }

    /// 同期読み出しのメモリか（段数の増分が 2 になる）。
    pub fn sync_read(&self) -> bool {
        self.mem.as_ref().is_some_and(|m| m.sync_read)
    }
}

/// ピン単位にまとめた配線。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    /// 駆動するノード。
    pub src: NodeId,
    /// 駆動する出力ピンの名前。
    pub spin: String,
    /// 受けるノード。
    pub dst: NodeId,
    /// 受ける入力ピンの名前。
    pub dpin: String,
    /// 行き先ピンの種類（`dpin` をノードから引き直さなくて済むように持つ）
    pub dkind: PinKind,
    /// ビット数（バスなら 2 以上）。
    pub width: usize,
}

/// ポートの向き。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortDirection {
    /// 入力
    Input,
    /// 出力
    Output,
    /// 双方向
    Inout,
}

/// モジュールのポート 1 つ（flatten 前）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortInfo {
    /// ポート名
    pub name: String,
    /// 向き
    pub direction: PortDirection,
    /// 幅（ビット数）
    pub width: usize,
}

/// モジュールの中に置かれたインスタンス 1 つ（flatten 前）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceInfo {
    /// インスタンス名（先頭の `\` は除く）
    pub name: String,
    /// モジュールの型の名前（Yosys の名前のまま。`ModuleInfo` の鍵）
    pub module: String,
    /// ポート名 → 接続先の表記。親の側で名前の付いた信号の名前（複数あれば `, ` でつなぐ。
    /// 未接続は `（未接続）`、定数だけなら `3'd5` の形、名前の無い式は `（式）`）
    pub connections: IndexMap<String, String>,
}

/// flatten 前のモジュール 1 つ。設計書のポートの表・パラメータの表の材料。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModuleInfo {
    /// 元のモジュール名（`$paramod…` の飾りを外したもの）
    pub base_name: String,
    /// ポート（宣言の順）
    pub ports: Vec<PortInfo>,
    /// パラメータの既定値（`parameter_default_values`）。表に書く形の文字列
    pub parameters: IndexMap<String, String>,
    /// 中に置かれたインスタンス（書かれた順）
    pub instances: Vec<InstanceInfo>,
}

/// flatten 前の設計の情報（Yosys の `.pre` の JSON から集める）。`Netlist` には入れず、`Schematic::design` が持つ。
///
/// `from_netlist` で作った `Schematic`（Yosys の JSON を持たないもの）では空で、設計書は
/// ポートの表とパラメータの表を出さない。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DesignInfo {
    /// top から届くモジュール（Yosys の名前 → 情報。top が先、あとは見つけた順）
    pub modules: IndexMap<String, ModuleInfo>,
}

impl DesignInfo {
    /// 階層名（`u_a.u_b`。top の直下から）が指すインスタンスの、モジュールの情報と接続。
    /// 途中で見つからなければ `None`。
    pub fn instance(&self, top: &str, path: &str) -> Option<(&ModuleInfo, &InstanceInfo)> {
        let mut module = self.modules.get(top)?;
        let mut found: Option<(&ModuleInfo, &InstanceInfo)> = None;
        for part in path.split('.') {
            let inst = module.instances.iter().find(|i| i.name == part)?;
            let sub = self.modules.get(&inst.module)?;
            found = Some((sub, inst));
            module = sub;
        }
        found
    }
}

/// ノードと辺（ピン単位の配線）の集まり。
#[derive(Debug, Clone)]
pub struct Netlist {
    /// トップのモジュール名。
    pub top: String,
    /// ノード（辺の `src`/`dst` はこの添字）。
    pub nodes: Vec<Node>,
    /// 辺（ノード・入力ピン・駆動元の初出の順。解析の訪問の順に効く）。
    pub edges: Vec<Edge>,
    /// 定数を含む入力ピンの表記（ピンの横に青字で出す）。キーは (ノード, ピン名)。
    pub consts: IndexMap<(NodeId, String), String>,
    /// インスタンスの一覧（flatten 前の階層。親が先の順）。フロントエンドが階層を持たないときは空。
    pub instances: Vec<Instance>,
    /// 名前付きのネット（`netnames` のうち隠れていない名前。持ち主の決定と、自動の名前が元からある名前と重ならないようにするのに使う）。無ければ空。
    pub nets: Vec<NetName>,
}

impl Netlist {
    /// ノード列から、ビット単位の接続をピン単位の配線にまとめて作る。
    pub fn new(top: impl Into<String>, nodes: Vec<Node>) -> Self {
        let (edges, consts) = build_edges(&nodes);
        Netlist { top: top.into(), nodes, edges, consts, instances: Vec::new(), nets: Vec::new() }
    }

    /// FF・FSM・メモリ・組み合わせ回路が 1 つでもあるか。無い（ポートだけ）と、描くものが無い。
    pub fn has_logic(&self) -> bool {
        self.nodes.iter().any(|n| !matches!(n.kind, NodeKind::In | NodeKind::Out))
    }
}

/// ビット単位の接続を、ピン単位の配線（幅つき）にまとめる。
///
/// 駆動元の表は、同じビットを複数のノードが出力に持つとき後のノードが勝つ（Python 版と同じ）。
/// 辺の並びはノード・入力ピン・駆動元の初出の順で、解析の訪問の順に効くので変えない。
fn build_edges(nodes: &[Node]) -> (Vec<Edge>, IndexMap<(NodeId, String), String>) {
    let mut drv: IndexMap<u64, (NodeId, &str)> = IndexMap::new();
    for (id, n) in nodes.iter().enumerate() {
        for pin in &n.outs {
            for b in &pin.bits {
                if let Bit::Net(net) = b {
                    drv.insert(*net, (id, pin.name.as_str()));
                }
            }
        }
    }
    let mut edges = Vec::new();
    let mut consts = IndexMap::new();
    for (id, n) in nodes.iter().enumerate() {
        for pin in &n.ins {
            let mut groups: IndexMap<(NodeId, &str), usize> = IndexMap::new();
            let mut has_const = false;
            for b in &pin.bits {
                match b {
                    Bit::Net(net) => {
                        if let Some(d) = drv.get(net) {
                            *groups.entry(*d).or_insert(0) += 1;
                        }
                    }
                    _ => has_const = true,
                }
            }
            for ((src, spin), width) in groups {
                edges.push(Edge {
                    src,
                    spin: spin.to_string(),
                    dst: id,
                    dpin: pin.name.clone(),
                    dkind: pin.kind,
                    width,
                });
            }
            if has_const {
                consts.insert((id, pin.name.clone()), fmt_const(&pin.bits));
            }
        }
    }
    (edges, consts)
}

/// 定数を含むビット列の表記。
///
/// 全部 `x` なら `x`、一部だけ定数なら `{1?0}`（上位ビットが左。ネットは `?`）、
/// 全部定数なら `3'd5`（1 ビットは `5` を付けず `0`/`1`）。`z` は値としては 0 に数える（Python 版と同じ）。
pub fn fmt_const(bits: &[Bit]) -> String {
    let consts: Vec<char> = bits.iter().filter_map(Bit::const_char).collect();
    if consts.iter().all(|c| *c == 'x') {
        return "x".to_string();
    }
    if consts.len() != bits.len() {
        let s: String = bits.iter().rev().map(|b| b.const_char().unwrap_or('?')).collect();
        return format!("{{{s}}}");
    }
    let value = decimal_of_bits(bits.iter().map(|b| *b == Bit::One));
    if bits.len() > 1 { format!("{}'d{}", bits.len(), value) } else { value }
}

/// Yosys の `src` 属性（[`Node::src`]）の最初の位置を、(ファイル, 行, 列) にする。
///
/// 書き方は `ファイル:行.列-行.列` で、複数の位置は `|` でつながる（最初の 1 つだけを見る）。
/// ファイルの部分は Yosys に渡したままの文字列で、Windows の絶対パスなら `C:` の `:` を含むので、
/// 右の `:` で切る。相対パスなら Yosys を回したフォルダからの相対で、直すのは呼ぶ側の仕事。
/// 古い Yosys の `ファイル:行` のように列が無ければ、列は 1（行の頭）にする。
/// 読めない書き方（`:` が無い、行が数でない、ファイルが空）なら `None`。
pub fn src_location(src: &str) -> Option<(&str, u32, u32)> {
    let first = src.split('|').next()?.trim();
    let (file, range) = first.rsplit_once(':')?;
    if file.is_empty() {
        return None;
    }
    let start = range.split('-').next()?;
    let (line, col) = match start.split_once('.') {
        Some((line, col)) => (line.parse().ok()?, col.parse().ok()?),
        None => (start.parse().ok()?, 1),
    };
    Some((file, line, col))
}

/// 下位ビットから並んだ真偽を 10 進の文字列にする。幅の上限を置かないために、桁を自前で持つ。
pub(crate) fn decimal_of_bits(lsb_first: impl DoubleEndedIterator<Item = bool>) -> String {
    let mut digits: Vec<u8> = vec![0]; // 下位の桁が先
    for bit in lsb_first.rev() {
        let mut carry = u8::from(bit);
        for d in digits.iter_mut() {
            let v = *d * 2 + carry;
            *d = v % 10;
            carry = v / 10;
        }
        if carry > 0 {
            digits.push(carry);
        }
    }
    digits.iter().rev().map(|d| (b'0' + d) as char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn const_notation() {
        use Bit::*;
        assert_eq!(fmt_const(&[Zero, Zero, Zero]), "3'd0");
        assert_eq!(fmt_const(&[One, One, Zero]), "3'd3");
        assert_eq!(fmt_const(&[One]), "1");
        assert_eq!(fmt_const(&[Zero]), "0");
        assert_eq!(fmt_const(&[X, X, X, X]), "x");
        // 一部だけ定数：上位ビットが左で、ネットは ?
        assert_eq!(fmt_const(&[Net(7), One, Zero]), "{01?}");
        assert_eq!(fmt_const(&[One, Net(7)]), "{?1}");
        // 64 ビットを超えても桁あふれしない
        let wide = vec![One; 70];
        assert_eq!(fmt_const(&wide), format!("70'd{}", "1180591620717411303423"));
    }

    #[test]
    fn src_location_plain() {
        assert_eq!(src_location("rtl/top.sv:12.5-12.20"), Some(("rtl/top.sv", 12, 5)));
        // 列の無い古い書き方は行の頭
        assert_eq!(src_location("top.sv:7"), Some(("top.sv", 7, 1)));
    }

    #[test]
    fn src_location_takes_the_first_of_several() {
        assert_eq!(src_location("a.sv:3.1-3.9|b.sv:40.2-41.7|c.sv:1.1-1.2"), Some(("a.sv", 3, 1)));
    }

    #[test]
    fn src_location_keeps_a_drive_letter() {
        assert_eq!(
            src_location(r"C:\work\rtl\pkg.svh:88.3-88.30"),
            Some((r"C:\work\rtl\pkg.svh", 88, 3))
        );
        assert_eq!(src_location("D:/w/x.sv:2.4-2.5|e.sv:1.1-1.1"), Some(("D:/w/x.sv", 2, 4)));
    }

    #[test]
    fn src_location_of_garbage_is_none() {
        assert_eq!(src_location(""), None);
        assert_eq!(src_location("no colon here"), None);
        assert_eq!(src_location("top.sv:abc.1-2.3"), None);
        assert_eq!(src_location("top.sv:3.x-3.4"), None);
        assert_eq!(src_location(":3.1-3.4"), None);
        assert_eq!(src_location("top.sv:"), None);
    }
}
