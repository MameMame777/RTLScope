//! rtl2sch の CLI（実行ファイル rtl2sch と `decision-hub rtl sch` の両方の中身）。Yosys を回して、段数表を標準出力に、回路図を SVG に、FSM の状態遷移図を `.dot`/`.svg` に出す。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::{
    DrawSettings, Error, LabelMode, NameMode, Options, Selection, YosysFrontend, build, fsm,
};
use clap::Parser;

#[derive(Parser, Debug)]
#[command(about = "RTL → 回路図（列 = FF 段数、行 = 機能）")]
struct Cli {
    /// RTL のファイル
    #[arg(required = true)]
    files: Vec<PathBuf>,
    /// トップのモジュール名
    #[arg(long)]
    top: String,
    /// 出力（既定は <top>.sch.svg）。ネットリストは拡張子を除いたものに .netlist.json を付けて横に書く
    #[arg(short, long)]
    out: Option<PathBuf>,
    /// 図の題（既定は top）
    #[arg(long)]
    title: Option<String>,
    /// 機能（レーン）の並び（カンマ区切り）
    #[arg(long, default_value = "")]
    order: String,
    /// Yosys の場所（無ければ環境変数 RTL2SCH_YOSYS、PATH の yosys、yowasp-yosys の順）
    #[arg(long)]
    yosys: Option<PathBuf>,
    /// 描くインスタンス（階層名。カンマ区切りで複数）。`u_a` は下の入れ子も含み、`u_a.`（末尾に `.`）は `u_a` に直接書かれた論理だけ。`.` はトップに直接書かれた論理。
    /// 段数は設計全体のまま。無ければ全部描く
    #[arg(long, value_name = "名前[,名前…]", conflicts_with = "list_instances")]
    only: Option<String>,
    /// 描くレーン（機能）の名前（カンマ区切りで複数）。そのレーンの部品とポートだけを描き、外とつながる配線は旗にする。段数は設計全体のまま。
    #[arg(long, value_name = "名前[,名前…]", conflicts_with_all = ["list_instances", "only"])]
    lane: Option<String>,
    /// ネットラベル（旗）にする接続：auto = 機能をまたぐ制御・遠い帰還・多分岐だけ / all = 同じ機能の隣の列以外を全部 / none = 全部線で描く
    #[arg(long, value_name = "auto|all|none", default_value = "auto", value_parser = parse_labels)]
    labels: LabelMode,
    /// 受け側がこの数以上のとき、機能をまたぐ・迂回する接続を旗にする
    #[arg(long, value_name = "N", default_value_t = crate::labels::FANOUT_LABEL)]
    fanout_label: usize,
    /// 受け側がこの数以上のとき、大域信号として全部を旗にする
    #[arg(long, value_name = "N", default_value_t = crate::labels::FANOUT_GLOBAL)]
    fanout_global: usize,
    /// 後ろ向き・迂回の配線がこの列数を超えたら旗にする
    #[arg(long, value_name = "N", default_value_t = crate::labels::LONG_SPAN)]
    long_span: usize,
    /// 旗と、FF などの上の名前の出し方：short = 図の範囲からの相対の名前（既定）/ full = 階層つきの全部の名前
    #[arg(long, value_name = "short|full", default_value = "short", value_parser = parse_names)]
    names: NameMode,
    /// インスタンスの一覧（階層名とモジュール名をタブ区切りで）を標準出力に出して終わる（SVG は書かない）。`--only` に渡す名前を調べるのに使う
    #[arg(long)]
    list_instances: bool,
}

fn parse_names(s: &str) -> Result<NameMode, String> {
    NameMode::parse(s)
        .ok_or_else(|| format!("{s} は使えない。short・full のどちらかを指定してください"))
}

fn parse_labels(s: &str) -> Result<LabelMode, String> {
    LabelMode::parse(s)
        .ok_or_else(|| format!("{s} は使えない。auto・all・none のどれかを指定してください"))
}

/// 引数（先頭はプログラムの名前）を読んで動かし、終わりの値を返す。0 = 書けた（`--help` も）、1 = 描けなかった、2 = 引数の誤り
pub fn run_from<I, T>(args: I) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let cli = match Cli::try_parse_from(args) {
        Ok(c) => c,
        Err(e) => {
            let _ = e.print();
            return if e.use_stderr() { 2 } else { 0 };
        }
    };
    match run(cli) {
        Ok(()) => 0,
        Err((e, log)) => {
            eprintln!("エラー: {e}");
            if let Some(log) = log {
                eprintln!("Yosys の出力の全文: {}", log.display());
            }
            1
        }
    }
}

