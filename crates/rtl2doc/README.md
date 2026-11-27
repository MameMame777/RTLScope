# rtl2doc

RTL から「設計書」（Markdown と、図を埋め込んだ HTML）を、**ルールだけで**作る。AI は使わない。
出力は RTL とルールと設計意図のファイルだけで決まる。回路図は [`rtl2sch`](../rtl2sch/README.md) の上に載る。
Python の試作 `rtl2doc.py` の移植。

## 使い方

```
rtl2doc FILES… --top <top> -o <出力フォルダ> [--rules <rules.toml>] [--yosys <パス>] [-I <include のフォルダ>]
```

- 終わりに `→ <out>/index.md, index.html（機能: a, b, c）` を出す。警告は標準エラーに `警告: …` で出す。
- Yosys の探し方・エラーの出し方は `rtl2sch` と同じ（`--yosys` → 環境変数 `RTL2SCH_YOSYS` → PATH の `yosys` → `yowasp-yosys`）。
  Yosys の JSON は一時フォルダに書いて消す（出力フォルダに残さない）。Yosys が失敗したときは、出力の全文を `<out>/<top>.yosys.log` に書く。
- 状態遷移図には Graphviz の `dot` を使う（環境変数 `RTL2SCH_DOT` → PATH）。無いときは遷移の表だけにして、警告に出す
  （`.dot` は出す。Markdown に壊れた画像のリンクは書かない）。
- `--rules` を省くと既定値。`rules_template()`（ライブラリ）が、説明つきの雛形を返す。

## 出力

```
<out>/index.md              設計書（Markdown）
<out>/index.html            閲覧用（SVG を埋め込んだ 1 ファイル）
<out>/<top>.intent.md       設計意図（人が書く。無ければ雛形を作る。作り直しても消さない）
<out>/img/overview.svg      機能単位の全体図
<out>/img/schematic_all.svg 全体の回路図
<out>/img/func_<機能>.svg   機能（レーン）ごとの回路図（外とのつながりは旗）
<out>/img/fsm_<名前>.svg    状態遷移図（.dot も）
```

- **出力は入力だけで決まる**：日時・絶対パス・実行ごとに変わるものを入れない（ソースのファイルの絶対パスは、基準のフォルダ `DocOptions::base_dir`
  の下なら相対パス、それ以外はファイル名だけにして出す。CLI の基準は、渡したファイルの共通の親フォルダ）。改行は LF、UTF-8（BOM なし）。同じ入力で 2 回作ると 1 バイトも変わらない。
- **変わらないファイルは書かない**（更新時刻を変えない）。
- **書く順**：設計意図のファイル → 図（`img/`）→ `index.md` → `index.html`。途中で失敗したら、その先は書かない（古い `index.md` と新しい図が混ざる時間を短くする）。
- **top の名前**（`<top>.intent.md`・`<top>.yosys.log` のファイル名になる）に `..`・`/`・`\`・`:` が入っていたら、何も書かずに `Error::UnsafeTop`。
- **古い図を残さない**：`img/` の `func_*.svg`・`fsm_*.svg`・`fsm_*.dot` のうち、今回作らなかったものは消す。この 3 つの形の名前だけで、ほかのファイルには触らない。
- 図のファイル名は、機能名・FSM 名の英数と `_` 以外を `_` にしたもの。同じ名前になったら 2 つ目から `_2`・`_3` を付ける。

### 章

設計意図（全体）／インタフェース／全体図／機能ごとの詳細／レイテンシ／状態遷移／機能をまたぐ制御／警告と情報。
章の順と有無は `rules.toml` の `[document] chapters`。

| 章 | 中身 |
|---|---|
| 設計意図（全体） | 設計意図のファイルの `## 全体` |
| インタフェース | ポートの表（同じ接頭辞の束・機能・ソースの行末コメント）とパラメータの既定値 |
| 全体図 | 機能を帯にした図と、機能の一覧（FF 数・ビット数・段の範囲・FSM/RAM） |
| 機能ごとの詳細 | 機能ごとに、設計意図・ポート（インスタンスに当たるとき）・回路図・記憶素子の表・機能の境界を越える入力と出力 |
| レイテンシ | 入力ポート → 出力ポートの、データ経路で通る記憶素子の最大数（同期読み出しのメモリは 2） |
| 状態遷移 | FSM ごとに、状態遷移図・リセット状態・遷移の表・出力 |
| 機能をまたぐ制御 | 別の機能から来る制御（CE・リセット・MUX 選択・FSM 入力）の一覧 |
| 警告と情報 | クロック系統・ラッチ・記号なしのセル・意図の未記入など |

