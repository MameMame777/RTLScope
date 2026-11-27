//! flatten 前の JSON（`.pre`）から集める情報。
//!
//! flatten と FSM 抽出で、ポート名のネット・enum の名前・func 属性は消えたり、
//! 接続先のポート名と取り違えやすい形になる。元の階層のまま持っておく。

use indexmap::{IndexMap, IndexSet};

use super::json::YosysJson;
use crate::netlist::{
    Bit, DesignInfo, Instance, InstanceInfo, ModuleInfo, PortDirection, PortInfo, TOP_OWNER, fmt_const,
};

/// flatten 前の情報（Python 版の `PORT_NETS` `ENUMS` `FUNCS` をまとめたもの）。
#[derive(Debug, Clone, Default)]
pub struct PreInfo {
    /// トップのポート名と、全サブモジュールの `インスタンス階層.ポート名`。
    /// レジスタ名の候補から外す（外さないと `sat_r` が接続先の `u_fifo.wr_data` と呼ばれる）
    pub port_nets: IndexSet<String>,
    /// `階層名.信号名` → {状態の符号 → enum 名}
    pub enums: IndexMap<String, IndexMap<String, String>>,
    /// `階層名.信号名` → func 属性
    pub funcs: IndexMap<String, String>,
    /// インスタンスの一覧（親が先）。選んで描くときの名前になる
    pub instances: Vec<Instance>,
}

/// 階層を深さ優先で辿る。ネットリストの深さでスタックがあふれないよう、再帰しない。
pub fn collect_pre(pre: &YosysJson, top: &str) -> PreInfo {
    let mut info = PreInfo {
        instances: collect_instances(pre, top),
        ..PreInfo::default()
    };
    let mods = &pre.modules;
    let Some(top_mod) = mods.get(top) else {
        return info;
    };
    for p in top_mod.ports.keys() {
        info.port_nets.insert(p.clone());
    }
    // 自分自身を含む階層は無いはずだが、壊れた入力で止まらなくならないよう訪問数に上限を置く
    let mut budget = 1_000_000usize;
    let mut stack: Vec<(&str, String)> = vec![(top, String::new())];
    while let Some((mname, prefix)) = stack.pop() {
        if budget == 0 {
            break;
        }
        budget -= 1;
        let Some(m) = mods.get(mname) else { continue };
        for (nname, nn) in &m.netnames {
            let ev: IndexMap<String, String> = nn
                .attributes
                .iter()
                .filter_map(|(k, v)| {
                    k.strip_prefix("enum_value_").map(|code| {
                        (
                            code.to_string(),
                            v.attr_text().trim_start_matches('\\').to_string(),
                        )
                    })
                })
                .collect();
            if !ev.is_empty() {
                info.enums.insert(format!("{prefix}{nname}"), ev);
            }
            if let Some(f) = nn.attributes.get("func") {
                info.funcs.insert(format!("{prefix}{nname}"), f.attr_text());
            }
        }
        for (cname, c) in &m.cells {
            if let Some(sub) = mods.get(&c.ty) {
                let inst = cname.trim_start_matches('\\');
                for port in sub.ports.keys() {
                    info.port_nets.insert(format!("{prefix}{inst}.{port}"));
                }
                stack.push((c.ty.as_str(), format!("{prefix}{inst}.")));
            }
        }
    }
    info
}

/// flatten 前の階層から、インスタンスの一覧を集める。親が先（同じ親の子は書かれた順にまとめて並ぶ）。
///
/// 階層を辿るのは再帰ではなく明示スタックで、壊れた入力（自分自身を含む階層）で止まらなくなるよう訪問数に上限を置く。
/// モジュールが無い型（Yosys の内蔵セル `$add` など）の cell はインスタンスではない。
pub fn collect_instances(pre: &YosysJson, top: &str) -> Vec<Instance> {
    let mods = &pre.modules;
    let mut out = Vec::new();
    if !mods.contains_key(top) {
        return out;
    }
    let mut budget = 1_000_000usize;
    // (モジュール名, その階層名の接頭辞（`a.b.` の形か空）, その階層名（トップは `.`）)
    let mut stack: Vec<(&str, String, String)> = vec![(top, String::new(), TOP_OWNER.to_string())];
    while let Some((mname, prefix, parent)) = stack.pop() {
        if budget == 0 {
            break;
        }
        budget -= 1;
        let Some(m) = mods.get(mname) else { continue };
        let mut children: Vec<(&str, String, String)> = Vec::new();
        for (cname, c) in &m.cells {
            if !mods.contains_key(&c.ty) {
                continue;
            }
            let inst = cname.trim_start_matches('\\');
            let path = format!("{prefix}{inst}");
            out.push(Instance {
                path: path.clone(),
                module: c.ty.clone(),
                base_module: base_module_name(&c.ty),
                parent: parent.clone(),
            });
            children.push((c.ty.as_str(), format!("{path}."), path));
        }
        // 先に書かれた子を先に辿る（スタックなので逆順に積む）
        stack.extend(children.into_iter().rev());
    }
    out
}

