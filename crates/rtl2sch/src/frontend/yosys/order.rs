//! Yosys に読ませるファイルの順。`package` を、それを参照する最初のファイルの直前に動かす。
//!
//! Yosys は渡された順に 1 ファイルずつ読む。`import pkg::*;` があるファイルを、`pkg` を宣言するファイルより
//! 先に読むと、定数の範囲が解決できず `Non-constant range in declaration` などで落ちる。名前順で渡されると
//! `gpu_regs.sv` が `gpu_regs_pkg.sv` より先になる、というのが実際の例。
//! 一方、`` `define `` だけのファイルが先頭にあって、パッケージがそのマクロを使う入力は、元の順でないと読めない。
//! だから、動かすのは「参照より後ろにあるパッケージ」だけにする。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// 元の順を保ち、`package` のファイルを「それを参照する最初のファイル」の直前にだけ動かした順を返す。
///
/// - 元の順にファイルを出していく。出す前に、そのファイルが `名前::`（`import B::` も `B::name` も）で参照する
///   パッケージのうち、別のファイルが宣言していて、まだ出していないものを先に出す。そのパッケージが参照する
///   パッケージも、同じ規則で先に出す。元から参照より前にあるパッケージは動かない。
/// - パッケージ同士が循環しているときは、その輪の中は元の順のまま。
/// - 読めないファイルは、何も宣言せず何も参照しないものとして扱う（エラーは、これまでどおり Yosys の段で出る）。
/// - 結果は入力の中身と順だけで決まる。計算量はファイルの数と参照の数に比例する。
///
/// `work_dir` があれば、相対パスのファイルをそこから読む。
pub fn packages_first(files: &[PathBuf], work_dir: Option<&Path>) -> Vec<PathBuf> {
    let infos: Vec<Info> = files
        .iter()
        .map(|f| {
            let p = match work_dir {
                Some(w) => w.join(f),
                None => f.clone(),
            };
            match std::fs::read(&p) {
                Ok(b) => scan(&String::from_utf8_lossy(&b)),
                Err(_) => Info::default(),
            }
        })
        .collect();
    order_by(files, &infos)
}

#[derive(Default, Debug)]
struct Info {
    /// 宣言しているパッケージの名前
    declares: Vec<String>,
    /// `名前::` の形で出てくる名前（最初に出た順・重複なし）
    refs: Vec<String>,
}

fn order_by(files: &[PathBuf], infos: &[Info]) -> Vec<PathBuf> {
    let n = files.len();
    // パッケージ名 → 宣言する最初のファイル
    let mut owner: HashMap<&str, usize> = HashMap::new();
    for (i, info) in infos.iter().enumerate() {
        for d in &info.declares {
            owner.entry(d.as_str()).or_insert(i);
        }
    }
    if owner.is_empty() {
        return files.to_vec();
    }
    // i → i が参照するパッケージを宣言する、i 以外のファイル（参照の出た順）
    let deps: Vec<Vec<usize>> = (0..n)
        .map(|i| {
            let mut v: Vec<usize> = Vec::new();
            for r in &infos[i].refs {
                if let Some(&j) = owner.get(r.as_str())
                    && j != i
                    && !v.contains(&j)
                {
                    v.push(j);
                }
            }
            v
        })
        .collect();
    let comp = components(&deps);
    // 輪（同じ強連結成分）の中の参照は無いものとして、元の順に任せる。残りは非巡回なので、深さ優先で出せる
    let mut done = vec![false; n];
    let mut out: Vec<PathBuf> = Vec::with_capacity(n);
    for start in 0..n {
        if done[start] {
            continue;
        }
        // (ファイル, 次に見る依存の位置)
        let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
        done[start] = true;
        while let Some(top) = stack.last_mut() {
            let (i, k) = *top;
            let next =
                deps[i].iter().enumerate().skip(k).find(|&(_, &j)| comp[j] != comp[i] && !done[j]);
            match next {
                Some((pos, &j)) => {
                    top.1 = pos + 1;
                    done[j] = true;
                    stack.push((j, 0));
                }
                None => {
                    out.push(files[i].clone());
                    stack.pop();
                }
            }
        }
    }
    out
}

