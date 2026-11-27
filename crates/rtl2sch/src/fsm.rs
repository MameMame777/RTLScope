//! `$fsm` の解読と状態遷移図（仕様書 §4.5・§2.4）。
//!
//! この中は Yosys のセル名を見ない。フロントエンドが `FsmRaw`（`$fsm` の生のパラメータと enum 名）と、
//! 入力・出力のネットの名前（式にするには Yosys のセルとネット名の表が要るのでフロントエンドで作る）を渡し、
//! ここが「表の解読・状態名・出力名の決め方・dot の文字列・dot の起動」を受け持つ。
//!
//! 壊れたパラメータ（長さが合わない表・2 進でない文字・STATE_RST が範囲外）では panic せず、
//! 読める所まで読んで `FsmInfo::warnings` に理由を残す（読めなかった状態・遷移は結果に入らない）。

use std::collections::BTreeSet;
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use thiserror::Error;

pub use crate::netlist::FsmRaw;
use crate::netlist::{Netlist, NodeId};

/// 遷移条件の 1 ビット。`-` は「無関係」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tri {
    /// 0
    Zero,
    /// 1
    One,
    /// 無関係（`-`）
    Any,
}

/// 状態 1 つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsmState {
    /// enum の名前。無ければ `S<符号>`
    pub name: String,
    /// 符号（2 進の文字列。`STATE_TABLE` の MSB が先頭のまま）
    pub code: String,
}

/// 遷移 1 本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsmTransition {
    /// 元の状態（`FsmInfo::states` の添字）
    pub from: usize,
    /// 先の状態
    pub to: usize,
    /// 添字 k が `CTRL_IN` のビット k の条件
    pub ctrl_in: Vec<Tri>,
    /// 添字 j が `CTRL_OUT` のビット j の値（`0` `1`、それ以外は Yosys が書いたまま）
    pub ctrl_out: Vec<char>,
}

/// 出力の名前の決まり方。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputForm {
    /// ネット名があった
    Net,
    /// 入力に依らず、1 になる状態が 1 つ（`st==RUN`）
    Equals(usize),
    /// 入力に依らず、0 になる状態が 1 つ（`st!=IDLE`）
    NotEquals(usize),
    /// 入力に依らず、1 になる状態が 0 個か 2 個以上（`st∈{A,B}`）
    OneOf(Vec<usize>),
    /// 入力に依存する（`f(st,in)`）
    Function,
}

/// 出力 1 ビットの名前と、その決まり方。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsmOutput {
    /// 図に書く名前（ネット名か、`st==RUN` などの式）。
    pub label: String,
    /// 名前の決まり方。
    pub form: OutputForm,
}

/// 解読した FSM。画面や MCP が文字列の表を読まずに済むよう、構造体で持つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsmInfo {
    /// `NAME`（先頭の `\` は除く）。`インスタンス階層.信号名`
    pub name: String,
    /// 信号名の最後の要素（`u_ctrl.st` → `st`）
    pub signal: String,
    /// 状態（`STATE_TABLE` の右から並べた順）。
    pub states: Vec<FsmState>,
    /// リセット状態（`states` の添字）。範囲外なら `None`
    pub reset: Option<usize>,
    /// `CTRL_IN` の各ビットの名前（ネット名・式・`in<i>`）
    pub inputs: Vec<String>,
    /// `CTRL_OUT` の各ビットの名前
    pub outputs: Vec<FsmOutput>,
    /// 遷移（`TRANS_TABLE` の右から並べた順。読めなかったものは入らない）。
    pub transitions: Vec<FsmTransition>,
    /// 読めなかった所の理由
    pub warnings: Vec<String>,
}

/// 警告を溜めすぎない上限（壊れた表が巨大でも、メッセージで埋まらないように）。
const MAX_WARNINGS: usize = 20;

struct Warnings(Vec<String>);

impl Warnings {
    fn add(&mut self, msg: String) {
        if self.0.len() < MAX_WARNINGS && !self.0.contains(&msg) {
            self.0.push(msg);
        }
    }
}

/// 2 進の文字列を数にする。空は 0（`STATE_NUM_LOG2` が 0 のとき状態の欄は空になる）。2 進でなければ `None`。
fn bin_value(s: &[char]) -> Option<usize> {
    let mut v: usize = 0;
    for c in s {
        let d = match c {
            '0' => 0,
            '1' => 1,
            _ => return None,
        };
        v = v.checked_mul(2)?.checked_add(d)?;
    }
    Some(v)
}

/// パラメータを数として読む。無い・2 進でない・大きすぎるときは警告して 0。
fn param_num(raw: &FsmRaw, key: &str, warn: &mut Warnings) -> usize {
    match raw.params.get(key) {
        None => {
            warn.add(format!("パラメータ {key} が無い（0 として読む）"));
            0
        }
        Some(v) => {
            let chars: Vec<char> = v.chars().collect();
            bin_value(&chars).unwrap_or_else(|| {
                warn.add(format!("パラメータ {key} が 2 進の数として読めない: {v:?}（0 として読む）"));
                0
            })
        }
    }
}

