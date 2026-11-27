//! rtl2doc の CLI。RTL と top から、設計書（index.md・index.html・図）を出力フォルダに作る。

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use rtl2doc::{DotMode, Error, GenerateInput, generate, load_rules};

#[derive(Parser, Debug)]
#[command(about = "RTL → 設計書（ルールだけで作る。AI は使わない）")]
struct Cli {
    /// RTL のファイル
    #[arg(required = true)]
    files: Vec<PathBuf>,
    /// トップのモジュール名
    #[arg(long)]
    top: String,
    /// 出力フォルダ（index.md・index.html・<top>.intent.md・img/ ができる）
    #[arg(short, long)]
    out: PathBuf,
    /// ルールのファイル（rules.toml）。省くと既定値
    #[arg(long)]
    rules: Option<PathBuf>,
    /// Yosys の場所（無ければ環境変数 RTL2SCH_YOSYS、PATH の yosys、yowasp-yosys の順）
    #[arg(long)]
    yosys: Option<PathBuf>,
    /// `include を探すフォルダ（複数指定できる。空白を含むフォルダは Yosys が受けない）
    #[arg(short = 'I', long = "include-dir", value_name = "DIR")]
    include_dirs: Vec<PathBuf>,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err((e, log)) => {
            eprintln!("エラー: {e}");
            if let Some(log) = log {
                eprintln!("Yosys の出力の全文: {}", log.display());
            }
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), (Error, Option<PathBuf>)> {
    let rules = load_rules(cli.rules.as_deref()).map_err(|e| (e, None))?;
    let input = GenerateInput {
        files: cli.files,
        top: cli.top.clone(),
        out: cli.out.clone(),
        rules,
        yosys: cli.yosys,
        include_dirs: cli.include_dirs,
        dot: DotMode::Auto,
    };
    let (doc, _report) = generate(&input).map_err(|e| {
        // Yosys の出力の全文は <出力フォルダ>/<top>.yosys.log に書く（表示は末尾だけなので）
        let log = match &e {
            Error::Schematic(se) => se.yosys_log().and_then(|text| {
                let p = cli.out.join(format!("{}.yosys.log", cli.top));
                std::fs::create_dir_all(&cli.out).ok()?;
                std::fs::write(&p, text).ok().map(|()| p)
            }),
            _ => None,
        };
        (e, log)
    })?;
    for w in &doc.warnings {
        eprintln!("警告: {w}");
    }
    println!(
        "→ {0}/index.md, index.html（機能: {1}）",
        cli.out.display().to_string().replace('\\', "/").trim_end_matches('/'),
        doc.lanes.join(", ")
    );
    Ok(())
}
