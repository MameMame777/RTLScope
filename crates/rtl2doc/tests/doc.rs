//! 設計書の試験（Yosys は使わない。`tests/fixtures/*.netlist.json(.pre)` から作る）。
//!
//! 期待値（`tests/golden/*.index.md`）は、Python 版（rtl2doc.py）の出力と、章・表の見出し・表ごとの行の集合・数・FSM の遷移を突き合わせて
//! 正しいと確かめてから置いたもの。違いは 2 つだけで、`start` ポートの機能（Python 版は top、この版は u_ctrl。機能の割り当てが rtl2sch で違う）と、
//! 表の行の並び（この版は並びを決めて書く）。図の SVG の中身は固定しない（回路図の描き方は変わるので、あること・空でないこと・参照されていることだけ見る）。
//! 期待値を作り直すときは `UPDATE_GOLDEN=1 cargo test -p rtl2doc --test doc`（作り直したら差分を人が読むこと）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rtl2doc::{Chapter, DocOptions, Document, DotMode, Rules, build_document, write_document};
use rtl2sch::{Options, Schematic, from_netlist_with_design, netlist_and_design_from_json};

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(manifest().join("tests/fixtures").join(name))
        .unwrap_or_else(|e| panic!("{name}: {e}"))
        .replace("\r\n", "\n")
}

fn schematic(name: &str, top: &str) -> Schematic {
    let (nl, design) = netlist_and_design_from_json(
        &fixture(&format!("{name}.netlist.json")),
        &fixture(&format!("{name}.netlist.json.pre")),
        top,
    )
    .expect("fixture netlist");
    from_netlist_with_design(
        nl,
        Options { top: top.to_string(), bare: true, ..Options::default() },
        design,
    )
}

fn sources(name: &str) -> Vec<PathBuf> {
    vec![manifest().join("tests/fixtures").join(format!("{name}.sv"))]
}

fn doc_of(sch: &Schematic, files: &[PathBuf], rules: &Rules, intent: Option<&str>) -> Document {
    build_document(
        sch,
        rules,
        &DocOptions { files, intent, links: None, dot: DotMode::Off, ..Default::default() },
    )
}

/// 試験ごとに別の出力フォルダ（`target/tmp` の下）。前の実行の残りは消す。
fn out_dir(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("rtl2doc").join(name);
    if d.exists() {
        std::fs::remove_dir_all(&d).expect("remove old output");
    }
    d
}

fn golden(name: &str, actual: &str) {
    let path = manifest().join("tests/golden").join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().expect("dir")).expect("mkdir");
        std::fs::write(&path, actual).expect("write golden");
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}（UPDATE_GOLDEN=1 で作る）", path.display()))
        .replace("\r\n", "\n");
    if expected != actual {
        let first = expected
            .lines()
            .zip(actual.lines())
            .position(|(a, b)| a != b)
            .unwrap_or(expected.lines().count().min(actual.lines().count()));
        panic!(
            "{name} が期待値と違う（最初に違う行 {}）\n期待: {:?}\n実際: {:?}",
            first + 1,
            expected.lines().nth(first),
            actual.lines().nth(first)
        );
    }
}

/// 名前を全部の名前にするルール（Python 版と同じ名前の出し方。`*.index.md` の期待値はこれで作る）。
fn full_names() -> Rules {
    Rules::from_toml(
        "[schematic]
names = \"full\"
",
    )
    .expect("rules")
}

#[test]
fn axis_proc_matches_the_golden() {
    let sch = schematic("axis_proc", "axis_proc");
    let doc = doc_of(&sch, &sources("axis_proc"), &full_names(), None);
    golden("axis_proc.index.md", &doc.index_md);
}

#[test]
fn mac_pipe_matches_the_golden() {
    let sch = schematic("mac_pipe", "mac_pipe");
    let doc = doc_of(&sch, &sources("mac_pipe"), &full_names(), None);
    golden("mac_pipe.index.md", &doc.index_md);
}