/// `$fsm` のパラメータと名前から、FSM を解読する。
///
/// - `name`：`NAME`（`\` は除いたもの）
/// - `input_names`：`CTRL_IN` の各ビットの名前（ピンのある分だけ）
/// - `output_nets`：`CTRL_OUT` の各ビットのネット名。無いものは遷移表から決める
///
/// 文字列は MSB が先頭なので、表は右端（LSB 側）から切る。
pub fn decode(
    name: &str,
    raw: &FsmRaw,
    input_names: &[String],
    output_nets: &[Option<String>],
) -> FsmInfo {
    let mut warn = Warnings(Vec::new());
    let signal = name.rsplit('.').next().unwrap_or(name).to_string();

    let state_bits = param_num(raw, "STATE_BITS", &mut warn);
    let state_num = param_num(raw, "STATE_NUM", &mut warn);
    let log2 = param_num(raw, "STATE_NUM_LOG2", &mut warn);
    let ctrl_in_w = param_num(raw, "CTRL_IN_WIDTH", &mut warn);
    let ctrl_out_w = param_num(raw, "CTRL_OUT_WIDTH", &mut warn);
    let trans_num = param_num(raw, "TRANS_NUM", &mut warn);
    // STATE_RST が無いときは 0（Python 版と同じ）。あっても読めなければ警告して 0
    let reset_raw = if raw.params.contains_key("STATE_RST") {
        param_num(raw, "STATE_RST", &mut warn)
    } else {
        0
    };

    // ---- 状態の表：状態 i の符号 = 右から i 番目の STATE_BITS 文字 ----
    if !raw.params.contains_key("STATE_TABLE") {
        warn.add("パラメータ STATE_TABLE が無い".to_string());
    }
    let state_table: Vec<char> = raw
        .params
        .get("STATE_TABLE")
        .map(|s| s.chars().collect())
        .unwrap_or_default();
    let mut states: Vec<FsmState> = Vec::new();
    if state_bits == 0 {
        if state_num > 0 {
            warn.add("STATE_BITS が 0 なので状態の表を切れない".to_string());
        }
    } else {
        for i in 0..state_num {
            // (i + 1) * state_bits が表の長さを超えたら、そこから先は読めない
            let Some(need) = i.checked_add(1).and_then(|k| k.checked_mul(state_bits)) else {
                break;
            };
            let Some(start) = state_table.len().checked_sub(need) else {
                warn.add(format!(
                    "STATE_TABLE（{} 文字）が短く、状態 {i} 以降を読めない（STATE_NUM={state_num}, STATE_BITS={state_bits}）",
                    state_table.len()
                ));
                break;
            };
            let code: String = state_table[start..start + state_bits].iter().collect();
            if code.chars().any(|c| c != '0' && c != '1') {
                warn.add(format!("状態 {i} の符号に 2 進でない文字がある: {code:?}"));
            }
            let name = raw
                .enum_names
                .get(&code)
                .cloned()
                .unwrap_or_else(|| format!("S{code}"));
            states.push(FsmState { name, code });
        }
    }

    // ---- 遷移の表：エントリ i = 右から i 番目の塊。塊の中は state_in, ctrl_in, state_out, ctrl_out ----
    if !raw.params.contains_key("TRANS_TABLE") {
        warn.add("パラメータ TRANS_TABLE が無い".to_string());
    }
    let trans_table: Vec<char> = raw
        .params
        .get("TRANS_TABLE")
        .map(|s| s.chars().collect())
        .unwrap_or_default();
    let entry = log2
        .saturating_add(ctrl_in_w)
        .saturating_add(log2)
        .saturating_add(ctrl_out_w);
    let mut transitions: Vec<FsmTransition> = Vec::new();
    if entry == 0 {
        if trans_num > 0 {
            warn.add("遷移の 1 エントリの長さが 0 なので表を切れない".to_string());
        }
    } else {
        for i in 0..trans_num {
            let Some(need) = i.checked_add(1).and_then(|k| k.checked_mul(entry)) else {
                break;
            };
            let Some(start) = trans_table.len().checked_sub(need) else {
                warn.add(format!(
                    "TRANS_TABLE（{} 文字）が短く、遷移 {i} 以降を読めない（TRANS_NUM={trans_num}, 1 エントリ {entry} 文字）",
                    trans_table.len()
                ));
                break;
            };
            let e = &trans_table[start..start + entry];
            let (si, rest) = e.split_at(log2);
            let (ci, rest) = rest.split_at(ctrl_in_w);
            let (so, co) = rest.split_at(log2);
            let (Some(from), Some(to)) = (bin_value(si), bin_value(so)) else {
                warn.add(format!("遷移 {i} の状態の欄が 2 進として読めない（読み飛ばす）"));
                continue;
            };
            if from >= states.len() || to >= states.len() {
                warn.add(format!(
                    "遷移 {i} が状態 {from}→{to} を指すが、読めた状態は {} 個（読み飛ばす）",
                    states.len()
                ));
                continue;
            }
            // 文字は右から k 番目がビット k
            let ctrl_in: Vec<Tri> = ci
                .iter()
                .rev()
                .map(|c| match c {
                    '1' => Tri::One,
                    '0' => Tri::Zero,
                    '-' => Tri::Any,
                    other => {
                        warn.add(format!("遷移条件に 1・0・- 以外の文字 {other:?} がある（無関係として読む）"));
                        Tri::Any
                    }
                })
                .collect();
            let ctrl_out: Vec<char> = co.iter().rev().copied().collect();
            transitions.push(FsmTransition {
                from,
                to,
                ctrl_in,
                ctrl_out,
            });
        }
    }

    let reset = if reset_raw < states.len() {
        Some(reset_raw)
    } else {
        warn.add(format!(
            "STATE_RST={reset_raw} が範囲外（状態は {} 個）。リセット状態は無いものとして描く",
            states.len()
        ));
        None
    };

    // 名前を持つのはピンのある分だけ。表の条件が指す、ピンの無いビットの名前は dot の項でその場で `in<k>` にする
    // （壊れた CTRL_IN_WIDTH が大きくても、`in<k>` を大量に作らない）
    let inputs: Vec<String> = input_names.to_vec();
    let outputs: Vec<FsmOutput> = output_nets
        .iter()
        .enumerate()
        .map(|(j, net)| output_name(&signal, j, net.as_deref(), &states, &transitions))
        .collect();

    FsmInfo {
        name: name.to_string(),
        signal,
        states,
        reset,
        inputs,
        outputs,
        transitions,
        warnings: warn.0,
    }
}

