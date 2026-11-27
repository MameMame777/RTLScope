//! 設計書を作る時間を測る（Yosys を除く）。`cargo run --release -p rtl2doc --example bench -- <netlist.json> <top> [出力フォルダ]`
//!
//! `<netlist.json>` と `<netlist.json>.pre` は、`rtl2sch` が書く Yosys の JSON。

use std::path::Path;
use std::time::Instant;

use rtl2doc::{DocOptions, DotMode, Rules, build_document, write_document};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (json, top) = (&args[1], &args[2]);
    let t = Instant::now();
    let (nl, design) =
        rtl2sch::netlist_and_design_from_files(Path::new(json), top).expect("読めない");
    let sch = rtl2sch::from_netlist_with_design(
        nl,
        rtl2sch::Options { top: top.clone(), bare: true, ..Default::default() },
        design,
    );
    println!("netlist + 解析: {:?}（ノード {}）", t.elapsed(), sch.netlist.nodes.len());
    // 参考：図（rtl2sch）だけの時間
    let draw = rtl2sch::DrawSettings::default();
    let t = Instant::now();
    let all = sch.diagram_with(&draw);
    println!("  全体の回路図 {:?}", t.elapsed());
    drop(all);
    let t = Instant::now();
    for l in sch.lanes() {
        let _ = sch.diagram_of_lanes(&[l], &draw);
    }
    println!("  機能ごとの回路図（全部）{:?}", t.elapsed());
    let t = Instant::now();
    let doc = build_document(
        &sch,
        &Rules::default(),
        &DocOptions {
            dot: if std::env::var_os("NODOT").is_some() { DotMode::Off } else { DotMode::Auto },
            ..Default::default()
        },
    );
    println!("build_document: {:?}", t.elapsed());
    println!(
        "index.md {} 行 / index.html {} B / 図 {} 枚 / 機能 {} / 警告 {}",
        doc.index_md.lines().count(),
        doc.index_html.len(),
        doc.figures.len(),
        doc.lanes.len(),
        doc.warnings.len()
    );
    for f in &doc.figures {
        println!("  {} {} B", f.path, f.content.len());
    }
    if let Some(out) = args.get(3) {
        let t = Instant::now();
        let r = write_document(&doc, Path::new(out)).expect("書けない");
        println!(
            "write_document: {:?}（書いた {} / 同じ {} / 消した {}）",
            t.elapsed(),
            r.written.len(),
            r.unchanged.len(),
            r.removed.len()
        );
    }
}