/// `run_from` の終わりの値を `ExitCode` にしたもの（実行ファイル rtl2sch の `main` 用）
pub fn main_from<I, T>(args: I) -> ExitCode
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    ExitCode::from(run_from(args))
}

/// 失敗は `Error` と、Yosys の出力の全文を書いたファイル（あれば）で返す。
fn run(cli: Cli) -> Result<(), (Error, Option<PathBuf>)> {
    if cli.list_instances {
        return list_instances(&cli);
    }
    let out = cli.out.unwrap_or_else(|| PathBuf::from(format!("{}.sch.svg", cli.top)));
    // Python 版と同じ名前：x.sch.svg → x.sch.netlist.json（と .pre）
    let mut json: OsString = out.with_extension("").into_os_string();
    json.push(".netlist.json");

    // 出力先は、時間のかかる Yosys を回す前に確かめる（フォルダが無ければ作る。ファイル名がフォルダ・親がファイルなら止める）
    prepare_output(&out).map_err(|e| (e, None))?;

    let frontend = YosysFrontend {
        yosys: cli.yosys,
        json_path: Some(PathBuf::from(json)),
        timeout: crate::frontend::yosys::timeout_from_env(),
        ..Default::default()
    };
    let only: Option<Vec<String>> = cli.only.as_deref().map(|text| {
        text.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
    });
    let options = Options {
        top: cli.top,
        order: cli.order.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect(),
        title: cli.title,
        bare: false,
        draw: DrawSettings {
            labels: cli.labels,
            fanout_label: cli.fanout_label,
            fanout_global: cli.fanout_global,
            long_span: cli.long_span,
            names: cli.names,
        },
    };
    let schematic = build(&frontend, &cli.files, options).map_err(|e| {
        // 表示は末尾だけなので、全文は <出力の拡張子を除いたもの>.yosys.log に書く
        let log = e.yosys_log().and_then(|text| {
            let p = yosys_log_path(&out);
            std::fs::write(&p, text).ok().map(|()| p)
        });
        (e, log)
    })?;
    // 選んだインスタンスがあれば、図・段数表・状態遷移図は選んだ範囲だけ（知らない名前はここでエラーになる）
    let selection = only.map(Selection::new);
    let lanes: Option<Vec<String>> = cli.lane.as_deref().map(|text| {
        text.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
    });
    let draw = schematic.options.draw;
    let (svg, table, diagrams, warnings) = match (&selection, &lanes) {
        (None, Some(lanes)) => {
            let diagram = schematic.diagram_of_lanes(lanes, &draw).map_err(|e| (e, None))?;
            let in_lanes = |lane: &str| lanes.iter().any(|l| l == lane);
            let rows: Vec<_> =
                schematic.stage_rows().into_iter().filter(|r| in_lanes(&r.lane)).collect();
            let diagrams: Vec<_> = schematic
                .fsm_diagrams()
                .into_iter()
                .filter(|d| {
                    schematic
                        .analysis
                        .lane
                        .get(d.node)
                        .and_then(|l| l.as_deref())
                        .is_some_and(in_lanes)
                })
                .collect();
            (
                crate::render::svg::render(&diagram.scene),
                crate::analysis::table_of_rows(&rows),
                diagrams,
                schematic.warnings(),
            )
        }
        (None, None) => (
            schematic.svg(),
            schematic.stage_table(),
            schematic.fsm_diagrams(),
            schematic.warnings(),
        ),
        (Some(sel), _) => {
            let diagrams = schematic.fsm_diagrams_of(sel).map_err(|e| (e, None))?;
            let mut warnings: Vec<String> = diagrams
                .iter()
                .filter_map(|d| schematic.netlist.nodes.get(d.node))
                .filter_map(|n| n.fsm_info.as_ref())
                .flat_map(|info| info.warnings.iter().map(|w| format!("FSM {}: {w}", info.name)))
                .collect();
            let diagram = schematic.diagram_of_with(sel, &draw).map_err(|e| (e, None))?;
            // 選んだもののうち描く部品が無いものは、図は残りで描いて、ここで知らせる
            if let Some(v) = &diagram.view {
                warnings.extend(v.warnings.iter().cloned());
            }
            (
                crate::render::svg::render(&diagram.scene),
                schematic.stage_table_of(sel).map_err(|e| (e, None))?,
                diagrams,
                warnings,
            )
        }
    };
    // 順：回路図の SVG を書けたあとで、段数表を標準出力に出す。書けなかったのに表が出ると、
    // 「失敗したら標準出力は空」が崩れ、表だけ受け取る呼び出し側が成功と取り違える。
    // 状態遷移図は失敗しても続行する（警告だけ）ので、段数表の前後どちらでもよく、表のあとに書く。
    std::fs::write(&out, svg).map_err(|source| (Error::Io { path: out.clone(), source }, None))?;
    print!("{table}");
    // 標準出力は段数表だけ（そのまま別の道具に渡せるように）。書いたファイルの名前と警告は標準エラーに出す
    eprintln!("→ {}", out.display());

    for w in warnings {
        eprintln!("警告: {w}");
    }
    write_fsm_diagrams(diagrams, &out);
    Ok(())
}