/// 参照の向きの強連結成分の番号（Tarjan。深さの代わりに明示の積みで回す）。
fn components(deps: &[Vec<usize>]) -> Vec<usize> {
    let n = deps.len();
    const NONE: usize = usize::MAX;
    let mut index = vec![NONE; n];
    let mut low = vec![0usize; n];
    let mut on = vec![false; n];
    let mut comp = vec![NONE; n];
    let mut st: Vec<usize> = Vec::new();
    let (mut counter, mut ncomp) = (0usize, 0usize);
    for root in 0..n {
        if index[root] != NONE {
            continue;
        }
        let mut call: Vec<(usize, usize)> = vec![(root, 0)];
        index[root] = counter;
        low[root] = counter;
        counter += 1;
        st.push(root);
        on[root] = true;
        while let Some(&(v, k)) = call.last() {
            if k < deps[v].len() {
                call.last_mut().unwrap().1 += 1;
                let w = deps[v][k];
                if index[w] == NONE {
                    index[w] = counter;
                    low[w] = counter;
                    counter += 1;
                    st.push(w);
                    on[w] = true;
                    call.push((w, 0));
                } else if on[w] {
                    low[v] = low[v].min(index[w]);
                }
            } else {
                call.pop();
                if let Some(&(p, _)) = call.last() {
                    low[p] = low[p].min(low[v]);
                }
                if low[v] == index[v] {
                    while let Some(w) = st.pop() {
                        on[w] = false;
                        comp[w] = ncomp;
                        if w == v {
                            break;
                        }
                    }
                    ncomp += 1;
                }
            }
        }
    }
    comp
}

//  似た走査が dh-rtl の `schematic.rs` の `words_of` にもある（別のクレートで、切り方が違うので共通にしていない）。
/// コメントと文字列を除いて単語に分け、`package 名前` の宣言と `名前 ::` の参照を集める。
fn scan(text: &str) -> Info {
    let toks = tokens(text);
    let mut info = Info::default();
    let mut seen: HashSet<&str> = HashSet::new();
    for (k, t) in toks.iter().enumerate() {
        if t == "package" {
            // `package automatic p;`・`package static p;` は、寿命の語を飛ばして名前を取る
            let mut at = k + 1;
            if toks.get(at).is_some_and(|w| w == "static" || w == "automatic") {
                at += 1;
            }
            if let Some(n) = toks.get(at)
                && is_ident(n)
            {
                info.declares.push(n.clone());
            }
        } else if t == "::" && k > 0 && is_ident(&toks[k - 1]) && seen.insert(toks[k - 1].as_str())
        {
            info.refs.push(toks[k - 1].clone());
        }
    }
    info
}

fn is_ident(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
}

