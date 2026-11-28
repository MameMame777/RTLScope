//! Yosys に渡すソースを、top から届くものに絞る。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rtlscope_ir::{UInstance, UItem, UModule};
use rtlscope_read::Read;

use crate::paths::rel;

/// Yosys に渡すソースを、top から届くものに絞る。
///
/// 外すのは「モジュールを 1 つ以上持つが、top から届くモジュールが 1 つも無いファイル」だけ（テストベンチなど。
/// Yosys の標準の読み込みは、テストベンチの構文で失敗するので、回路図が出なくなる）。
/// モジュールを持たないファイル（`` `define `` だけ・package だけ）は、ほかのファイルが使うので残す。
/// 順番は元のまま。外したファイルの名前（ファイル名だけ）を返す。設計が組み立てられていなければ、全部を渡す。
pub fn reachable(read: &Read, root: &Path) -> (Vec<PathBuf>, Vec<String>) {
    let Some(design) = read.design.as_ref() else { return (read.sources.clone(), Vec::new()) };
    let key = |p: &Path| rel(root, p).to_ascii_lowercase();
    // top から届くモジュールの名前（特化される前の名前も）。読んだだけの設計（`uir`）のモジュールと、名前で突き合わせる
    let mut reach = HashSet::new();
    let mut names: HashSet<String> = HashSet::new();
    // ソースのファイルはあるのに読めず、中のインスタンスが分からないモジュール（構文エラーなどで黒箱になったもの）
    let mut unread: Vec<String> = Vec::new();
    let mut stack = vec![design.top];
    while let Some(id) = stack.pop() {
        if reach.insert(id) {
            let m = design.module(id);
            names.extend([m.name.clone(), m.base_name.clone()]);
            names.extend(m.written.clone());
            if m.is_blackbox {
                unread.push(m.base_name.clone());
            }
            stack.extend(m.insts.iter().map(|i| i.of));
        }
    }
    let uir = &read.uir;
    // 読めなかった所（error）が無いなら、黒箱はソースの無いモジュールだけで、下をたどるものは無い
    if read.diags.has_errors() {
        follow_unread_modules(read, unread, &mut names);
    }
    let mut has_module = HashSet::new();
    let mut has_reached = HashSet::new();
    for m in &uir.modules {
        let Some(path) = uir.files.path(m.span.file) else { continue };
        has_module.insert(key(path));
        if names.contains(&m.name) || m.written.as_deref().is_some_and(|w| names.contains(w)) {
            has_reached.insert(key(path));
        }
    }
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    for p in &read.sources {
        let k = key(p);
        if has_module.contains(&k) && !has_reached.contains(&k) {
            dropped.push(
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| k.clone()),
            );
        } else {
            kept.push(p.clone());
        }
    }
    (kept, dropped)
}

/// 中を読めなかったモジュールの下を、届くものに足す。
///
/// 黒箱のうち、そのモジュールを宣言するソースのファイルがあるものは、そのファイルを単語で見て、設計にあるモジュール名が
/// インスタンスの形（名前の次の意味のあるトークンが `#` か識別子）で出てくれば届くものとする。
/// 足したものが読めたモジュールなら読んだインスタンスを、読めていないなら同じ規則を、さらにたどる。
fn follow_unread_modules(read: &Read, mut work: Vec<String>, names: &mut HashSet<String>) {
    if work.is_empty() {
        return;
    }
    let readable: HashMap<&str, &UModule> =
        read.uir.modules.iter().map(|m| (m.name.as_str(), m)).collect();
    // ソースごとの（宣言するモジュール名, インスタンスの形で出てくる名前）。読んだら 1 回だけ作る
    let mut scanned: Vec<Option<(Vec<String>, HashSet<String>)>> = vec![None; read.sources.len()];
    while let Some(name) = work.pop() {
        let mut found: Vec<String> = Vec::new();
        if let Some(m) = readable.get(name.as_str()) {
            let mut insts = Vec::new();
            instances_in(&m.items, &mut insts);
            found.extend(insts.into_iter().map(|i| i.module_name.clone()));
        } else {
            for (i, path) in read.sources.iter().enumerate() {
                let (declared, words) = scanned[i].get_or_insert_with(|| {
                    let text = std::fs::read(path)
                        .map(|b| String::from_utf8_lossy(&b).into_owned())
                        .unwrap_or_default();
                    let toks = words_of(&text);
                    let declared = toks
                        .windows(2)
                        .filter(|w| w[0] == "module" || w[0] == "macromodule")
                        .map(|w| w[1].clone())
                        .collect();
                    (declared, instantiated_names(&toks))
                });
                if !declared.contains(&name) {
                    continue;
                }
                let known = |w: &String| {
                    *w != name && (readable.contains_key(w.as_str()) || declared.contains(w))
                };
                found.extend(words.iter().filter(|w| known(w)).cloned());
            }
        }
        for n in found {
            if names.insert(n.clone()) {
                work.push(n);
            }
        }
    }
}