表の行の並びは決めてある（実行しても変わらない）。機能ごとの「入力」は送り元（外部入力 → 機能の並び順）→ 信号名、「出力」は行き先
（機能の並び順 → 外部出力）→ 信号名、「機能をまたぐ制御」は受け側の機能の並び順 → 記憶素子が最初に出る段 → 信号名 → ピン。
信号の名前は `Schematic::net_name` で引く。

**名前の出し方**（`[schematic] names`、既定は `short`）：
- 機能ごとの章の「記憶素子」「入力」「出力」（と CE の欄）の名前は、その章の図（`func_<機能>.svg`）に出る名前と同じ文字にする
  （図の範囲からの相対の短い名前。ぶつかるときは短くしない。`rtl2sch::Diagram::shown_name` で、図を描くのと同じ決め方で引く）。
  図の旗と表の行が、目で対応づけられる。
- 章をまたぐ所（インタフェース・レイテンシ・状態遷移・機能をまたぐ制御・警告）は、いつも全部の名前。
- `names = "full"` なら、図も表も全部の名前（Python 版と同じ）。

**読める長さに**：「警告と情報」の名前を並べる行（自動命名・ループ・メモリ・ラッチ・意図未記入）とレイテンシの「データ経路なし」は 12 個まで、
超えたら「ほか N 個」。1 ビットずつに分かれた名前（`q[0]`…`q[3]`）は、連続する添字だけ `q[3:0]` にまとめる。
「機能をまたぐ制御」の記憶素子の欄は、まとめたうえで 8 個まで。

**Markdown のエスケープ**：RTL 由来の文字（コメント・信号名・機能名・状態名・警告）は、Markdown（CommonMark ＋ GFM）として解釈されうる所だけ `\` を付ける。
`index.md` は生の文字でも読まれ git の差分にも出るので、ふつうの名前や式（`u_dp.l_r[0]`・`a&b`・`cnt<3'd3`）はそのまま出す。
- いつも：`\`・`*`・`` ` ``・`~`・`|`・`@`。`_` は語の端（前か後ろが英数字でない）のときだけ（`u_dp.mul_r` はそのまま、`_x_` は `\_x\_`）。
- 形によって：`[`（直後が `^`＝脚注）・`]`（直後が `(`・`[`・`:`＝リンク・参照）・`&`（`&amp;` のような実体参照の形）・`<`（直後が英字・`/`・`!`・`?`＝タグ）・
  `http://`・`https://` の `:`・語の頭の `www.` の `.`（自動リンク）。`>` はそのまま。
- FSM の「出力:」の行のバッククォートは、中に `` ` `` があれば囲いを増やす。設計意図の文（人が書く Markdown）はそのまま通す。道具が書く文字（見出し・番号・`m_*`）はエスケープしない。

## ルール（rules.toml）

```toml
[lanes]
order = []                 # 機能の並び。全体の回路図・全体図・章の順の全部に効く
[schematic]
labels = "auto"            # auto / all / none
fanout_label = 4
fanout_global = 8
long_span = 4
names = "short"            # short：図の範囲からの相対の短い名前（機能ごとの章の表も、その章の図と同じ名前）/ full：全部の名前
[interface]
bundle_by_prefix = true    # 同じ接頭辞（最初の "_" まで）のポートを束にする
min_bundle = 2
[document]
chapters = ["intent_overall", "interface", "overview", "functions", "latency", "fsm", "control", "warnings"]
warn_missing_intent = true
```

- 書かなかった鍵は既定値（Python 版の `DEFAULT_RULES` と同じ。`[schematic] names` だけは Rust 版で足した鍵で、Python 版には無い）。雛形は設定の行をコメントにしてあり、道具が新しくなって既定値が変わっても、書いていない鍵は追従する。
- **知らない節・鍵・章の名前はエラーにしない**。「警告と情報」に出る（打ち間違いに気づけるように）。型が違うとき（`fanout_label = "a"` など）はエラー。
- `[lanes] order` に書いた機能が先、書いていない機能は既定の順（FSM を含む機能は下、ほかは FF の最終段が早い順）で後ろに付く。

## 設計意図のファイル

`<out>/<top>.intent.md`。人が書く。節の区切りは**行頭の `## `** だけ（`### ` は区切りではない）。CRLF でも読める。