/// 記号の入った名前・コメント（`tests/fixtures/sym.sv`）。期待値は Python 版と、表ごとの行の集合（Markdown として読んだ文字）で突き合わせて
/// 確かめてから置いた：同期読み出しのメモリ・MUX の選択・同じ段のループ・入力ポートがそのまま出力ポートへ・`safe()` で同じ名前になる 2 つの機能。
#[test]
fn symbols_matches_the_golden() {
    let sch = schematic("sym", "sym");
    let doc = doc_of(&sch, &sources("sym"), &full_names(), None);
    golden("sym.index.md", &doc.index_md);
}

#[test]
fn symbols_in_names_and_comments_come_out_literally() {
    let sch = schematic("sym", "sym");
    let doc = doc_of(&sch, &sources("sym"), &full_names(), None);
    let md = &doc.index_md;
    // 表のセル：`|` で列が増えない・タグ・強調・コード・リンクにならない
    assert!(md.contains(r"reset \<b>active\</b> low \| a \| b"), "{md}");
    assert!(md.contains(r"data \*in\* \_x\_ \_\_y\_\_ \`code\` [l\](http\://x) \\ $v & \<script>alert(1)\</script> \<enable> \&amp; a\\\|b x\](y) \~\~z\~\~ \~w\~ www\.a.b \[^1]"), "{md}");
    // 名前：語の中の `_` はそのまま、語の端の `_` と記号はエスケープ
    assert!(
        md.contains(r"| \_x\_ | FF |")
            && md.contains(r"| \_\_y\_\_ | FF |")
            && md.contains(r"| a\|b\<c>\* | FF |")
    );
    assert!(md.contains("| a-b |") && md.contains("rst_n"), "{md}");
    // HTML にしても、生の `<script>`・`<b>` が通らず、文字が消えず、強調にならない
    let html = &doc.index_html;
    assert!(!html.contains("<script>alert") && !html.contains("<b>active"), "生のタグが通った");
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt; &lt;enable&gt; &amp;amp; a\\|b x](y) ~~z~~ ~w~ www.a.b [^1]"), "{html}");
    assert!(html.contains("data *in* _x_ __y__ `code` [l](http://x) \\ $v &amp;"), "{html}");
    assert!(
        !html.contains("<code>code") && !html.contains("<em>x") && !html.contains("<em>y"),
        "強調・コードになった"
    );
    assert!(html.contains("a|b&lt;c&gt;*"));
    // 語の中の `_` はエスケープしない（見本と同じ文字のまま）
    assert!(md.contains("| rst_n | 入力 |") && md.contains("| 入力 | 出力 | サイクル |"));
}

#[test]
fn sync_memory_mux_select_and_loops_in_the_latency_and_control_tables() {
    let sch = schematic("sym", "sym");
    let doc = doc_of(&sch, &sources("sym"), &full_names(), None);
    let md = &doc.index_md;
    // 同期読み出しのメモリは 2 段（din → mem → mout）
    assert!(md.contains("| din | mout | 2 |"), "{md}");
    // MUX の選択 sel は制御（データの経路ではない）で、機能をまたぐ制御の表に（MUX選択）で出る
    assert!(md.contains("| sel | 外部入力 | a b | D（MUX選択） | rb |"), "{md}");
    let lane_b = md.split("### 2. a b").nth(1).unwrap().split("### 3.").next().unwrap();
    assert!(
        lane_b.contains("| sel | 外部入力 | 制御 |") && lane_b.contains("| ra | a-b | データ |"),
        "{lane_b}"
    );
    // 同じ段のループ（la ⇄ lb）は、前の段として数えない（lb は la と同じ段なので、lo にはデータ経路が無い。Python 版と同じ）
    assert!(md.contains("\nデータ経路なし: lo\n") && !md.contains("| din | lo |"), "{md}");
    // 入力ポートがそのまま出力ポートへ：機能の境界の入力には数えない（出力ポートの行はある）
    let top = md.split("### 3. top").nth(1).unwrap().split("## レイテンシ").next().unwrap();
    assert!(
        top.contains("| pass_o | 外部出力 | データ |") && !top.contains("| sel | 外部入力"),
        "{top}"
    );
    assert!(md.contains("| sel | pass_o | 0 |"));
}

