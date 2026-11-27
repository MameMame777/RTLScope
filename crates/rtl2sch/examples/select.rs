//! 選んだインスタンスだけを描く例：RTL を 1 回だけ解析して、選び方を変えて何度も描く。
//!
//! 実行：`cargo run -p rtl2sch --example select -- <RTL のファイル> <トップのモジュール名> [名前 ...]`
//! 名前を書かなければ、インスタンスを 1 つずつ選んで描く（描くものが無いインスタンスは飛ばす）。
//! 名前は `u_a`（下の入れ子も含む）・`u_a.`（`u_a` に直接書かれた論理だけ）・`.`（トップの論理）。

use std::path::PathBuf;

use rtl2sch::{Options, Selection, YosysFrontend, build};

fn main() {
    if let Err(e) = run() {
        eprintln!("エラー: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), rtl2sch::Error> {
    let mut args = std::env::args().skip(1);
    let (Some(file), Some(top)) = (args.next(), args.next()) else {
        eprintln!("使い方: select <RTL のファイル> <トップのモジュール名> [名前 ...]");
        std::process::exit(2);
    };
    let names: Vec<String> = args.collect();
    let names_empty = names.is_empty();

    // Yosys と解析（段数・領域・レーン）は、ここで 1 回だけ。
    let schematic = build(
        &YosysFrontend::default(),
        &[PathBuf::from(file)],
        Options { top: top.clone(), ..Options::default() },
    )?;

    // インスタンスの一覧（階層名・元のモジュール名・親）。画面ならブロック図のブロックと対応づける
    for i in schematic.instances() {
        println!("{}\t{}\t親 {}", i.path, i.base_module, i.parent);
    }

    // 選び方を変えて何度でも描く（配置・配線・Scene だけをやり直す）
    let choices: Vec<Selection> = if names.is_empty() {
        schematic.instances().iter().map(|i| Selection::new([i.path.clone()])).collect()
    } else {
        vec![Selection::new(names)]
    };
    for sel in &choices {
        let diagram = match schematic.diagram_of(sel) {
            Ok(d) => d,
            // 名前を渡さずに全部を順に描くときは、描くものが無いインスタンスで止まらず、飛ばして続ける
            Err(rtl2sch::Error::NothingSelected { .. }) if names_empty => {
                println!("{}: 描くものが無いので飛ばす", sel.names().join(", "));
                continue;
            }
            Err(e) => return Err(e),
        };
        for w in diagram.view.iter().flat_map(|v| v.warnings.iter()) {
            eprintln!("警告: {w}");
        }
        println!("{}: 図形 {} 個", sel.names().join(", "), diagram.scene.items.len());
        // 段数表は選んだ範囲の FF だけ（段数は設計全体の値）
        print!("{}", schematic.stage_table_of(sel)?);
        // 選んだ範囲の外とのつながり（旗）。向きと、外側の相手の持ち主
        if let Some(view) = &diagram.view {
            for l in &view.ext {
                let owners: Vec<&str> = l.peers.iter().map(|p| p.owner.as_str()).collect();
                let names: Vec<&str> = l.nets.iter().map(|n| n.name.as_str()).collect();
                println!(
                    "  {} {}\t相手 {}",
                    if l.input { "入力" } else { "出力" },
                    names.join(" + "),
                    owners.join(",")
                );
            }
        }
        let file = format!("{top}.only_{}.svg", sel.names().join("+"));
        std::fs::write(&file, schematic.svg_of(sel)?).expect("SVG を書けなかった");
        println!("→ {file}");
    }
    Ok(())
}