- 先頭の BOM は見出しの判定で無視する（中身は変えない）。コードの囲い（行頭が ```` ``` ```` か `~~~`）の中の `## ` と、空白だけの見出し（`##   `）は節にしない。
- **UTF-8 として読めなければ止める**：`generate` は Yosys を回す前に `Error::IntentNotUtf8` を返し、何も書き換えない（Shift_JIS・Latin-1 を文字化けした全文で
  上書きしない）。アプリが自分で読むときは `rtl2doc::read_intent(path)`（UTF-8 でなければ同じエラー。無ければ `Ok(None)`）を使う。

- ファイルが無いとき：雛形を作る（題・頭のコメント・`## 全体` と各機能の節が `（未記入）`）。
- 節が足りないとき（機能が増えたなど）：いまの中身を **1 文字も変えず**、足りない節を末尾に足すだけ（いまの中身が CRLF なら足す行も CRLF）。
- 足りなければ何も書かない。
- もう無い機能の節は**消さない**。警告に「意図があるが機能が無い」と出す。
- `（未記入）` のままの節は警告に出る（`warn_missing_intent = false` で止められる）。

## ライブラリ

作ることと書くことを分けてある。アプリは回路図のために `rtl2sch::Schematic` をもう持っている。設計書は**その `&Schematic` から、Yosys を回さずに**作れる。

```rust
use rtl2doc::{DocOptions, DotMode, Rules, build_document, write_document};

// schematic: rtl2sch::build(..) で作ったもの（Yosys の JSON から作ったときは `design` に flatten 前の情報が入る）
let rules = Rules::from_toml(&rules_text)?;           // 既定値なら Rules::default()
let intent = std::fs::read_to_string(out.join("top.intent.md")).ok();
let doc = build_document(
    &schematic,
    &rules,
    &DocOptions { files: &sources, intent: intent.as_deref(), links: None, dot: DotMode::Auto, ..Default::default() },
);
// doc.top / doc.index_md / doc.index_html / doc.figures / doc.fsm_dots / doc.intent（変わるときだけ Some）/ doc.lanes / doc.warnings / doc.info
let report = write_document(&doc, &out)?;              // 何を書いた・消したか
```

- `DocOptions::base_dir`（任意）：出力に入ったソースの絶対パスの相対化の基準（上の「出力」）。
- `build_document` は `Rules::unknown`（知らない節・鍵）も `Document::warnings` に入れる。
- `build_document` はファイルを書かない（ソースのファイルを読むのと、`dot` を実行するだけ）。`Schematic` は変えない。
  機能の並び（`lanes.order`）が違う・図に題と凡例が要る場合は、`Schematic::with_order` で並びだけ替えた複製を使う（解析はやり直さない）。
- `generate(&GenerateInput)` が、ファイルと top から（Yosys を回して）作って書く通し（CLI が使う）。
- そのほか、`load_rules(Option<&Path>)`（ルールのファイルを読む）・`read_intent(&Path)`（設計意図を UTF-8 で読む）・`check_top(&str)`（top をファイル名に使えるか確かめる）・
  `updated_intent`（設計意図の新しい中身）を公開している。
- `links`：モジュール名 → リンク先。機能の章の「ポート（module X）」の X をリンクにする。

Yosys の JSON を持たない `Schematic`（`rtl2sch::from_netlist`）からも作れるが、ポートの表とパラメータの表は出ない
（flatten 前の情報が無いため。`from_netlist_with_design` か `rtl2sch::build` で作ったものには入っている）。

## Python 版との違い