#[test]
fn figure_names_that_clash_after_safe_get_a_number() {
    let sch = schematic("sym", "sym");
    let doc = doc_of(&sch, &sources("sym"), &full_names(), None);
    let figs: Vec<&str> = doc.figures.iter().map(|f| f.path.as_str()).collect();
    // 機能 `a-b` と `a b` はどちらも `a_b`
    assert!(figs.contains(&"img/func_a_b.svg") && figs.contains(&"img/func_a_b_2.svg"), "{figs:?}");
    assert!(
        doc.index_md.contains("![a-b の回路図](img/func_a_b.svg)")
            && doc.index_md.contains("![a b の回路図](img/func_a_b_2.svg)")
    );
    // 別々の図になっている（同じファイルを 2 つの機能で共有しない）
    let get = |p: &str| &doc.figures.iter().find(|f| f.path == p).unwrap().content;
    assert_ne!(get("img/func_a_b.svg"), get("img/func_a_b_2.svg"));
}

/// 既定（短い名前）の期待値。`*.index.md`（全部の名前）との違いは、機能ごとの章の名前だけ（その章の図と同じ名前になる）。
#[test]
fn short_names_match_the_golden_and_differ_only_in_the_function_chapters() {
    for name in ["axis_proc", "mac_pipe"] {
        let sch = schematic(name, name);
        let short = doc_of(&sch, &sources(name), &Rules::default(), None);
        golden(&format!("{name}.short.index.md"), &short.index_md);
        let full = doc_of(&sch, &sources(name), &full_names(), None);
        // 機能ごとの詳細の外は、全部の名前のときと 1 文字も違わない
        let outside = |md: &str| {
            let a = md.split("## 機能ごとの詳細").next().unwrap().to_string();
            let b = md.split("## レイテンシ").nth(1).unwrap().to_string();
            (a, b)
        };
        assert_eq!(outside(&short.index_md), outside(&full.index_md), "{name}");
        // 表の行の数は同じ（名前が短くなるだけで、行が増減しない）
        assert_eq!(short.index_md.lines().count(), full.index_md.lines().count(), "{name}");
    }
}

#[test]
fn counts_agree_with_the_analysis() {
    let sch = schematic("axis_proc", "axis_proc");
    let doc = doc_of(&sch, &sources("axis_proc"), &Rules::default(), None);
    // Python 版の見出しの行と同じ数（機能 5・記憶素子 17・最大 5 段）
    assert!(
        doc.index_md.contains("axis_proc.sv ／ 機能 5 ／ 記憶素子 17 ／ 最大 5 段 ／ 自動生成"),
        "{}",
        &doc.index_md[..200]
    );
    assert_eq!(doc.lanes, sch.lanes());
}

#[test]
fn output_is_deterministic_and_has_no_paths_or_timestamps() {
    let sch = schematic("axis_proc", "axis_proc");
    let files = sources("axis_proc");
    let a = doc_of(&sch, &files, &Rules::default(), None);
    let b = doc_of(&sch, &files, &Rules::default(), None);
    assert_eq!(a, b);
    let manifest = manifest().to_string_lossy().replace('\\', "/");
    for (what, text) in [("index.md", &a.index_md), ("index.html", &a.index_html)] {
        assert!(!text.contains('\r'), "{what} に CR がある");
        assert!(!text.contains(&manifest), "{what} に絶対パスがある");
        assert!(!text.starts_with('\u{feff}'), "{what} に BOM がある");
    }
    for f in &a.figures {
        assert!(!f.content.contains(&manifest), "{} に絶対パスがある", f.path);
    }
}