fn instances_in<'a>(items: &'a [UItem], out: &mut Vec<&'a UInstance>) {
    for it in items {
        match it {
            UItem::Inst { inst } => out.push(inst),
            UItem::GenerateFor { body, .. } => instances_in(body, out),
            UItem::GenerateIf { then_items, else_items, .. } => {
                instances_in(then_items, out);
                instances_in(else_items, out);
            }
            UItem::GenerateBlock { items, .. } => instances_in(items, out),
            _ => {}
        }
    }
}

/// インスタンスの形で出てくる名前：識別子の次のトークンが `#` か識別子のもの。
/// `module 名前` の宣言と `endmodule : 名前` の名前は数えない。
fn instantiated_names(toks: &[String]) -> HashSet<String> {
    let starts_ident =
        |t: &str| t.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    let mut out = HashSet::new();
    for (k, t) in toks.iter().enumerate() {
        if !starts_ident(t) {
            continue;
        }
        let Some(next) = toks.get(k + 1) else { continue };
        if next != "#" && !starts_ident(next) {
            continue;
        }
        if k > 0 && matches!(toks[k - 1].as_str(), "module" | "macromodule" | ":") {
            continue;
        }
        out.insert(t.clone());
    }
    out
}

/// コメントと文字列を除いたトークンの並び。識別子・キーワード（`$` 始まりも 1 語）は 1 語、
/// それ以外の空白でない文字は 1 文字ずつ。
fn words_of(text: &str) -> Vec<String> {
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
        } else if c.is_ascii_alphabetic() || c == '_' || c == '$' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '_' || b[i] == '$') {
                i += 1;
            }
            out.push(b[s..i].iter().collect());
        } else {
            if !c.is_whitespace() {
                out.push(c.to_string());
            }
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_shapes_are_found_and_declarations_are_not() {
        let toks = words_of(
            "module top; /* fifo x(); */ fifo #(4) u_f (.a(a)); ctrl u_c(); wire w; endmodule : top",
        );
        let names = instantiated_names(&toks);
        assert!(names.contains("fifo") && names.contains("ctrl"), "{names:?}");
        assert!(!names.contains("top"), "{names:?}");
    }

    fn inst_names(src: &str) -> Vec<String> {
        let mut v: Vec<String> = instantiated_names(&words_of(src)).into_iter().collect();
        v.sort();
        v
    }

    fn reaches(src: &str, name: &str) -> bool {
        inst_names(src).iter().any(|n| n == name)
    }

    #[test]
    fn only_the_shape_of_an_instance_counts_as_reaching_a_module() {
        // 型のキーワード（wire・logic）も「識別子の次の識別子」だが、モジュール名と突き合わせるので害は無い
        assert!(!reaches("module m; wire tb; endmodule", "tb"), "wire tb; は届かない");
        assert!(!reaches("module m; logic [3:0] tb = 0; assign x = tb; endmodule", "tb"));
        assert!(reaches("module m; tb u_tb (.a(a)); endmodule", "tb"));
        assert!(reaches("module m; tb #(.W(8)) u_tb (.a(a)); endmodule", "tb"));
        assert!(reaches(
            "module m; tb
  // 途中のコメント
  /* ブロック */ u_tb (.a(a)); endmodule",
            "tb"
        ));
        // 宣言の名前・`endmodule : 名前` は数えない
        assert!(!reaches(
            "module tb #(parameter W = 8) (input a); endmodule : tb
module x; endmodule",
            "tb"
        ));
        // 文字列・コメントの中は数えない
        assert!(!reaches(
            "module m; // tb u (); \n initial $display(\"tb u ()\"); endmodule",
            "tb"
        ));
    }
}
