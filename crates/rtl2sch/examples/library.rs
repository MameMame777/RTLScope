//! ライブラリとして使う例：RTL を Yosys で読み、段数表・Scene・SVG・FSM を取る。
//!
//! 実行：`cargo run -p rtl2sch --example library -- <RTL のファイル> <トップのモジュール名>`

use std::path::PathBuf;

use rtl2sch::{Options, YosysFrontend, build};

fn main() {
    if let Err(e) = run() {
        eprintln!("エラー: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), rtl2sch::Error> {
    let mut args = std::env::args().skip(1);
    let (Some(file), Some(top)) = (args.next(), args.next()) else {
        eprintln!("使い方: library <RTL のファイル> <トップのモジュール名>");
        std::process::exit(2);
    };

    // Yosys の場所は PATH か環境変数 RTL2SCH_YOSYS で見つける（`yosys: Some(パス)` で直接指してもよい）
    let frontend = YosysFrontend::default();
    let options = Options {
        top: top.clone(),
        ..Options::default()
    };
    let schematic = build(&frontend, &[PathBuf::from(file)], options)?;

    // 段数表
    print!("{}", schematic.stage_table());
    // 図形のリスト（画面に組み込むときはこれを描く）
    let scene = schematic.scene();
    eprintln!("図形 {} 個、{} × {}", scene.items.len(), scene.width, scene.height);
    // SVG
    std::fs::write(format!("{top}.sch.svg"), schematic.svg()).expect("SVG を書けなかった");
    // 解読した FSM
    for node in &schematic.netlist.nodes {
        if let Some(fsm) = &node.fsm_info {
            let states: Vec<&str> = fsm.states.iter().map(|s| s.name.as_str()).collect();
            eprintln!("FSM {}: 状態 {states:?}、遷移 {} 本", fsm.name, fsm.transitions.len());
        }
    }
    Ok(())
}