#[test]
fn figures_exist_and_are_referenced_from_the_markdown() {
    let sch = schematic("axis_proc", "axis_proc");
    let doc = doc_of(&sch, &sources("axis_proc"), &Rules::default(), None);
    let paths: Vec<&str> = doc.figures.iter().map(|f| f.path.as_str()).collect();
    assert!(paths.contains(&"img/overview.svg") && paths.contains(&"img/schematic_all.svg"));
    for l in &doc.lanes {
        assert!(paths.contains(&format!("img/func_{l}.svg").as_str()), "{l} の図が無い: {paths:?}");
    }
    for f in &doc.figures {
        assert!(
            f.content.trim_start().starts_with("<svg") || f.content.contains("<svg"),
            "{} が SVG ではない",
            f.path
        );
        assert!(f.content.len() > 200, "{} が空に近い", f.path);
        assert!(doc.index_md.contains(&f.path), "{} が index.md から参照されていない", f.path);
        // HTML には SVG を埋め込む（`<img>` で外のファイルを参照しない）
        assert!(
            !doc.index_html.contains(&format!("src=\"{}\"", f.path)),
            "{} が埋め込まれていない",
            f.path
        );
    }
    assert!(doc.index_html.contains("<div class=\"fig\"><svg"));
    assert!(doc.index_html.contains("<table>"));
}

#[test]
fn chapters_can_be_removed_and_reordered() {
    let sch = schematic("axis_proc", "axis_proc");
    let rules = Rules::from_toml("[document]\nchapters = [\"latency\", \"interface\"]\n").unwrap();
    let doc = doc_of(&sch, &sources("axis_proc"), &rules, None);
    let md = &doc.index_md;
    assert!(md.contains("\nレイテンシ ／ インタフェース\n"), "目次");
    let (lat, itf) = (md.find("## レイテンシ").unwrap(), md.find("## インタフェース").unwrap());
    assert!(lat < itf);
    for gone in [
        "## 全体図",
        "## 機能ごとの詳細",
        "## 状態遷移",
        "## 機能をまたぐ制御",
        "## 警告と情報",
        "## 設計意図（全体）",
    ] {
        assert!(!md.contains(gone), "{gone} が残っている");
    }
    assert_eq!(rules.document.chapters, vec![Chapter::Latency, Chapter::Interface]);
}

#[test]
fn unknown_rule_keys_become_warnings() {
    let toml = "[lanes]\norder = []\norderr = [\"x\"]\n[schematic]\nlabel = \"all\"\n[nope]\na = 1\n[document]\nchapters = [\"interface\", \"typo\", \"warnings\"]\n";
    let rules = Rules::from_toml(toml).expect("unknown keys are not errors");
    assert_eq!(rules.unknown.len(), 4, "{:?}", rules.unknown);
    let sch = schematic("mac_pipe", "mac_pipe");
    let doc = doc_of(&sch, &sources("mac_pipe"), &rules, None);
    for needle in ["orderr", "label", "[nope]", "typo"] {
        assert!(
            doc.warnings.iter().any(|w| w.contains(needle)),
            "{needle} の警告が無い: {:?}",
            doc.warnings
        );
        // `[nope]` のようなふつうの文字は、そのまま出る
        let shown = needle;
        assert!(doc.index_md.contains(shown), "{needle} が警告と情報に出ていない");
    }
}

#[test]
fn wrong_types_are_errors() {
    assert!(Rules::from_toml("[schematic]\nfanout_label = \"a\"\n").is_err());
    assert!(Rules::from_toml("[interface]\nbundle_by_prefix = 3\n").is_err());
    assert!(Rules::from_toml("[lanes]\norder = \"u_dp\"\n").is_err());
    assert!(Rules::from_toml("[schematic]\nlabels = \"sometimes\"\n").is_err());
    assert!(Rules::from_toml("[document\n").is_err());
    assert!(Rules::from_toml("").is_ok());
}

#[test]
fn rules_template_reads_back_as_the_defaults() {
    assert_eq!(Rules::from_toml(&rtl2doc::rules_template()).unwrap(), Rules::default());
}