/// 出力 j の名前。ネット名があればそれ。無ければ遷移表から決める（仕様書 §4.5）。
///
/// どの状態でも入力に依らず値が決まる（Moore）なら、1 になる状態が 1 つのとき `st==RUN`、
/// 0 になる状態が 1 つのとき `st!=IDLE`、それ以外は `st∈{A,B}`。入力に依存する（Mealy）なら `f(st,in)`。
fn output_name(
    sig: &str,
    j: usize,
    net: Option<&str>,
    states: &[FsmState],
    trans: &[FsmTransition],
) -> FsmOutput {
    if let Some(n) = net {
        return FsmOutput {
            label: n.to_string(),
            form: OutputForm::Net,
        };
    }
    // 状態ごとに、その状態から出る遷移が出力 j に出す値の集合
    let mut per: Vec<BTreeSet<char>> = vec![BTreeSet::new(); states.len()];
    for t in trans {
        if let Some(c) = t.ctrl_out.get(j)
            && let Some(set) = per.get_mut(t.from)
        {
            set.insert(*c);
        }
    }
    if per.iter().any(|v| v.len() > 1) {
        return FsmOutput {
            label: format!("f({sig},in)"),
            form: OutputForm::Function,
        };
    }
    let only = |v: &BTreeSet<char>, c: char| v.len() == 1 && v.contains(&c);
    let on: Vec<usize> = (0..states.len()).filter(|&s| only(&per[s], '1')).collect();
    let off: Vec<usize> = (0..states.len()).filter(|&s| only(&per[s], '0')).collect();
    if let [s] = on.as_slice() {
        FsmOutput {
            label: format!("{sig}=={}", states[*s].name),
            form: OutputForm::Equals(*s),
        }
    } else if let [s] = off.as_slice() {
        FsmOutput {
            label: format!("{sig}!={}", states[*s].name),
            form: OutputForm::NotEquals(*s),
        }
    } else {
        let names: Vec<&str> = on.iter().map(|&s| states[s].name.as_str()).collect();
        FsmOutput {
            label: format!("{sig}∈{{{}}}", names.join(",")),
            form: OutputForm::OneOf(on),
        }
    }
}

// ---------------------------------------------------------------- dot

/// dot の引用符つき文字列に入れる文字を逃がす。Python 版はしていないので、`"` や `\` を含む名前で dot が壊れる。
pub fn dot_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            // 改行は dot の改行（`\n`）にする
            '\n' => o.push_str("\\n"),
            '\r' => {}
            c => o.push(c),
        }
    }
    o
}

/// 状態遷移図（Graphviz dot）の文字列。Python 版の `fsm_dot` と同じ並び・同じ文字（末尾の改行も無い）。
///
/// 否定は名前の前に `!` を付けるだけ（`!cnt==3'd3`）。括弧は付けない（Python 版のまま）。
pub fn dot(info: &FsmInfo) -> String {
    let mut lines: Vec<String> = vec![
        "digraph fsm {".to_string(),
        "rankdir=LR; bgcolor=\"white\";".to_string(),
        "node [shape=circle, fontname=\"Helvetica\", fontsize=12, width=0.9, fixedsize=true];".to_string(),
        "edge [fontname=\"Helvetica\", fontsize=10];".to_string(),
        format!(
            "label=\"{}\"; labelloc=t; fontname=\"Helvetica\"; fontsize=14;",
            dot_escape(&info.name)
        ),
        "rst [shape=point, width=0.12];".to_string(),
    ];
    for (i, s) in info.states.iter().enumerate() {
        let shape = if info.reset == Some(i) {
            ", shape=doublecircle"
        } else {
            ""
        };
        lines.push(format!(
            "S{i} [label=\"{}\\n{}\"{shape}];",
            dot_escape(&s.name),
            dot_escape(&s.code)
        ));
    }
    if let Some(r) = info.reset {
        lines.push(format!("rst -> S{r} [label=\"reset\"];"));
    }
    // 同じ (元, 先) の遷移は 1 本にまとめる（初めて出た順）
    let mut merged: IndexMap<(usize, usize), Vec<String>> = IndexMap::new();
    for t in &info.transitions {
        let mut terms: Vec<String> = Vec::new();
        for (k, c) in t.ctrl_in.iter().enumerate() {
            let name = info
                .inputs
                .get(k)
                .cloned()
                .unwrap_or_else(|| format!("in{k}"));
            match c {
                Tri::One => terms.push(dot_escape(&name)),
                Tri::Zero => terms.push(format!("!{}", dot_escape(&name))),
                Tri::Any => {}
            }
        }
        let cond = if terms.is_empty() {
            "1".to_string()
        } else {
            terms.join(" & ")
        };
        merged.entry((t.from, t.to)).or_default().push(cond);
    }
    for ((from, to), conds) in merged {
        let label = conds.join(" |\\n");
        let style = if from == to {
            ", color=\"#999999\", fontcolor=\"#777777\""
        } else {
            ", penwidth=1.6"
        };
        lines.push(format!("S{from} -> S{to} [label=\"{label}\"{style}];"));
    }
    lines.push("}".to_string());
    lines.join("\n")
}