/// `--list-instances`：Yosys を回してインスタンスの一覧を出す。ファイルは書かない（Yosys の JSON は一時フォルダに書いて消す）。
fn list_instances(cli: &Cli) -> Result<(), (Error, Option<PathBuf>)> {
    let frontend = YosysFrontend {
        yosys: cli.yosys.clone(),
        json_path: None,
        timeout: crate::frontend::yosys::timeout_from_env(),
        ..Default::default()
    };
    let options = Options { top: cli.top.clone(), ..Options::default() };
    let schematic = build(&frontend, &cli.files, options).map_err(|e| (e, None))?;
    let mut s = String::from("階層名\tモジュール\n");
    for i in schematic.instances() {
        s.push_str(&format!("{}\t{}\n", i.path, i.base_module));
    }
    print!("{s}");
    Ok(())
}

/// Yosys の出力の全文を書く場所（`<出力の拡張子を除いたもの>.yosys.log`）。
fn yosys_log_path(out: &Path) -> PathBuf {
    let mut p = out.with_extension("").into_os_string();
    p.push(".yosys.log");
    PathBuf::from(p)
}

/// 出力のファイルの置き場を整える。フォルダが無ければ作り、出力先がフォルダなら止める。
fn prepare_output(out: &Path) -> Result<(), Error> {
    if out.is_dir() {
        return Err(Error::Io {
            path: out.to_path_buf(),
            source: std::io::Error::other("出力先がフォルダです。ファイル名を指定してください"),
        });
    }
    // 読み取り専用のファイルは、Yosys を回したあとで書けずに困るので、先に断る
    if out.metadata().is_ok_and(|m| m.permissions().readonly()) {
        return Err(Error::Io {
            path: out.to_path_buf(),
            source: std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "読み取り専用のファイルです",
            ),
        });
    }
    // 前の失敗で残った Yosys の出力の全文は、今回の結果と食い違うので消す
    let _ = std::fs::remove_file(yosys_log_path(out));
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)
            .map_err(|source| Error::Io { path: dir.to_path_buf(), source })?;
    }
    Ok(())
}

/// 状態遷移図を、出力の拡張子を取ったものの後ろに `.fsm_<信号名>.dot` / `.svg` を付けて書く。
///
/// dot が無い・失敗した・時間切れのときは、`.dot` だけ残して警告を標準エラーに出し、ほかの FSM を続けて、成功で終わる。
/// そのとき前の実行で残った同じ名前の `.svg` は消す（`.dot` が新しいのに `.svg` が古い、という食い違いを残さない）。
/// ファイルに書けない FSM（名前が長すぎるなど）も、警告を出して次へ進む。
fn write_fsm_diagrams(diagrams: Vec<fsm::FsmDiagram>, out: &Path) {
    let base = out.with_extension("").into_os_string();
    let timeout = fsm::dot_timeout_from_env();
    for d in diagrams {
        let mut stem = base.clone();
        stem.push(format!(".{}", d.file_stem));
        let dot_path = PathBuf::from(format!("{}.dot", stem.to_string_lossy()));
        let svg_path = PathBuf::from(format!("{}.svg", stem.to_string_lossy()));
        if let Err(e) = std::fs::write(&dot_path, &d.dot) {
            eprintln!(
                "警告: {} の状態遷移図を {} に書けなかった（次へ進む）: {e}",
                d.name,
                dot_path.display()
            );
            continue;
        }
        eprintln!("→ {}", dot_path.display());
        let result = fsm::render_svg(&d.dot, timeout).map_err(|e| e.to_string()).and_then(|svg| {
            std::fs::write(&svg_path, svg)
                .map_err(|e| format!("{} に書けなかった: {e}", svg_path.display()))
        });
        match result {
            Ok(()) => eprintln!("→ {}", svg_path.display()),
            Err(e) => {
                let _ = std::fs::remove_file(&svg_path);
                eprintln!(
                    "警告: {} の状態遷移図を SVG にできなかった（.dot だけ書いた）: {e}",
                    d.name
                );
            }
        }
    }
}