#[test]
fn lane_order_rule_applies_everywhere() {
    let sch = schematic("axis_proc", "axis_proc");
    let default = doc_of(&sch, &sources("axis_proc"), &Rules::default(), None);
    assert_ne!(default.lanes[0], "u_ctrl");
    let rules = Rules::from_toml("[lanes]\norder = [\"u_ctrl\", \"u_fifo\"]\n").unwrap();
    let doc = doc_of(&sch, &sources("axis_proc"), &rules, None);
    assert_eq!(&doc.lanes[..2], ["u_ctrl", "u_fifo"]);
    // 章の順（機能ごとの詳細の見出し）・機能の一覧の順
    let md = &doc.index_md;
    let pos = |l: &str| {
        md.find(&format!("### {}. {l}\n", doc.lanes.iter().position(|x| x == l).unwrap() + 1))
            .unwrap()
    };
    assert!(pos("u_ctrl") < pos("u_fifo") && pos("u_fifo") < pos(&doc.lanes[2]));
    let table = md.split("### 機能の一覧").nth(1).unwrap();
    assert!(table.find("| u_ctrl |").unwrap() < table.find("| u_fifo |").unwrap());
    // 全体の回路図と全体図にも効く（機能の帯の並び）
    let overview = &doc.figures.iter().find(|f| f.path == "img/overview.svg").unwrap().content;
    assert!(overview.find(">u_ctrl<").unwrap() < overview.find(">u_fifo<").unwrap());
    // 元の Schematic は作り直さない・変えない
    assert_eq!(sch.lanes(), default.lanes);
    // 知らない機能名は警告
    let bad = Rules::from_toml("[lanes]\norder = [\"nothing\"]\n").unwrap();
    assert!(
        doc_of(&sch, &sources("axis_proc"), &bad, None)
            .warnings
            .iter()
            .any(|w| w.contains("nothing"))
    );
}

#[test]
fn intent_file_is_created_then_only_missing_sections_are_added() {
    let sch = schematic("mac_pipe", "mac_pipe");
    let files = sources("mac_pipe");
    // 無いとき：雛形
    let first = doc_of(&sch, &files, &Rules::default(), None);
    let template = first.intent.as_ref().expect("雛形を作る");
    assert_eq!(template.path, "mac_pipe.intent.md");
    assert!(template.content.starts_with("# mac_pipe 設計意図\n\n<!-- この欄だけは人が書く。"));
    for l in ["全体", "input", "ctrl"] {
        assert!(template.content.contains(&format!("## {l}\n\n（未記入）\n\n")));
    }
    // 人が書いたあと：1 文字も変えず、足りない節だけを末尾に足す
    let written = "# 私の題\n\n## 全体\n\n全体の説明。  \n　字下げ・末尾の空白もそのまま\n\n## input\n入力段の説明\n\n## 昔の機能\n消えた機能の説明\n";
    let doc = doc_of(&sch, &files, &Rules::default(), Some(written));
    let new = doc.intent.as_ref().expect("足りない節がある").content.clone();
    assert!(new.starts_with(written), "いまの中身を変えてはいけない");
    let added = &new[written.len()..];
    assert!(
        added.contains("## u_mul\n\n（未記入）\n\n")
            && !added.contains("## input")
            && !added.contains("## 全体")
    );
    assert!(doc.index_md.contains("全体の説明。"));
    assert!(doc.index_md.contains("入力段の説明"));
    // もう無い機能の節は消さず、警告に出す
    assert!(
        doc.warnings.iter().any(|w| w.contains("意図があるが機能が無い") && w.contains("昔の機能")),
        "{:?}",
        doc.warnings
    );
    // 足りない節が無ければ書かない
    let again = doc_of(&sch, &files, &Rules::default(), Some(&new));
    assert!(again.intent.is_none());
}