//  似た走査が dh-rtl の `schematic.rs` の `words_of` にもある（別のクレートで、切り方が違うので共通にしていない）。
fn tokens(text: &str) -> Vec<String> {
    let b: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && b.get(i + 1) == Some(&'*') {
            i += 2;
            while i < b.len() && !(b[i] == '*' && b.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
        } else if c == '"' {
            i += 1;
            while i < b.len() && b[i] != '"' {
                if b[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
        } else if c == ':' && b.get(i + 1) == Some(&':') {
            out.push("::".to_string());
            i += 2;
        } else if c.is_ascii_alphabetic() || c == '_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '_' || b[i] == '$') {
                i += 1;
            }
            out.push(b[s..i].iter().collect());
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[PathBuf]) -> Vec<String> {
        v.iter().map(|p| p.to_string_lossy().into_owned()).collect()
    }
    fn order(srcs: &[(&str, &str)]) -> Vec<String> {
        let files: Vec<PathBuf> = srcs.iter().map(|(n, _)| PathBuf::from(n)).collect();
        let infos: Vec<Info> = srcs.iter().map(|(_, t)| scan(t)).collect();
        names(&order_by(&files, &infos))
    }

    #[test]
    fn package_moves_just_before_its_first_user_and_others_keep_their_order() {
        let o = order(&[
            ("a.sv", "module a; import p::*; endmodule"),
            ("b.sv", "module b; endmodule"),
            ("p.sv", "package p; localparam W = 4; endpackage"),
            ("c.sv", "module c; endmodule"),
        ]);
        assert_eq!(o, ["p.sv", "a.sv", "b.sv", "c.sv"]);
        // 使う側の前にほかのファイルがあっても、パッケージは使う側の直前に動く
        let o = order(&[
            ("b.sv", "module b; endmodule"),
            ("a.sv", "module a; import p::*; endmodule"),
            ("z.sv", "module z; endmodule"),
            ("p.sv", "package p; endpackage"),
        ]);
        assert_eq!(o, ["b.sv", "p.sv", "a.sv", "z.sv"]);
    }

    #[test]
    fn define_file_before_the_package_does_not_move() {
        // a_defs.sv は `define だけ。p_pkg.sv がそのマクロを使うので、a_defs.sv が先でなければならない
        let o = order(&[
            ("a_defs.sv", "`define W 8\n"),
            ("p_pkg.sv", "package p; localparam X = `W; endpackage"),
            ("top.sv", "module top; import p::*; endmodule"),
        ]);
        assert_eq!(o, ["a_defs.sv", "p_pkg.sv", "top.sv"]);
    }

    #[test]
    fn package_already_before_its_user_does_not_move() {
        let o = order(&[
            ("m.sv", "module m; endmodule"),
            ("p.sv", "package p; endpackage"),
            ("a.sv", "module a; import p::*; endmodule"),
        ]);
        assert_eq!(o, ["m.sv", "p.sv", "a.sv"]);
    }

    #[test]
    fn unreferenced_package_stays_where_it_is() {
        let o = order(&[
            ("a.sv", "module a; endmodule"),
            ("p.sv", "package p; endpackage"),
            ("b.sv", "module b; endmodule"),
        ]);
        assert_eq!(o, ["a.sv", "p.sv", "b.sv"]);
    }

    #[test]
    fn package_automatic_and_static_are_declarations() {
        let o = order(&[
            ("a.sv", "module a; import p::*; import q::*; endmodule"),
            ("p.sv", "package automatic p; endpackage"),
            ("q.sv", "package static q; endpackage"),
        ]);
        assert_eq!(o, ["p.sv", "q.sv", "a.sv"]);
    }

    #[test]
    fn package_that_uses_another_goes_after_it() {
        let o = order(&[
            ("a_pkg.sv", "package a_pkg; import b_pkg::*; localparam X = b_pkg::Y + 1; endpackage"),
            ("m.sv", "module m; endmodule"),
            ("b_pkg.sv", "package b_pkg; localparam Y = 2; endpackage"),
        ]);
        assert_eq!(o, ["b_pkg.sv", "a_pkg.sv", "m.sv"]);
    }

    #[test]
    fn cycle_keeps_the_original_order() {
        let o = order(&[
            ("a.sv", "package a; localparam X = b::Y; endpackage"),
            ("b.sv", "package b; localparam Y = a::X; endpackage"),
            ("m.sv", "module m; endmodule"),
        ]);
        assert_eq!(o, ["a.sv", "b.sv", "m.sv"]);
    }

    #[test]
    fn package_word_in_comments_and_strings_does_not_count() {
        let o = order(&[
            (
                "a.sv",
                "// package fake;\n/* package fake2; */ module a; initial $display(\"package x;\"); endmodule",
            ),
            ("p.sv", "package p; endpackage"),
        ]);
        assert_eq!(o, ["a.sv", "p.sv"]);
        // 識別子の一部は宣言ではない
        let o = order(&[
            ("a.sv", "module a; wire my_package; endmodule"),
            ("b.sv", "module b; endmodule"),
        ]);
        assert_eq!(o, ["a.sv", "b.sv"]);
    }

    #[test]
    fn chain_of_a_thousand_packages_is_fast_and_ordered() {
        // p0 は p1 を、p1 は p2 を…使う。入力は p0, p1, …（全部が参照より後ろ）。出力は逆順
        let n = 1000;
        let srcs: Vec<(String, String)> = (0..n)
            .map(|i| {
                let body = if i + 1 < n {
                    format!("localparam X = p{}::X;", i + 1)
                } else {
                    "localparam X = 1;".to_string()
                };
                (format!("p{i}.sv"), format!("package p{i}; {body} endpackage"))
            })
            .collect();
        let files: Vec<PathBuf> = srcs.iter().map(|(n, _)| PathBuf::from(n)).collect();
        let infos: Vec<Info> = srcs.iter().map(|(_, t)| scan(t)).collect();
        let t = std::time::Instant::now();
        let o = names(&order_by(&files, &infos));
        assert!(t.elapsed().as_secs_f64() < 1.0, "{:?}", t.elapsed());
        let want: Vec<String> = (0..n).rev().map(|i| format!("p{i}.sv")).collect();
        assert_eq!(o, want);
    }

    #[test]
    fn unreadable_files_keep_their_place() {
        let files = vec![PathBuf::from("no/such/a.sv"), PathBuf::from("no/such/b.sv")];
        assert_eq!(packages_first(&files, None), files);
    }
}