/// 状態遷移図 1 枚ぶん。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsmDiagram {
    /// FSM のノード（`Netlist::nodes` の添字）。
    pub node: NodeId,
    /// FSM の名前（`u_ctrl.st`）
    pub name: String,
    /// ファイル名の中ほど（`fsm_u_ctrl_st`）。出力の拡張子を取ったものの後ろに `.` で付けて `.dot` / `.svg` にする
    pub file_stem: String,
    /// dot の文字列（`dot -Tsvg` の標準入力に渡せる）。
    pub dot: String,
}

/// ファイル名に使う部分の長さの上限（文字数）。長い名前だと Windows で `os error 123` になり、残りの FSM も書けなくなる。
const FILE_PART_MAX: usize = 80;

/// ファイル名に使えない文字を `_` にし、`FILE_PART_MAX` 文字に切る
/// （Python 版は `.` だけを `_` にする。`/` などが入るとファイルが作れない）。
fn file_part(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '.' | '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .take(FILE_PART_MAX)
        .collect()
}

/// ネットリストの全 FSM の状態遷移図（ノードの並びの順）。
///
/// ファイル名は `fsm_<信号名の . を _ にしたもの>`（名前の部分は 80 文字まで）。別々の FSM が同じ名前になるとき
/// （`a.b` と `a_b`、切り詰めた結果の一致）は、後のものに `_2` `_3` を付けて、上書きし合わないようにする。
/// 一意かどうかは小文字にそろえて見る（Windows は大文字小文字を区別しないので、`ab` と `AB` が同じファイルになる）。
pub fn diagrams(nl: &Netlist) -> Vec<FsmDiagram> {
    let all: Vec<NodeId> = (0..nl.nodes.len()).collect();
    diagrams_of(nl, &all)
}

/// `diagrams` のうち、`ids`（添字の昇順）のノードの FSM だけ（選んで描くときの状態遷移図）。
pub fn diagrams_of(nl: &Netlist, ids: &[NodeId]) -> Vec<FsmDiagram> {
    let mut out: Vec<FsmDiagram> = Vec::new();
    let mut used: BTreeSet<String> = BTreeSet::new();
    for &id in ids {
        let Some(n) = nl.nodes.get(id) else { continue };
        let Some(info) = &n.fsm_info else { continue };
        let base = format!("fsm_{}", file_part(&info.name));
        let mut stem = base.clone();
        let mut k = 2;
        while used.contains(&stem.to_lowercase()) {
            stem = format!("{base}_{k}");
            k += 1;
        }
        used.insert(stem.to_lowercase());
        out.push(FsmDiagram {
            node: id,
            name: info.name.clone(),
            file_stem: stem,
            dot: dot(info),
        });
    }
    out
}

// ---------------------------------------------------------------- dot の起動

/// dot（Graphviz）を呼ぶときの失敗。
#[derive(Debug, Error)]
pub enum DotError {
    /// dot が見つからない。
    #[error(
        "dot が見つからない（探した指定: {tried}）。環境変数 RTL2SCH_DOT で場所を指定してください"
    )]
    NotFound {
        /// 探した指定（`RTL2SCH_DOT` の値か `PATH の dot`）
        tried: String,
    },
    /// dot を起動できない。
    #[error("dot を起動できない（{tool}）: {source}")]
    Spawn {
        /// 起動しようとした dot のパス
        tool: PathBuf,
        /// OS のエラー
        source: std::io::Error,
    },
    /// dot が 0 以外の終了コードで終わった。
    #[error("dot が失敗した（{status}）: {stderr}")]
    Failed {
        /// 終了状態
        status: String,
        /// 標準エラーの全文
        stderr: String,
    },
    /// 期限までに終わらず、止めた。
    #[error(
        "dot が {secs} 秒で終わらなかったので止めた（環境変数 RTL2SCH_DOT_TIMEOUT で秒数を変えられる）"
    )]
    Timeout {
        /// 待った秒数（期限）
        secs: u64,
    },
    /// 標準入出力のやり取りに失敗した。
    #[error("dot とのやり取りに失敗した: {0}")]
    Io(std::io::Error),
}

/// dot の既定の期限。状態 60・遷移 400 で 23 秒かかる実測があるので、実用の大きさは通る長さにした。
pub const DEFAULT_DOT_TIMEOUT: Duration = Duration::from_secs(30);

/// 環境変数 `RTL2SCH_DOT_TIMEOUT`（秒）があればそれ、無い・読めないときは既定の 30 秒。
pub fn dot_timeout_from_env() -> Duration {
    std::env::var("RTL2SCH_DOT_TIMEOUT")
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map_or(DEFAULT_DOT_TIMEOUT, |s| Duration::from_secs_f64(s.min(86_400.0)))
}