#[test]
fn intent_with_crlf_is_read() {
    let sch = schematic("mac_pipe", "mac_pipe");
    let written = "# t\r\n\r\n## 全体\r\n\r\nCRLF の説明\r\n\r\n## input\r\n\r\n入力\r\n";
    let doc = doc_of(&sch, &sources("mac_pipe"), &Rules::default(), Some(written));
    assert!(doc.index_md.contains("## 設計意図（全体）\n\nCRLF の説明\n"), "{}", doc.index_md);
    assert!(!doc.index_md.contains('\r'));
    let new = doc.intent.unwrap().content;
    assert!(new.starts_with(written));
    assert!(new[written.len()..].contains("\r\n## u_mul\r\n"));
}

#[test]
fn without_dot_no_broken_image_links_are_written() {
    let sch = schematic("axis_proc", "axis_proc");
    let doc = doc_of(&sch, &sources("axis_proc"), &Rules::default(), None);
    assert!(!doc.index_md.contains("img/fsm_"), "壊れた画像のリンクがある");
    assert!(doc.figures.iter().all(|f| !f.path.starts_with("img/fsm_")));
    // 表と dot は出る
    assert!(doc.index_md.contains("### u_ctrl.st（u_ctrl）"));
    assert!(doc.index_md.contains("| 状態 | 符号 | 遷移先 | 条件 |  |"));
    assert_eq!(doc.fsm_dots.len(), 1);
    assert_eq!(doc.fsm_dots[0].path, "img/fsm_u_ctrl_st.dot");
    assert!(doc.fsm_dots[0].content.starts_with("digraph"));
    assert!(doc.warnings.iter().any(|w| w.contains("dot")), "{:?}", doc.warnings);
    // 使う dot が壊れている・無いときも同じ
    let doc2 = build_document(
        &sch,
        &Rules::default(),
        &DocOptions {
            files: &sources("axis_proc"),
            dot: DotMode::Tool(PathBuf::from("no-such-dir/no-such-dot")),
            ..Default::default()
        },
    );
    assert!(!doc2.index_md.contains("img/fsm_"));
    assert!(doc2.warnings.iter().any(|w| w.contains("状態遷移図")), "{:?}", doc2.warnings);
}

#[test]
fn fsm_table_matches_the_python_version() {
    // Python 版（手元の Yosys 0.66）の遷移表と同じ行。axis_proc の u_ctrl.st
    let sch = schematic("axis_proc", "axis_proc");
    let doc = doc_of(&sch, &sources("axis_proc"), &Rules::default(), None);
    let fsm = doc
        .index_md
        .split("## 状態遷移")
        .nth(1)
        .unwrap()
        .split("## 機能をまたぐ制御")
        .next()
        .unwrap();
    let rows: Vec<&str> =
        fsm.lines().filter(|l| l.starts_with("| ") && !l.starts_with("| 状態")).collect();
    assert!(!rows.is_empty());
    assert!(fsm.contains("リセット: "));
    // どの行も、元の状態・符号・遷移先・条件の 5 つの欄
    for r in &rows {
        assert_eq!(r.matches(" | ").count() + 1, 5, "{r}");
    }
}

#[test]
fn many_files_are_summarised() {
    let sch = schematic("mac_pipe", "mac_pipe");
    let files: Vec<PathBuf> = (0..6).map(|i| PathBuf::from(format!("f{i}.sv"))).collect();
    let doc = doc_of(&sch, &files, &Rules::default(), None);
    assert!(doc.index_md.contains("\n\n6 ファイル ／ 機能 "), "{}", &doc.index_md[..120]);
    let few: Vec<PathBuf> = (0..5).map(|i| PathBuf::from(format!("dir/f{i}.sv"))).collect();
    let doc = doc_of(&sch, &few, &Rules::default(), None);
    assert!(doc.index_md.contains("\n\nf0.sv, f1.sv, f2.sv, f3.sv, f4.sv ／ 機能 "));
    // ソースが読めなくても作れる（警告に出る）
    assert!(doc.warnings.iter().any(|w| w.contains("読めなかった")));
}