- **設計意図のファイル**：Python 版は足りない節があるとファイルを丸ごと書き直す。この版は末尾に足すだけ。
- **包みの top**（top がインスタンスを 1 つ置いただけの設計）：1 つ下で機能を分けるので、機能名が `u_gpu_top.u_gpu_draw` のように階層つきになる。
  機能ごとの「ポート（module X）」は階層をたどって引く（Python 版は top の直下だけ）。`$paramod…` は元のモジュール名にする。
- **記憶素子の種類**：FF・FSM・メモリを区別する。**ラッチは FF ではない**（段に数えない。警告の「ラッチ」と「記号なしのセル」の対象）。
- **機能の割り当て**は `rtl2sch` の規則（Python 版の試作とは、組み合わせセル数個・ポートの機能で違うことがある）。
- **並び**：Python 版は辞書・集合の順に頼る所（機能ごとの入力・出力、機能をまたぐ制御）を、この版は順を決めて書く。表の行の集合は同じ。
- **自動の名前**（`reduce_and_1`）：型ごとの連番で、`Schematic` ごとに 1 回だけ決まる（Python 版は全部の型を通した連番で、呼ばれた順）。
  「自動命名」の情報は、表と図の文字に出てきたものだけを並べる。
- **FSM の条件**：式の否定は `!(cnt==3'd3)` とかっこでくくる（Python 版は `!cnt==3'd3`）。
- **記号の入った名前・コメント**：Markdown のエスケープをする（上の「Markdown のエスケープ」）。Python 版は `|` だけ。
- **パラメータの表**：`x`・`z` を含む値と 64 ビットを超える値は、数に直さず `4'b10x0` の形で出す（Python 版は 0 になる）。実数のパラメータは Yosys の JSON に入らないので出ない。
  リセット値も同じ決まり。
- **機能ごとの章の名前**：既定は、その章の図と同じ短い名前（`names = "full"` で Python 版と同じ全部の名前）。
- **長い並び**：「警告と情報」の名前の並びは 12 個まで・1 ビットずつの名前は `q[3:0]` にまとめる・機能をまたぐ制御の記憶素子の欄は 8 個まで。
- **FSM の出力**：「出力:」の行は、同じ名前を 1 つにする。FSM の入力の名前が決まらないとき（`in3`）は、つないでいるネットの名前（自動の名前を含む）。
- **警告の文**：ソースの絶対パスを出さない（ファイル名だけ）。
- **名前の中のソースのパス**：Yosys が関数の局所変数に付ける `…$func$<パス>:<行>$…` は、パスをファイル名だけにする（表だけ。図は `rtl2sch` の出力のまま）。
- **「CE」が空のとき**：Python 版は `!()` と書く所を `常時` にする。
- **機能をまたぐ制御**の記憶素子の欄：同じ素子が 2 回並ばないよう重複を除く。
- **ルールの `names`**：Python 版に無い。図に出す名前を、図の範囲からの相対の短い名前にする（既定。旗が長くなって図が横に広がるのを抑える）。
- **ネットラベル**：機能ごとの回路図の、機能の外とのつながりは旗。名前の決め方は `Schematic::net_name` の 1 つ。
- **Markdown の表のセル**：改行は空白にする（表の 1 行が崩れないように）。
- 図は `rtl2sch`（Rust）で描く。`overview.svg` はこのクレートが自前の文字列で作る。

## アプリからの使われ方

### RTLScope から

`rtlscope-docs`（このリポジトリ）が、仕様書（`rtlscope-spec`）とこのクレートの設計書を組み合わせて書きます。入口は 3 つで、中身は同じです。

- **CLI**：`rtlscope design <ファイル…> [--top <top>] [--dump <波形>] [--yosys <path>] [-o <基準のフォルダ>] [--json]`。終わりの値は、0＝両方書けた・1＝どちらかを書けなかった（書けたほうは書いてある）・2＝それ以外の失敗
- **GUI**：「設計書を書く…」で基準のフォルダを選ぶ。Schematic タブで作った回路図があれば、Yosys を回し直さずにそれを使う。書けたら `index.html` を開く
- **MCP**：`design_doc`（`out` に基準のフォルダの絶対パス）

置き場所・設計意図・ルール・作れなかったときの扱いは、下の Decision Hub と同じです（同じ設計を両方から作り直せる）。「変わったか」の印は Decision Hub の画面のためのもので、RTLScope は書きません。

### Decision Hub から