/// Yosys のモジュール名から、元のモジュール名を取り出す。
///
/// パラメータ付きは `$paramod\mod\W=s32'0…` か、パラメータが長いとき `$paramod$<ハッシュ>\mod`（ハッシュ版）になる。
/// どちらも `\` で区切った 2 つ目が元の名前。それ以外（`mod` や `\mod`）は先頭の `\` を除いたもの。
pub fn base_module_name(yosys_name: &str) -> String {
    if let Some(rest) = yosys_name.strip_prefix("$paramod") {
        // 先頭が `\`（`$paramod\mod\…`）か、ハッシュ（`$paramod$abc\mod`）の後の `\`
        let after = match rest.strip_prefix('\\') {
            Some(r) => Some(r),
            None => rest.split_once('\\').map(|(_, r)| r),
        };
        if let Some(r) = after {
            let name = r.split('\\').next().unwrap_or(r);
            if !name.is_empty() {
                return name.to_string();
            }
        }
    }
    yosys_name.trim_start_matches('\\').to_string()
}

/// flatten 前の階層から、設計書の材料（ポート・パラメータの既定値・インスタンスの接続先）を集める。
///
/// top から届くモジュールだけを、top が先の幅優先で辿る（再帰しない。壊れた入力で止まらないよう訪問数に上限を置く）。
pub fn collect_design(pre: &YosysJson, top: &str) -> DesignInfo {
    let mods = &pre.modules;
    let mut design = DesignInfo::default();
    if !mods.contains_key(top) {
        return design;
    }
    let mut queue: std::collections::VecDeque<&str> = std::collections::VecDeque::new();
    queue.push_back(top);
    let mut budget = 100_000usize;
    while let Some(mname) = queue.pop_front() {
        if budget == 0 {
            break;
        }
        budget -= 1;
        if design.modules.contains_key(mname) {
            continue;
        }
        let Some(m) = mods.get(mname) else { continue };
        let info = module_info(mname, m, mods);
        for i in &info.instances {
            if let Some((k, _)) = mods.get_key_value(&i.module) {
                queue.push_back(k.as_str());
            }
        }
        design.modules.insert(mname.to_string(), info);
    }
    design
}

fn module_info(
    mname: &str,
    m: &super::json::YModule,
    mods: &IndexMap<String, super::json::YModule>,
) -> ModuleInfo {
    let ports = m
        .ports
        .iter()
        .map(|(name, p)| PortInfo {
            name: name.clone(),
            direction: match p.direction.as_str() {
                "output" => PortDirection::Output,
                "inout" => PortDirection::Inout,
                _ => PortDirection::Input,
            },
            width: p.bits.len(),
        })
        .collect();
    let parameters = m
        .parameter_default_values
        .iter()
        .map(|(k, v)| (k.clone(), param_text(v)))
        .collect();
    // ネットのビット → 親の側で最初に付いている名前（隠れた名前は除く）。インスタンスがあるときだけ作る
    let mut instances = Vec::new();
    let mut names: Option<std::collections::HashMap<u64, &str>> = None;
    for (cname, c) in &m.cells {
        if !mods.contains_key(&c.ty) {
            continue;
        }
        let names = names.get_or_insert_with(|| {
            let mut map = std::collections::HashMap::new();
            for (nm, nn) in &m.netnames {
                if nn.hide_name != 0 {
                    continue;
                }
                for b in &nn.bits {
                    if let Bit::Net(n) = b {
                        map.entry(*n).or_insert(nm.as_str());
                    }
                }
            }
            map
        });
        let mut connections = IndexMap::new();
        if let Some(sub) = mods.get(&c.ty) {
            for pn in sub.ports.keys() {
                let bits = c.connections.get(pn).map_or(&[][..], Vec::as_slice);
                connections.insert(pn.clone(), connection_text(bits, names));
            }
        }
        instances.push(InstanceInfo {
            name: cname.trim_start_matches('\\').to_string(),
            module: c.ty.clone(),
            connections,
        });
    }
    ModuleInfo {
        base_name: base_module_name(mname),
        ports,
        parameters,
        instances,
    }
}

/// インスタンスのポートの接続先を、表に書く文字列にする。
fn connection_text(bits: &[Bit], names: &std::collections::HashMap<u64, &str>) -> String {
    if bits.is_empty() {
        return "（未接続）".to_string();
    }
    if bits.iter().all(|b| !b.is_net()) {
        return fmt_const(bits);
    }
    let mut segs: Vec<&str> = Vec::new();
    for b in bits {
        let seg = match b {
            Bit::Net(n) => names.get(n).copied().unwrap_or("（式）"),
            _ => "定数",
        };
        if !segs.contains(&seg) {
            segs.push(seg);
        }
    }
    segs.join(", ")
}

/// パラメータの既定値を表に書く形にする。`01` だけで 64 ビット以内の文字列は 2 進の数（10 進に直す）、整数はそのまま。
/// `x`・`z` を含むもの・64 ビットを超えるものは、数に直さず `4'b10x0` の形（元の書き方）にする（数にすると 0 や別の値に化ける）。
/// それ以外（文字列）はそのまま。
fn param_text(v: &super::json::Param) -> String {
    use super::json::Param;
    match v {
        Param::Int(n) => n.to_string(),
        Param::Str(s) => {
            if !s.is_empty() && s.chars().all(|c| matches!(c, '0' | '1' | 'x' | 'z')) {
                match u64::from_str_radix(s, 2) {
                    Ok(n) if s.len() <= 64 => n.to_string(),
                    _ => format!("{}'b{s}", s.len()),
                }
            } else {
                s.clone()
            }
        }
    }
}