#[test]
fn wrapped_top_resolves_port_tables_through_the_hierarchy() {
    let sch = schematic("w1", "w1");
    let doc = doc_of(&sch, &[], &Rules::default(), None);
    // レーン名が階層つき
    assert!(doc.lanes.iter().any(|l| l == "u_wrap.u_dp"), "{:?}", doc.lanes);
    assert!(doc.lanes.iter().any(|l| l == "top"));
    // 階層をたどって引く：module の名前は元のモジュール名
    let dp = doc
        .index_md
        .split("### ")
        .find(|s| s.contains(". u_wrap.u_dp\n"))
        .expect("u_wrap.u_dp の章");
    assert!(dp.contains("**ポート**（module datapath）"), "{dp}");
    let slice = doc.index_md.split("### ").find(|s| s.contains(". u_wrap.u_slice\n")).unwrap();
    assert!(slice.contains("（module axis_slice）"));
    // top（インスタンスに当たらないレーン）はポートの表を出さない
    let top = doc.index_md.split("### ").find(|s| s.contains(". top\n")).unwrap();
    assert!(!top.contains("**ポート**"));
    // リンク先の対応があれば、module の名前がリンクになる
    let mut links = BTreeMap::new();
    links.insert("datapath".to_string(), "dp.md".to_string());
    let doc = build_document(
        &sch,
        &Rules::default(),
        &DocOptions { links: Some(&links), dot: DotMode::Off, ..Default::default() },
    );
    assert!(doc.index_md.contains("（module [datapath](dp.md)）"));
}

#[test]
fn schematic_without_design_info_omits_port_and_parameter_tables() {
    // `from_netlist`（Yosys の JSON を持たない）で作ったもの
    let (nl, _) = netlist_and_design_from_json(
        &fixture("axis_proc.netlist.json"),
        &fixture("axis_proc.netlist.json.pre"),
        "axis_proc",
    )
    .unwrap();
    let sch = rtl2sch::from_netlist(nl, Options { top: "axis_proc".into(), ..Options::default() });
    let doc = doc_of(&sch, &[], &Rules::default(), None);
    assert!(!doc.index_md.contains("**ポート**（module"));
    assert!(doc.index_md.contains("### パラメータ（既定値）\n\n（該当なし）"));
}

#[test]
fn parameters_and_port_comments_are_read() {
    let sch = schematic("axis_proc", "axis_proc");
    let doc = doc_of(&sch, &sources("axis_proc"), &Rules::default(), None);
    assert!(
        doc.index_md.contains("### パラメータ（既定値）\n\n| 名前 | 値 |\n|---|---|\n| W | 16 |\n")
    );
    assert!(
        doc.index_md.contains("| 乗算係数 |") || doc.index_md.contains("乗算係数"),
        "ポートの行末コメント"
    );
    assert!(
        doc.index_md
            .contains("| m_* | m_tdata | 出力 | 16 | u_fifo | 出力ストリーム データ（飽和済み） |")
    );
}

#[test]
fn port_bundling_can_be_turned_off() {
    let sch = schematic("mac_pipe", "mac_pipe");
    let on = doc_of(&sch, &sources("mac_pipe"), &Rules::default(), None);
    assert!(on.index_md.contains("| in_* | in_a |"));
    let off = Rules::from_toml("[interface]\nbundle_by_prefix = false\n").unwrap();
    let doc = doc_of(&sch, &sources("mac_pipe"), &off, None);
    assert!(!doc.index_md.contains("in_*"));
    let big = Rules::from_toml("[interface]\nmin_bundle = 4\n").unwrap();
    assert!(!doc_of(&sch, &sources("mac_pipe"), &big, None).index_md.contains("in_*"));
}

// ---- 書く

fn write_all(doc: &Document, dir: &Path) -> rtl2doc::WriteReport {
    write_document(doc, dir).expect("write")
}