Decision Hub の画面「コード」の「設計書」（RTL のプロジェクトだけ）と、CLI `decision-hub rtl design` が、このクレートを使う（`crates/dh-rtl/src/design.rs`）。
押す操作は 1 つ「設計書を作る」で、**設計書（`docs/design/<top>/`）と仕様書（`docs/spec/`。RTLScope 由来のモジュールごとのページ）の両方を書く**。
設計書の機能ごとの章の「ポート（module X）」の X は、仕様書にあるモジュールのページへのリンクにする（`DocOptions::links`）。

- **解析は回路図と共有する**：アプリが覚えている `Schematic`（設計ごとに Yosys を 1 回）から、`build_document` で作る。`generate` は使わない。
- **置き場所**：`docs/design/<top>/`（`index.md`・`index.html`・`<top>.intent.md`・`img/`）。ルールは `docs/design/rules.toml` の 1 つで、top をまたぐ。無ければ、雛形（`rules_template()`）を 1 回だけ書く（あるものは書かない）。
- **「変わったか」の印**：`.decisionhub/rtl/design/<top>.json`（コミットしない場所）。作ったときの、読んだソースとヘッダの印・設計意図とルールの更新時刻（と大きさ）を書く。
  画面を開いたときに比べ、「RTL」「設計意図」「ルール」のどれが変わったかを札で言う。印が無い・壊れている・古い形のときは「分からない」（札を出さない）。
  `.svh`・`.vh` を直したときも「RTL が変わった」になる。
- **設計意図は人が書く**：画面の「設計意図を書く」でコードの画面に開く。作り直しても手書きは消えない（足りない節を末尾に足すだけ）。UTF-8 でなければ、上書きせず理由を返す。
- **作れなかったとき**：Yosys が無い・読めない・時間切れ、ルールが読めない、設計意図が UTF-8 でない、は、エラーでなく `problem` で返す（仕様書だけ書けたことが分かる）。
  Yosys の標準パーサが読めない書き方の設計は、設計書も回路図も作れない（仕様書は書ける）。
- **注意**：「注意 N」の札は、作った直後だけ出す（保存していない）。
- **CLI**：`decision-hub rtl design [--top <top>] [--dump <波形>] [<フォルダ>]`。結果は標準出力に JSON。終わりの値は、0＝両方書けた・1＝どちらかを書けなかった・2＝それ以外の失敗（指定の誤り・設計が読めない・`--top` が設計に無い）。
  RTL を直したあとに、作業役が設計書を作り直すのに使う。
- **命令**：`rtl_design`（置き場所・中身・「変わったか」を読む。書かない）・`rtl_design_write`（書く）。
- **画面の描き方**：`index.md` を `react-markdown` と `remark-gfm` で描く。Markdown のエスケープ（上）は、これで文字どおりに出る。図は等倍で、横にスクロールする。

## 試験

```
cargo test -p rtl2doc
```

- `tests/doc.rs`：Yosys なし。`tests/fixtures/*.netlist.json(.pre)` から作る。期待値 `tests/golden/*.index.md`（`names = "full"` で作る）は Python 版の出力と突き合わせて確かめたもの
  （章と表の見出し・表ごとの行の集合・数・FSM の遷移）。`*.short.index.md`（既定の `short`）は Rust の出力のスナップショットで、`*.index.md` との違いは機能ごとの章の名前だけであることを試験で確かめる。
  図の SVG の中身は固定しない。作り直しは `UPDATE_GOLDEN=1 cargo test -p rtl2doc --test doc`（差分は人が読む）。
- `tests/e2e.rs`：Yosys を通す（見つからなければ飛ばす）。
- `tests/deep_chain.rs`：深い組み合わせの鎖を多くの FF が共有する設計・全部の FF が前の全部の FF に依存し入力が 256 を超える設計の時間と答え。
- `tests/robust.rs`：UTF-8 でない設計意図・top の名前・書く順・絶対パス・パラメータの表記。
- `tests/fixtures/sym.sv`：記号の入った名前とコメント・同期メモリ・MUX の選択・ループ・`safe()` で同じ名前になる 2 つの機能（期待値は Python 版と突き合わせた）。
- `examples/bench.rs`：Yosys の JSON から、設計書を作る時間を測る。