/// dot の場所。環境変数 `RTL2SCH_DOT` → PATH の `dot` の順（Yosys の探し方と同じ作り）。
///
/// `RTL2SCH_DOT` が指されているのに見つからないときは、PATH に落ちず `None` を返す
/// （設定の誤りを、別の dot で黙って動かして隠さない）。
pub fn locate_dot() -> Option<PathBuf> {
    // 空の環境変数は「指定なし」と同じ（`RTL2SCH_YOSYS` と同じ扱い）
    if let Some(named) = std::env::var_os("RTL2SCH_DOT").filter(|v| !v.is_empty()) {
        return crate::tool::resolve(Path::new(&named));
    }
    crate::tool::find_in_path("dot")
}

/// dot を探して起動し、dot の文字列を SVG の文字列にする。期限は `timeout`。
pub fn render_svg(dot_text: &str, timeout: Duration) -> Result<String, DotError> {
    let tool = locate_dot().ok_or_else(|| DotError::NotFound {
        tried: std::env::var("RTL2SCH_DOT")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "PATH の dot".to_string()),
    })?;
    render_svg_with(&tool, dot_text, timeout)
}

/// 指した dot で SVG にする。期限を過ぎたら dot を kill して、終わるのを待ってから `Timeout` を返す
/// （孤児を残さない）。
///
/// stdin への書き込みと stdout・stderr の読み取りは別のスレッドでする（大きな入力・出力で詰まらないように）。
/// `.bat` / `.cmd` は標準ライブラリが `cmd.exe` 経由で起動するので、kill が届くのは `cmd` だけで、その先の子は残りうる（dot 本体は `.exe`）。
pub fn render_svg_with(tool: &Path, dot_text: &str, timeout: Duration) -> Result<String, DotError> {
    let mut child = crate::tool::command_for(tool)
        .arg("-Tsvg")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| DotError::Spawn {
            tool: tool.to_path_buf(),
            source,
        })?;
    let stdin = child.stdin.take();
    let input = dot_text.as_bytes().to_vec();
    let _writer = std::thread::spawn(move || {
        if let Some(mut si) = stdin {
            let _ = si.write_all(&input);
        }
    });
    fn collect(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    }
    let out_t = collect(child.stdout.take());
    let err_t = collect(child.stderr.take());

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(DotError::Io(e));
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            // 終わるのを待つ（待たないと、終了した子が回収されずに残る）。読み取りスレッドは、
            // 孫が管を握っていると終わらないので待たない
            let _ = child.wait();
            return Err(DotError::Timeout {
                secs: timeout.as_secs(),
            });
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let stdout = out_t.join().unwrap_or_default();
    let stderr = err_t.join().unwrap_or_default();
    if !status.success() {
        return Err(DotError::Failed {
            status: status.to_string(),
            stderr: String::from_utf8_lossy(&stderr).trim().to_string(),
        });
    }
    String::from_utf8(stdout)
        .map_err(|e| DotError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 表を実物の並び（MSB が先頭＝右端が 0 番）で組み立てる。
    /// `trans` は (元, 条件の文字列, 先, 出力の文字列)。条件・出力の文字列は Yosys の表の中の並び（右がビット 0）。
    fn make(
        state_bits: usize,
        states: &[&str],
        log2: usize,
        ciw: usize,
        cow: usize,
        trans: &[(usize, &str, usize, &str)],
        rst: usize,
    ) -> FsmRaw {
        let b = |n: usize| format!("{n:032b}");
        let mut r = FsmRaw::default();
        r.params.insert("STATE_BITS".into(), b(state_bits));
        r.params.insert("STATE_NUM".into(), b(states.len()));
        r.params.insert("STATE_NUM_LOG2".into(), b(log2));
        r.params.insert("CTRL_IN_WIDTH".into(), b(ciw));
        r.params.insert("CTRL_OUT_WIDTH".into(), b(cow));
        r.params.insert("TRANS_NUM".into(), b(trans.len()));
        r.params.insert("STATE_RST".into(), b(rst));
        r.params
            .insert("STATE_TABLE".into(), states.iter().rev().copied().collect());
        let entries: Vec<String> = trans
            .iter()
            .map(|(si, ci, so, co)| {
                let s = |v: usize| {
                    if log2 == 0 {
                        String::new()
                    } else {
                        format!("{v:0log2$b}")
                    }
                };
                format!("{}{ci}{}{co}", s(*si), s(*so))
            })
            .collect();
        r.params
            .insert("TRANS_TABLE".into(), entries.iter().rev().cloned().collect());
        r
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn tables_are_cut_from_the_right_end() {
        // 状態 0 = 右端の "00"、状態 1 = "01"、状態 2 = "10"（STATE_TABLE は "100100"）
        let r = make(
            2,
            &["00", "01", "10"],
            2,
            1,
            1,
            &[(0, "1", 1, "0"), (1, "-", 2, "1")],
            0,
        );
        assert_eq!(r.params["STATE_TABLE"], "100100");
        // エントリ 0（0→1）が右端の 6 文字、エントリ 1（1→2）がその左
        assert_eq!(r.params["TRANS_TABLE"], "01-101001010");
    }

    #[test]
    fn states_and_transitions_are_read_from_the_right() {
        let r = make(
            2,
            &["00", "01", "10"],
            2,
            1,
            1,
            &[(0, "1", 1, "0"), (1, "-", 2, "1")],
            0,
        );
        let d = decode("top.st", &r, &names(&["go"]), &[None]);
        let codes: Vec<&str> = d.states.iter().map(|s| s.code.as_str()).collect();
        assert_eq!(codes, ["00", "01", "10"]);
        assert_eq!(d.states[0].name, "S00");
        assert_eq!((d.transitions[0].from, d.transitions[0].to), (0, 1));
        assert_eq!(d.transitions[0].ctrl_in, [Tri::One]);
        assert_eq!(d.transitions[0].ctrl_out, ['0']);
        assert_eq!((d.transitions[1].from, d.transitions[1].to), (1, 2));
        assert_eq!(d.transitions[1].ctrl_in, [Tri::Any]);
        assert_eq!(d.transitions[1].ctrl_out, ['1']);
        assert_eq!(d.signal, "st");
        assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    }

    #[test]
    fn one_bit_states_and_zero_width_outputs_decode() {
        // STATE_BITS = 1、STATE_NUM_LOG2 = 1、CTRL_OUT_WIDTH = 0
        let r = make(1, &["0", "1"], 1, 1, 0, &[(0, "1", 0, ""), (1, "-", 0, "")], 1);
        let d = decode("st", &r, &names(&["x"]), &[]);
        assert_eq!(d.states.len(), 2);
        assert_eq!((d.states[0].code.as_str(), d.states[1].code.as_str()), ("0", "1"));
        assert_eq!(d.reset, Some(1));
        assert_eq!((d.transitions[0].from, d.transitions[0].to), (0, 0));
        assert_eq!(d.transitions[0].ctrl_in, [Tri::One]);
        assert_eq!((d.transitions[1].from, d.transitions[1].to), (1, 0));
        assert_eq!(d.transitions[1].ctrl_in, [Tri::Any]);
        assert!(d.outputs.is_empty());
        assert!(d.transitions[0].ctrl_out.is_empty());
        assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    }

    #[test]
    fn a_single_state_fsm_has_empty_state_fields() {
        // STATE_NUM_LOG2 = 0：遷移の状態の欄が空で、状態 0 だけ
        let r = make(1, &["0"], 0, 1, 1, &[(0, "1", 0, "1")], 0);
        let d = decode("st", &r, &names(&["a"]), &[None]);
        assert_eq!(d.states.len(), 1);
        assert_eq!((d.transitions[0].from, d.transitions[0].to), (0, 0));
        assert_eq!(d.transitions[0].ctrl_in, [Tri::One]);
        assert_eq!(d.transitions[0].ctrl_out, ['1']);
        assert_eq!(d.outputs[0].label, "st==S0");
    }

    #[test]
    fn ctrl_in_chars_map_to_bits_from_the_right() {
        // CTRL_IN は 3 ビット。文字列 "10-"：右の "-" がビット 0、"0" がビット 1、"1" がビット 2
        let r = make(1, &["0", "1"], 1, 3, 0, &[(0, "10-", 1, "")], 0);
        let d = decode("st", &r, &names(&["b0", "b1", "b2"]), &[]);
        assert_eq!(d.transitions[0].ctrl_in, [Tri::Any, Tri::Zero, Tri::One]);
        // dot では、ビット 0 から順に項になる（"-" は無関係。0 は名前の前に ! を付ける）
        let g = dot(&d);
        assert!(g.contains("S0 -> S1 [label=\"!b1 & b2\", penwidth=1.6];"), "{g}");
    }

    fn one_output(states: &[&str], trans: &[(usize, &str, usize, &str)], names_: &[(&str, &str)]) -> FsmInfo {
        let log2 = if states.len() <= 1 { 0 } else { (usize::BITS - (states.len() - 1).leading_zeros()) as usize };
        let mut r = make(log2.max(1), states, log2, 1, 1, trans, 0);
        for (code, name) in names_ {
            r.enum_names.insert((*code).to_string(), (*name).to_string());
        }
        decode("u.st", &r, &names(&["go"]), &[None])
    }

    #[test]
    fn output_names_take_four_forms() {
        let enums = [("00", "A"), ("01", "B"), ("10", "C")];
        let s3 = ["00", "01", "10"];
        // 1 になる状態が 1 つ（B だけ）→ st==B
        let d = one_output(&s3, &[(0, "-", 1, "0"), (1, "-", 2, "1"), (2, "-", 0, "0")], &enums);
        assert_eq!(d.outputs[0].label, "st==B");
        assert_eq!(d.outputs[0].form, OutputForm::Equals(1));
        // 0 になる状態が 1 つ（C だけ）で、1 になる状態は 2 つ → st!=C
        let d = one_output(&s3, &[(0, "-", 1, "1"), (1, "-", 2, "1"), (2, "-", 0, "0")], &enums);
        assert_eq!(d.outputs[0].label, "st!=C");
        assert_eq!(d.outputs[0].form, OutputForm::NotEquals(2));
        // どちらでもない → st∈{A,B}
        let d = one_output(&["00", "01", "10", "11"], &[(0, "-", 1, "1"), (1, "-", 2, "1"), (2, "-", 3, "0"), (3, "-", 0, "0")], &enums);
        assert_eq!(d.outputs[0].label, "st∈{A,B}");
        assert_eq!(d.outputs[0].form, OutputForm::OneOf(vec![0, 1]));
        // 同じ状態から出る遷移で値が違う（Mealy）→ f(st,in)
        let d = one_output(&s3, &[(0, "1", 1, "1"), (0, "0", 0, "0"), (1, "-", 2, "0"), (2, "-", 0, "0")], &enums);
        assert_eq!(d.outputs[0].label, "f(st,in)");
        assert_eq!(d.outputs[0].form, OutputForm::Function);
        // 同じ状態から出る遷移が全部同じ値なら、遷移が複数でも Moore
        let d = one_output(&s3, &[(0, "1", 1, "1"), (0, "0", 0, "1"), (1, "-", 2, "0"), (2, "-", 0, "0")], &enums);
        assert_eq!(d.outputs[0].label, "st==A");
        // ネット名があれば、それを使う
        let r = make(2, &s3, 2, 1, 1, &[(0, "-", 1, "1")], 0);
        let d = decode("st", &r, &names(&["g"]), &[Some("busy".to_string())]);
        assert_eq!(d.outputs[0].label, "busy");
        assert_eq!(d.outputs[0].form, OutputForm::Net);
    }

    #[test]
    fn transitions_between_the_same_states_are_merged_and_self_loops_are_grey() {
        let r = make(
            1,
            &["0", "1"],
            1,
            1,
            0,
            &[(0, "1", 0, ""), (0, "0", 0, ""), (0, "-", 1, ""), (1, "-", 0, "")],
            0,
        );
        let d = decode("st", &r, &names(&["go"]), &[]);
        let g = dot(&d);
        assert!(g.contains("S0 -> S0 [label=\"go |\\n!go\", color=\"#999999\", fontcolor=\"#777777\"];"), "{g}");
        assert!(g.contains("S0 -> S1 [label=\"1\", penwidth=1.6];"), "{g}");
        assert!(g.contains("S1 -> S0 [label=\"1\", penwidth=1.6];"), "{g}");
        assert!(g.contains("S0 [label=\"S0\\n0\", shape=doublecircle];"), "{g}");
        assert!(g.contains("S1 [label=\"S1\\n1\"];"), "{g}");
        assert!(g.contains("rst -> S0 [label=\"reset\"];"));
        assert!(!g.ends_with('\n'));
    }

    #[test]
    fn dot_escapes_quotes_and_backslashes() {
        assert_eq!(dot_escape(r#"a"b\c"#), r#"a\"b\\c"#);
        let r = make(1, &["0", "1"], 1, 1, 0, &[(0, "0", 1, "")], 0);
        let mut d = decode("st", &r, &names(&["x\"y"]), &[]);
        d.name = "we\"ird\\name".to_string();
        d.states[0].name = "S\"0".to_string();
        let g = dot(&d);
        assert!(g.contains(r#"label="we\"ird\\name";"#), "{g}");
        assert!(g.contains(r#"label="S\"0\n0""#), "{g}");
        assert!(g.contains(r#"label="!x\"y""#), "{g}");
    }

    #[test]
    fn broken_parameters_do_not_panic() {
        // 表が短い
        let mut r = make(2, &["00", "01", "10"], 2, 1, 1, &[(0, "1", 1, "0")], 0);
        r.params.insert("STATE_TABLE".into(), "01".into());
        r.params.insert("TRANS_TABLE".into(), "1".into());
        let d = decode("st", &r, &names(&["a"]), &[None]);
        assert_eq!(d.states.len(), 1);
        assert!(d.transitions.is_empty());
        assert!(!d.warnings.is_empty());
        // 2 進でない文字
        let r = make(2, &["0x", "10"], 2, 1, 1, &[(0, "1", 1, "0")], 0);
        let d = decode("st", &r, &names(&["a"]), &[None]);
        assert!(d.warnings.iter().any(|w| w.contains("2 進でない")), "{:?}", d.warnings);
        let mut r = make(2, &["01", "10"], 2, 1, 1, &[(0, "1", 1, "0")], 0);
        r.params.insert("TRANS_TABLE".into(), "0z1100".into());
        let d = decode("st", &r, &names(&["a"]), &[None]);
        assert!(d.transitions.is_empty());
        assert!(d.warnings.iter().any(|w| w.contains("読み飛ばす")), "{:?}", d.warnings);
        // STATE_RST が範囲外
        let r = make(2, &["01", "10"], 2, 1, 1, &[(0, "1", 1, "0")], 5);
        let d = decode("st", &r, &names(&["a"]), &[None]);
        assert_eq!(d.reset, None);
        assert!(d.warnings.iter().any(|w| w.contains("STATE_RST")));
        assert!(!dot(&d).contains("rst ->"));
        // パラメータが無い・数でない
        let d = decode("st", &FsmRaw::default(), &[], &[None, None]);
        assert!(d.states.is_empty() && d.transitions.is_empty());
        assert_eq!(d.outputs.len(), 2);
        let mut r = make(2, &["01", "10"], 2, 1, 1, &[], 0);
        r.params.insert("STATE_BITS".into(), "zz".into());
        let _ = decode("st", &r, &[], &[]);
        // 巨大な個数でも、表の長さで止まる
        let mut r = make(2, &["01", "10"], 2, 1, 1, &[(0, "1", 1, "0")], 0);
        r.params.insert("TRANS_NUM".into(), "1".repeat(60));
        r.params.insert("STATE_NUM".into(), "1".repeat(60));
        r.params.insert("CTRL_IN_WIDTH".into(), "1".repeat(60));
        let d = decode("st", &r, &[], &[None]);
        assert!(d.states.len() <= 2 && d.transitions.is_empty());
        // 状態の欄が状態の数を超える遷移は読み飛ばす
        let r = make(2, &["01", "10"], 2, 1, 1, &[(3, "1", 1, "0")], 0);
        let d = decode("st", &r, &names(&["a"]), &[None]);
        assert!(d.transitions.is_empty());
        assert!(d.warnings.iter().any(|w| w.contains("読み飛ばす")));
    }

    fn net_with_fsms(fsm_names: &[&str]) -> Netlist {
        let nodes: Vec<crate::netlist::Node> = fsm_names
            .iter()
            .enumerate()
            .map(|(i, nm)| {
                let r = make(1, &["0", "1"], 1, 1, 0, &[(0, "1", 1, "")], 0);
                let mut n = crate::netlist::Node::new(format!("$fsm{i}"), crate::netlist::NodeKind::Fsm, *nm);
                n.fsm_info = Some(decode(nm, &r, &names(&["go"]), &[]));
                n
            })
            .collect();
        Netlist::new("top", nodes)
    }

    fn stems(fsm_names: &[&str]) -> Vec<String> {
        diagrams(&net_with_fsms(fsm_names)).into_iter().map(|d| d.file_stem).collect()
    }

    /// 同名・名前の変換後の衝突・大文字小文字だけの違いは、後のものに `_2` を付けて上書きを避ける。
    #[test]
    fn diagram_file_names_never_collide() {
        assert_eq!(stems(&["st", "st", "st"]), ["fsm_st", "fsm_st_2", "fsm_st_3"]);
        assert_eq!(stems(&["a.b", "a_b"]), ["fsm_a_b", "fsm_a_b_2"]);
        // Windows は大文字小文字を区別しない
        assert_eq!(stems(&["ab", "AB", "Ab"]), ["fsm_ab", "fsm_AB_2", "fsm_Ab_3"]);
        let lower: BTreeSet<String> = stems(&["ab", "AB", "Ab"]).iter().map(|s| s.to_lowercase()).collect();
        assert_eq!(lower.len(), 3);
    }

    /// 長い名前は 80 文字に切り、切った結果が同じになるものには連番を付ける。
    #[test]
    fn long_names_are_cut_to_eighty_characters_and_stay_unique() {
        let long_a = format!("{}x", "n".repeat(300));
        let long_b = format!("{}y", "n".repeat(300));
        let s = stems(&[&long_a, &long_b]);
        assert_eq!(s[0].chars().count(), 4 + 80);
        assert_eq!(s[1].chars().count(), 4 + 80 + 2);
        assert!(s[1].ends_with("_2"));
        assert_ne!(s[0].to_lowercase(), s[1].to_lowercase());
        // 全角の名前も文字数で切る（バイト数ではない）
        let wide = "あ".repeat(200);
        assert_eq!(stems(&[&wide])[0].chars().count(), 4 + 80);
    }

    /// STATE_RST が 0 でないとき、reset の矢印と二重丸はその状態に付く（9 例は全部 STATE_RST=0 なので、ここで守る）。
    #[test]
    fn the_reset_arrow_and_double_circle_follow_state_rst() {
        let r = make(2, &["00", "01", "10"], 2, 1, 0, &[(0, "1", 1, ""), (1, "1", 2, "")], 2);
        let d = decode("st", &r, &names(&["go"]), &[]);
        assert_eq!(d.reset, Some(2));
        let g = dot(&d);
        assert!(g.contains("rst -> S2 [label=\"reset\"];"), "{g}");
        assert!(g.contains("S2 [label=\"S10\\n10\", shape=doublecircle];"), "{g}");
        assert!(g.contains("S0 [label=\"S00\\n00\"];"), "{g}");
        assert!(g.contains("S1 [label=\"S01\\n01\"];"), "{g}");
        assert_eq!(g.matches("doublecircle").count(), 1);
        assert!(!g.contains("rst -> S0"));
    }

    /// 壊れた CTRL_IN_WIDTH が大きくても、入力名を水増ししない。条件が指す、ピンの無いビットはその場で in<k> にする。
    #[test]
    fn inputs_are_not_padded_to_ctrl_in_width() {
        let mut r = make(1, &["0", "1"], 1, 1, 0, &[(0, "1", 1, "")], 0);
        r.params.insert("CTRL_IN_WIDTH".into(), "1".repeat(31));
        let d = decode("st", &r, &names(&["a"]), &[]);
        assert_eq!(d.inputs, ["a"]);
        // 条件が 2 ビット、名前は 1 つ：ビット 1 は in1
        let r = make(1, &["0", "1"], 1, 2, 0, &[(0, "10", 1, "")], 0);
        let d = decode("st", &r, &names(&["a"]), &[]);
        assert_eq!(d.inputs, ["a"]);
        assert!(dot(&d).contains("S0 -> S1 [label=\"!a & in1\""), "{}", dot(&d));
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_part("u_ctrl.st"), "u_ctrl_st");
        assert_eq!(file_part("a/b:c"), "a_b_c");
    }
}