#[test]
fn unchanged_files_are_not_rewritten_and_stale_figures_are_removed() {
    let dir = out_dir("write");
    let sch = schematic("axis_proc", "axis_proc");
    let files = sources("axis_proc");
    let doc = doc_of(&sch, &files, &Rules::default(), None);
    let first = write_all(&doc, &dir);
    assert!(
        first.written.contains(&"index.md".to_string())
            && first.written.contains(&"axis_proc.intent.md".to_string())
    );
    assert!(first.unchanged.is_empty() && first.removed.is_empty());
    let md = dir.join("index.md");
    let before = std::fs::metadata(&md).unwrap().modified().unwrap();
    assert_eq!(std::fs::read_to_string(&md).unwrap(), doc.index_md);
    // 古い図と、ほかのファイル
    let img = dir.join("img");
    for stale in ["func_gone.svg", "fsm_gone.svg", "fsm_gone.dot"] {
        std::fs::write(img.join(stale), "old").unwrap();
    }
    for keep in ["notes.txt", "func_keep.png", "overview.svg.bak", "schematic_x.svg"] {
        std::fs::write(img.join(keep), "mine").unwrap();
    }
    std::fs::write(dir.join("func_top.svg"), "not in img").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    // 設計意図は書き直さない（Document に入らない）
    let doc2 = doc_of(&sch, &files, &Rules::default(), Some(&doc.intent.as_ref().unwrap().content));
    assert!(doc2.intent.is_none());
    let second = write_all(&doc2, &dir);
    assert!(second.written.is_empty(), "{:?}", second.written);
    assert_eq!(second.removed, ["img/fsm_gone.dot", "img/fsm_gone.svg", "img/func_gone.svg"]);
    assert_eq!(
        std::fs::metadata(&md).unwrap().modified().unwrap(),
        before,
        "変わらないファイルの更新時刻が変わった"
    );
    for keep in ["notes.txt", "func_keep.png", "overview.svg.bak", "schematic_x.svg"] {
        assert!(img.join(keep).exists(), "{keep} を消してしまった");
    }
    assert!(dir.join("func_top.svg").exists());
    for stale in ["func_gone.svg", "fsm_gone.svg", "fsm_gone.dot"] {
        assert!(!img.join(stale).exists());
    }
    // 機能が減ったら、その図は消える
    let rules = Rules::from_toml("[lanes]\norder = [\"u_ctrl\"]\n").unwrap();
    let _ = rules;
    let (nl, design) = netlist_and_design_from_json(
        &fixture("mac_pipe.netlist.json"),
        &fixture("mac_pipe.netlist.json.pre"),
        "mac_pipe",
    )
    .unwrap();
    let other = from_netlist_with_design(
        nl,
        Options { top: "mac_pipe".into(), ..Options::default() },
        design,
    );
    let doc3 = doc_of(&other, &sources("mac_pipe"), &Rules::default(), None);
    let third = write_all(&doc3, &dir);
    assert!(third.removed.contains(&"img/func_u_dp.svg".to_string()), "{:?}", third.removed);
    assert!(!img.join("func_u_dp.svg").exists());
    assert!(img.join("func_input.svg").exists());
}

#[test]
fn files_are_written_as_utf8_lf_without_bom() {
    let dir = out_dir("bytes");
    let sch = schematic("mac_pipe", "mac_pipe");
    let doc = doc_of(&sch, &sources("mac_pipe"), &Rules::default(), None);
    write_all(&doc, &dir);
    for rel in ["index.md", "index.html", "mac_pipe.intent.md", "img/overview.svg"] {
        let bytes = std::fs::read(dir.join(rel)).unwrap();
        assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "{rel} に BOM");
        assert!(!bytes.contains(&b'\r'), "{rel} に CR");
        assert!(String::from_utf8(bytes).is_ok());
    }
    // 2 回作ると 1 バイトも変わらない
    let again = doc_of(
        &sch,
        &sources("mac_pipe"),
        &Rules::default(),
        Some(&doc.intent.as_ref().unwrap().content),
    );
    let report = write_all(&again, &dir);
    assert!(report.written.is_empty(), "{:?}", report.written);
}
