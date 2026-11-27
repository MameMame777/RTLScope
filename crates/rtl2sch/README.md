# rtl2sch

SystemVerilog の RTL を、Yosys のネットリスト経由で「列 = FF の段数、行 = 機能」の回路図（SVG）にします。
enum 型のレジスタは FSM として読み、状態遷移図（Graphviz の dot / SVG）も出します。Rust のライブラリと CLI の両方があります。
Python の試作ツール（`rtl2sch.py`。2026-11-23 に渡された、ネットラベルとレーンの並びを足した新しい版を含む）の移植で、
ライブラリは画面や MCP に組み込めるよう、図を「図形のリスト（Scene）」として取り出せます。
RTLScope では、`rtlscope sch`・GUI の Schematic タブ・MCP の `schematic` と、設計書の生成（[`rtl2doc`](../rtl2doc/README.md)。`rtlscope-docs` が組み合わせる）で、このライブラリを使います。
Decision Hub（`RustWork/DecisionHub`）もこのクレートを path で参照し、ブロック図の画面の回路図（`crates/dh-rtl` の `schematic.rs`）と設計書で使います。正本はこのリポジトリです（2026-11-28 に Decision Hub から戻した）。

## 回路図の読み方

- 列：左から「入力」、「FF 1段目」、「FF 2段目」…、「出力」。灰色の帯が FF の列で、FF の間にある組み合わせ回路の部品は、
  その領域の小列（FF に近いほど右）に並びます。
- 行：機能ごとの横帯（レーン）。名前は帯の左上に出ます。
- 太線はバス（`/` の横の数字が幅）、細線は 1 ビット。`●` は分岐、`○` は反転入力、`▷` はクロック（clk の配線は省略）、
  青字は定数、`⟲` はデータのループの中にある FF（1 段として数える）。
- ネットラベル（旗）：右向きの五角形で、中に信号の名前が書いてあります（バスなら `a [16]` のように幅が続く）。
  線を引かない代わりに、出る側（出力ピンの右）と受ける側（入力ピンの手前）に同じ名前の旗を置きます。
  機能をまたぐ制御・遠い帰還・多分岐の配線と、描く範囲の外とのつながりが旗になります（[ネットラベル](#ネットラベル旗)を見る）。
- 記号：FF は矩形（下に `8b rst=0` のように幅とリセット値）。FSM は薄黄色の角丸矩形（下に状態名の一覧）。
  メモリは薄青色の角丸矩形（題は `RAM 16×17b 非同期読出` など）。選択器は台形、加減乗算は円（`+` `−` `×`）、
  AND/OR/XOR/NOT はゲートの形、比較は角丸の矩形に `== 2'd1` のように定数ごと書きます。その他のセル（ラッチ `$dlatch` 系を含む）は矩形に型名です。

## 要るもの

| もの | 用途 | 無いとき |
|---|---|---|
| Yosys | RTL を読む（必須）。`read_verilog -sv`（標準パーサ）で読めるものだけが対象 | エラーで止まる。探した順がメッセージに出る |
| Graphviz の `dot` | 状態遷移図を `.svg` にする | `.dot` だけ書き、警告を出して続行する（終了コードは 0） |

確かめた版は Yosys 0.66（手元の msys2）。同じ RTL で Yosys 0.71 の JSON も試験に入れてある（段数表は同じ）。
Python 版は 0.71 で作ったので、版でセルの並びが変わることがあります（既知の課題）。
YoWASP のように `.cmd` で配られる Yosys も使えます（`--yosys` に `.cmd` を指す。空白を含むパスでもよい）。

## CLI

```
rtl2sch <RTL のファイル>... --top <モジュール名> [-o <出力.svg>] [--title <題>] [--order a,b,c] [--yosys <パス>]
        [--only <名前,…> | --lane <レーン,…>] [--labels auto|all|none] [--names short|full]
        [--fanout-label <N>] [--fanout-global <N>] [--long-span <N>]
rtl2sch <RTL のファイル>... --top <モジュール名> --list-instances
```

| 引数 | 意味 | 既定 |
|---|---|---|
| `<RTL のファイル>` | 1 つ以上 | （必須） |
| `--top` | トップのモジュール名 | （必須） |
| `-o`, `--out` | 回路図の SVG の出力先。フォルダが無ければ作る | `<top>.sch.svg` |
| `--title` | 図の題 | top |
| `--order` | レーンの並び（カンマ区切り）。重複は最初のものだけ。書かなかったレーンは、そのあとに既定の順で続く | 既定の並び（「図の決まり」の「レーンの並び」）（FSM を含むレーンは下、ほかは FF の最終段が早い順） |
| `--yosys` | Yosys の場所 | 下記 |
| `--only` | 描くインスタンス（階層名をカンマ区切りで。`u_a` は下の入れ子も含み、`u_a.` は `u_a` に直接書かれた論理だけ、`.` はトップの論理）。[選んで描く](#選んだインスタンスだけを描く)を見る | 全部 |
| `--lane` | 描くレーン（機能）の名前（カンマ区切り）。そのレーンの部品とポートだけを描き、外とのつながりは旗にする。[レーンで選んで描く](#レーンで選んで描く)を見る。`--only` とは同時に使えない | 全部 |
| `--labels` | どの接続を旗にするか：`auto`（機能をまたぐ制御・遠い帰還・多分岐だけ）・`all`（同じ機能の隣の列以外を全部）・`none`（全部線で。描く範囲の外とのつながりだけは旗）。[ネットラベル](#ネットラベル旗)を見る | `auto` |
| `--fanout-label` | 受け側がこの数以上のとき、機能をまたぐ・迂回する接続を旗にする | 4 |
| `--fanout-global` | 受け側がこの数以上のとき、大域信号として全部を旗にする | 8 |
| `--long-span` | 後ろ向き・迂回の配線がこの列数を超えたら旗にする | 4 |
| `--names` | 旗と、FF などの上の名前の出し方：`short`（図の範囲からの相対の名前）・`full`（階層つきの全部の名前）。[名前](#名前)を見る | `short` |
| `--list-instances` | インスタンスの一覧（`階層名<TAB>モジュール`）を標準出力に出して終わる。SVG もほかのファイルも書かない。`--only`・`--lane` とは同時に使えない | — |

`--labels`・`--names` と 3 つのしきい値は、`--only`・`--lane` で絞った図にも効きます。引数の数の既定値は、ライブラリの定数
`rtl2sch::labels::FANOUT_LABEL`・`FANOUT_GLOBAL`・`LONG_SPAN`（Python 版の同名の定数と同じ値）です。

環境変数：

| 名前 | 意味 |
|---|---|
| `RTL2SCH_YOSYS` | Yosys の場所（`--yosys` が無いとき）。空なら未指定と同じ |
| `RTL2SCH_YOSYS_TIMEOUT` | Yosys を待つ秒数（小数可。既定は無し＝終わるまで待つ。超えたら Yosys を止めて失敗にする。ライブラリは `YosysFrontend::timeout`） |
| `RTL2SCH_DOT` | dot の場所。無ければ PATH の `dot` |
| `RTL2SCH_DOT_TIMEOUT` | dot を待つ秒数（既定 30。超えたら dot を止めて `.dot` だけ残す） |

Yosys の探し方：`--yosys` → `RTL2SCH_YOSYS` → PATH の `yosys` → PATH の `yowasp-yosys`。指定したのに無いときは、
次の候補へ落ちずにエラーにします（別の版で黙って動かさないため）。

Yosys に渡すファイルの順：渡された順を保ち、`package` を宣言するファイルは「それを参照する最初のファイル」（`import p::*;`・`p::name`）の直前にだけ動かします
（参照するファイルが先だと、Yosys が定数の範囲を解決できず落ちます）。パッケージが別のパッケージを参照するときも同じ規則で、
循環があるときは元の順です。元から参照より前にあるものは動かさないので、`` `define `` だけのファイルを先頭に置く入力も、そのまま通ります。
`package automatic p;`・`package static p;` も宣言として数えます。

出力（`-o x.sch.svg` のとき）：

| ファイル | 中身 |
|---|---|
| `x.sch.svg` | 回路図 |
| `x.sch.netlist.json` / `x.sch.netlist.json.pre` | Yosys のネットリスト（flatten 後と前） |
| `x.sch.fsm_<信号名>.dot` / `.svg` | FSM ごとの状態遷移図（信号名は `.` を `_` にし、80 文字まで） |
| `x.sch.yosys.log` | Yosys がエラーで終わったとき（文法エラーなど）だけ。出力の全文。入力ファイルが無い・`--top` が無い・Yosys が見つからない・名前が使えない、などのときは作らない |

標準出力は段数表だけです（1 行目 `機能<TAB>段<TAB>FF`、以下 1 FF 1 行。別の道具へそのまま渡せます）。
書いたファイルの名前と警告は標準エラーに出ます。段数表は、回路図の SVG を書けたあとで出します。
失敗すると終了コード 1（引数の誤りは clap の 2）で、標準出力は空です。

失敗したときの出力の扱い：前の実行で書いた `x.sch.svg`・`x.sch.netlist.json` は消さずに残ります（新しい結果ではないので注意）。
Yosys が壊れた JSON を書いたときは、その壊れた `x.sch.netlist.json` が残ります。状態遷移図の `.svg` だけは、
dot が失敗したときに古いものを消します（`.dot` が新しいのに `.svg` が古い、という食い違いを残さないため）。

`--top` に使える名前：空白・`;`・`"`・`'`・`#`・制御文字を含まず、`-` で始まらないもの（英数字・`_`・`$`・`.`・`\`・`=` などは通るので、
`$paramod\mod\W=8` のような Yosys のモジュール名も使えます）。Yosys のスクリプトに入る文字列なので、区切りや引用になる文字はコマンドの
注入になりうるため、Yosys を起動する前に断ります。入力ファイルと出力先のパスは引用して渡すので、空白・`;`・`#` を含んでよく、
`"` と改行などの制御文字だけを断ります。

実行例（このリポジトリの試験用 RTL）：

```
rtl2sch crates/rtl2sch/tests/fixtures/mac_pipe.sv --top mac_pipe -o out/mac_pipe.sch.svg
rtl2sch crates/rtl2sch/tests/fixtures/axis_proc.sv --top axis_proc --order u_slice,u_dp,u_fifo,u_ctrl -o out/axis_proc.sch.svg
rtl2sch crates/rtl2sch/tests/fixtures/axis_proc.sv --top axis_proc --labels none -o out/axis_proc.lines.svg        # 旗なし（全部線）
rtl2sch crates/rtl2sch/tests/fixtures/axis_proc.sv --top axis_proc --lane u_dp,u_fifo -o out/axis_proc.dp_fifo.svg   # レーンで選んで描く
```

## 図の決まり

**段数**：データの経路だけで数えます。FF の入力側へ組み合わせ回路をたどり、前段の FF・入力ポートを求め、
選択（MUX の S）・許可（EN）・リセット・セット・FSM の全入力・メモリの書き込みデータ以外のピンを control として、
control を通った経路は段数に数えません。前段との間に data の経路が 1 本でもあれば data です。
data の接続だけで強連結成分（ループ）を求めて 1 つにまとめ、段数 = 前段の最大段数 + 1（入力ポートは 0）。
ループの中の FF には `⟲` を付けます。同期読み出しのメモリは +2 段です（アドレスを受けて 2 クロック後にデータが出る）。
段数は「通る FF の数」で、valid や CE で止まる実サイクル数ではありません。

**機能（レーン）**：ノードには持ち主（どのインスタンスに書かれたか。フロントエンドが決めて渡す）があり、
インスタンスの中のノードは、持ち主のインスタンスのレーンに置きます。トップに直接書かれた論理（持ち主が `.`）は、結線だけの top でなければ、後段・前段の FF から決めます。
解析はセルや FF の名前の形を見ません。

FF・FSM・メモリは、`(* func = "…" *)` 属性 → 持ち主の先頭の要素（`u_a.u_b` の FF なら `u_a`）→ top の順。
組み合わせ回路は、上から順に当てはまったもので決めます。

1. 出力ネットの `func` 属性
2. 持ち主がインスタンス（`.` でない）なら、その階層の FF のレーンで多数決（票は FF の持ち主の階層で数える）。FF が無ければ持ち主の先頭の要素
3. 根に FF・FSM・メモリが 1 つも直接書かれず、根より下の階層にはあるとき（部品をつなぐだけの top）は、そのレーン `top`
4. data の経路でつながる後段の FF のうち、段数が最小のもののレーン
5. 前段の FF のうち、段数が最大のもののレーン
6. top

3 以降は、持ち主が `.` のセルだけが使います。3 は、結線だけの top の組み合わせ論理を、近くの FF の多数決で任意の機能に混ぜずに `top` に置くための規則です
（Python 版の新しい版の `pure_structural_top` と同じ）。根は次の「包みの top」で決めます。包みでない設計では、根は top です。

**包みの top**：top の中にインスタンスが 1 つあるだけの設計（`gpu_top_bd` が `u_gpu_top` を 1 つ置いただけ、など）は、
そのままだと全部の FF が 1 本のレーンに入り、機能の区分が消えます。そこで「レーンの根」を決めます。
top から始めて、いまの階層に直接あるインスタンス（中に部品を持つもの）がちょうど 1 つで、その階層に直接書かれた
FF・FSM・メモリが 1 つも無いあいだ、その 1 つのインスタンスへ下ります（下りた先に子のインスタンスが無ければ、そこで止まります。
平らなモジュールを包んだだけなら、そのモジュールを top にしたときと同じレーン分けです）。
上の規則は、top の代わりに根を基準に当てます。根の直下のインスタンスのレーンの名前は階層名のまま（`u_gpu_top.u_gpu_draw`）、
根に直接書かれた論理と、根より上（包み）に直接書かれた組み合わせ論理やポートは、今までの「top に直接書かれた論理」の規則で `top` などに入ります。
包みでない設計では、根はいつも top で、結果は変わりません。選んで描くとき（`--only`）も、同じレーンを使います。

出力ポートは駆動元（最初の 1 つ）のレーン、入力ポートは行き先のレーンの重み付き多数決（data = 2、control = 1）。
どこにもつながらないポート（clk など）は描きません。

**レーンの並び**：`--order`（`Options::order`）があれば、書いたレーンが先で、書かなかったレーンは既定の順であとに続きます。
既定の並びは、FSM を含むレーン（制御系）を下にし、それ以外は「FF の最終段が早い順 → 最初の段 → 一番左の列 → 名前」
（データの流れ順に上から。FF・FSM・メモリの無いレーンは段を 99 として扱うので、上の並びのいちばん後ろ）です。
旧版の「そのレーンの最左の列の順」は、Python 版の新しい版で変わりました。並びは `Schematic::lanes()` で取れます（解析のときに 1 回だけ決めます）。
絞った図では、描く部品だけで同じ規則を当てます。

**FSM になる条件**：enum 型のレジスタ（Yosys に `fsm_encoding = auto` を付けさせて `$fsm` セルにする）。
状態名は enum の名前、入力は信号名か駆動する論理の式（深さ 2 まで、60 文字を超えたら `in<i>`）、
出力は信号名か `st==X`・`st!=X`・`st∈{…}`・`f(st,in)`。状態遷移図はリセット状態が二重丸、自己遷移は灰色です。

**そのほか**：シフトレジスタはビットごとの FF に分けます。ラッチ（`$dlatch` 系）は FF ではなく、段数に数えず「その他」の矩形です。
メモリは `$mem_v2` のまま 1 つの記号で描きます。

## ネットラベル（旗）

大きい設計では、機能をまたぐ制御・遠い帰還・多分岐の線が図を覆います。そこで、線の代わりに、出る側と受ける側へ同じ名前の旗（右向きの五角形、高さ 14）を置きます。
旗は `What::Flag` の図形（五角形・文字・ピンから旗までの短い線）です。旗は配線と同じネットの鍵（駆動ノードと出力ピン）を持つので、画面は旗を押したときに、同じネットの線と旗を全部光らせられます。

**何を旗にするか**（`--labels`。`DrawSettings::labels` の `LabelMode`）

| 設定 | 旗にする接続 |
|---|---|
| `auto`（既定） | 次のどれかに当たる接続（下） |
| `all` | 「同じ機能の隣の列」（経路 A）以外の全部 |
| `none` | 描く範囲の外とのつながりだけ（それ以外は全部線） |

`auto` は、接続（駆動元から受け側のピンへの 1 本）ごとに、次のどれかなら旗にします。受け側の数 `fanout` は、そのネットの枝の本数です。
「遠い」は、別の機能に入る、または経路 C（後ろ向き・間の列に部品があって迂回するもの）であることです。

1. `fanout` が `--fanout-global`（既定 8）以上：大域信号（`rst_n` など）として全部を旗にする
2. `fanout` が `--fanout-label`（既定 4）以上で、遠い
3. 行き先が制御のピン（選択・許可・リセット・セット）で、遠い
4. 経路 C で、別の機能に入る、または列の隔たりが `--long-span`（既定 4）を超える

加えて、同じ入力ピンに旗にする接続が 1 本でもあれば、そのピンに来る接続は全部旗にします（線が旗の中を通らないように）。
判定は Python 版の `want_label` と同じです（設定はグローバル変数でなく `DrawSettings` で渡す）。

**範囲の外とのつながり**：[選んで描く](#選んだインスタンスだけを描く)・[レーンで選んで描く](#レーンで選んで描く)で、描く範囲の外と結ばれる配線は、`--labels none` でも必ず旗になります。
旧版の破線の五角形（境界ポート。`What::Boundary`・`Node.boundary`）は無くなりました。旗の向きと外側の相手は `What::Flag` の `boundary`（`FlagBoundary { input, peers }`）が持ちます。

- 外から入る配線は、受け側のピンの旗。同じピンに来る外からの配線は 1 つにまとめます。
- 外へ出る配線は、駆動側のピンの旗で、駆動元のピンごとに 1 つです。図の中に受け手もあるときは、その旗と同じ旗です。
- 旗の元になる情報は `ExtLink`（向き・描く範囲の中のノードとピン・ネット `ExtNet` の一覧・外側の相手 `peers`）で、絞った図の `View::ext` に入っています。

**まとめ方と置き場所**

- **同じピンに来る旗は 1 つ**にまとめ、SystemVerilog の連結の書き方で上位ビットから `{a, b} [17]` と書きます。幅は、受け側のピンのうち、それぞれのネットのビットの数の合計です。
  同じ名前のネットは 1 つにまとめ（ビット数は足す）、1 ビットずつ分かれた名前（`r[3]`…`r[0]`）は連続していれば `r[3:0]` にします。
  まとめたあとの名前が 3 個を超えるときは、上位から 3 個と `…+N`（`{a, b, c, …+12} [16]`）に縮めます。縮めたときの全部の名前は、旗の `What::Flag::title`（SVG の `<title>`。ポインタを置くと出る）に入ります。
  押したときに光る鍵は、含むネットの全部です（SVG では `data-net`、2 つ目から `data-net2`・`data-net3`…）。
- **下向きのピン**の旗は、部品の左下に置きます。ピンの下端から下へ線を下ろして左へ折り、旗につなぎます（`Flag::bottom`）。
  旗を描くとき（`labels` が `none` でないとき）は、下向きのピンに信号がつながる部品の下に、旗の分の高さを空けます（`layout::BOTTOM_FLAG_SPACE`）。
- **旗の幅**は、書く文字（バス幅の ` [16]` を含む）で決めます（`labels::flag_width`。半角だけなら `6.2 × (文字数 + 5) + 14`、Python 版の `label_w` と同じ）。全角は 1.75 倍と数えます。
  配線のチャネルの幅も同じ値です。Python 版は、位置を決めたあとに ` [16]` の分を足すので、旗が記号に重なります。

## 名前

旗と、FF・FSM・メモリの上の名前は、1 つの決め方にそろえてあります。全体の図でも、一部の図でも、設計書（`rtl2doc`）の表でも、同じ信号は同じ名前です。

**信号の名前**（`Schematic::net_name(ノード, 出力ピン)`。実体は `labels::NetNames`）

- 入力ポート・FF・メモリはその名前。FSM は出力の名前（無ければ FSM の名前）。
- 組み合わせセルは、名前の付いた出力ネットがあればその名前（`$` を含む内部名は名前にしない）。
- 名前の無いものは**自動の名前**：`reduce_and_1`・`and_1` のように、セルの型ごとの連番です。`Schematic` を作るときに、ノードの並びの順で 1 回だけ決めます
  （何を先に描いたかに依らない）。設計にもとからある名前と同じになる番号は飛ばします。Python 版は全部の型を通した連番で、呼ばれた順に決めます。
- 名前から決まらない FSM の入力（`in0`・`in3`）は、その入力をつないでいるネットの名前にします（駆動元が 1 つに決まるときだけ）。
  回路図の FSM の箱・状態遷移図の条件・設計書の遷移の表が、同じ名前になります。
- 関数の局所変数に Yosys が付ける `…$func$<パス>:<行>$…` の `<パス>` は、ファイル名だけにします（`rtl2sch::tidy_name`。ネットリストを作るときに 1 回）。
  置き場所で図が変わることも、フォルダの名前が図に入ることも無くなります。

**短い名前**（`--names short`。既定。`NameMode::Short`）：図の範囲からの相対の名前にします。範囲の階層名と `.` を頭から取ります。

- 範囲：絞った図は、描く部品の持ち主の階層名の最も長い共通の接頭辞（トップに直接書かれた部品とポートは数えない）。
  全体の図は、レーンの根（上の「包みの top」。包みでなければ空で、短くしない）。
- 短くすると、同じ図の別の名前と同じ文字になるものは、どちらも短くしません（1 枚の図の中で、同じ文字の旗は必ず同じネットにするため）。
- `--names full` は何も短くしません（階層つきの全部の名前。`net_name` と同じ）。
- 図の名前は `Diagram::shown_name(全部の名前)` で引けます。`rtl2doc` は、機能ごとの章の表の名前を、その章の図と同じ文字にするのに使います。

## 選んだインスタンスだけを描く

設計が大きいと配線が混んで読めなくなるので、インスタンス（ブロック図のブロックに当たるもの）を選んで、その部品だけの回路図を描けます。
複数選べます。ライブラリと CLI のほか、RTLScope の GUI の Schematic タブ（ブロック図で選んだブロックに絞る）と、Decision Hub のブロック図の画面（`crates/dh-rtl` の `schematic.rs`）が、ブロックを選ぶたびに呼びます。

```
rtl2sch axis_proc.sv --top axis_proc --list-instances            # 選べる名前（階層名とモジュール名）
rtl2sch axis_proc.sv --top axis_proc --only u_dp -o out/dp.svg   # u_dp だけ
rtl2sch axis_proc.sv --top axis_proc --only u_dp,u_fifo -o out/dp_fifo.svg
rtl2sch mac_pipe.sv --top mac_pipe --only . -o out/top.svg       # トップに直接書かれた論理だけ
```

- 名前はインスタンスの階層名（`u_dp`、入れ子は `u_a.u_b`）。`u_dp` は下の入れ子も含みます。名前の末尾に `.` を付けた `u_dp.` は、
  `u_dp` に直接書かれた論理だけ（入れ子の子は含めない）。`.` はどのインスタンスにも入らない論理（トップ自身）。
  `u_a.` と `u_a` の子の全部（`u_a.u_b`・`u_a.u_c` …）を選ぶと、`u_a` を選んだ図と同じになります。
  子とのつながりは旗になります（名前は駆動元の名前。[名前](#名前)を見る）。
- 絞ったとき、標準出力の段数表も状態遷移図（`.fsm_*.dot`/`.svg`）も、選んだ範囲の分だけです。題は `<top> / u_dp, u_fifo.`（書いたとおりの名前。`--title` があればそれ）。
- 知らない名前は、終了コード 1 のエラーです（ある名前を添えます）。選んだ範囲に描くものが無いときも終了コード 1 で、理由が付きます：
  何も選んでいない／選んだインスタンスに部品が残っていない（中身が配線だけ・定数だけ・最適化で消えた、または同じ中身の別のインスタンスに Yosys がまとめた）／
  トップに直接書かれた論理が無い（`.`）。複数選んだうちの一部だけに部品が無いときは、図は描いて、標準エラーに `警告: u_x: 描く部品が無い…` と出します。
- `--list-instances` も Yosys を回しますが、JSON は一時フォルダに書いて消します。

**図の決まり**

- **段数は設計全体のまま。** `u_dp` だけ描いても `u_dp.mul_r` は「FF 2段目」です（解析は設計全体で 1 回。段数・領域・深さ・レーン・`⟲` は全体の値）。
  部品が 1 つも無い列は詰めます（`u_dp` だけなら、入力｜FF 2段目｜FF 3段目｜FF 4段目｜出力。FF の列だけでなく、組み合わせの小列も詰めます）。
  レーンは全体のレーンのまま（持ち主のインスタンスのレーン）、描く部品の無いレーンは出しません。並びは、描く部品に既定の並び（「図の決まり」の「レーンの並び」）の規則を当てたもの（`--order` があればそれ）。
- **選んだ範囲の外とのつながりは、旗にします**（[ネットラベル](#ネットラベル旗)）。`--labels none` でも旗です。
  入る旗は受け側のピンごとに 1 つ（同じピンに外から来る配線は 1 つにまとめる）、出る旗は駆動元のピンごとに 1 つです（同じ信号が外の何か所に出ても 1 つ）。
  選んだ部品どうしの配線は残り、外どうしの配線は描きません。制御の信号（リセット・イネーブル）も旗になります（クロックはもともと描きません）。
  凡例の「▭ ネットラベル」は、絞った図でも出ます（凡例が収まるよう、絞った図の幅を広げます）。
  ⟲ の付いた FF のループの相手が選んだ範囲の外にあっても、⟲ は付いたままで、帰還は出る旗と入る旗になります。
  旗の名前は、図の中の旗と同じ決め方（駆動元の名前。`Schematic::net_name`）です。旗のバス幅は、出る旗は駆動元の出力ピンの幅、入る旗はまとめた受け側のピンのビットの数の合計です。
- 本物のポート（トップの入力・出力）は、選んだ部品につながっていれば、今までどおり実線で描きます（幅 86）。レーンは、入力は接続先のレーンの重み付き多数決、出力は駆動元のレーンです。
- 全インスタンスと `.` を選ぶと、絞らない図と 1 バイトも変わりません（題を同じにしたとき。空の列も凡例も同じ）。

**画面のための情報**：旗の図形 `What::Flag` の `boundary`（`FlagBoundary { input, peers }`）が、外側の相手（`Peer`：ノードの添字と、そのノードの持ち主のインスタンス）を持ちます。
SVG では旗に `data-flag="1"`・配線と同じ `data-net`（含むネットが複数なら `data-net2`…）が付き、範囲の外とのつながりの旗には `data-boundary="in|out"` と `data-peers="添字@持ち主,…"` も付きます。
`What::Node` と `What::Net` の添字は、絞った図でも全体の `Netlist::nodes` の添字です（旗が表す外側のネットは、外側の本当の駆動元の鍵で返します）。

**ライブラリから使う**：Yosys と解析は 1 回だけ。選び方を変えて何度でも描けます（`examples/select.rs`。`cargo run -p rtl2sch --example select -- <RTL> <top> [名前 ...]`）。

```rust
use std::path::PathBuf;
use rtl2sch::{build, Options, Selection, YosysFrontend};

fn main() -> Result<(), rtl2sch::Error> {
    let s = build(&YosysFrontend::default(), &[PathBuf::from("axis_proc.sv")],
                  Options { top: "axis_proc".into(), ..Options::default() })?;   // 解析はここで 1 回
    for i in s.instances() {
        println!("{}\t{}", i.path, i.base_module);                // 階層名・元のモジュール名（`$paramod…` の飾りを外したもの）
    }
    let dp = Selection::new(["u_dp"]);
    let d = s.diagram_of(&dp)?;                                    // 配置・配線・Scene だけをやり直す
    print!("{}", s.stage_table_of(&dp)?);                          // 段数表（段数は全体の値）
    let svg = s.svg_of(&Selection::new(["u_dp", "u_fifo"]))?;      // 選び直しても Yosys も解析もやり直さない
    let _ = (d, svg);
    Ok(())
}
```

選び方は `Selection`。文字列の書き方（`u_a`・`u_a.`・`.`）は `Selection::new` と CLI だけのもので、プログラムからは
`Selection::from_picks([Pick::tree("u_a"), Pick::own("u_b"), Pick::top()])` のように、下も含む（`Pick::tree`、`Scope::Tree`）か
自身だけ（`Pick::own`、`Scope::OwnOnly`）かを明示して作れます。

`Schematic` の追加：`instances()`・`selected_nodes(&Selection)`・`diagram_of`・`scene_of`・`svg_of`・`stage_rows_of`・`stage_table_of`・`fsm_diagrams_of`。
絞った図の `Diagram::view`（`View`）が、配置に使った小さなネットリスト（範囲の外のノードは入らない。外とのつながりは `ext`）、全体の添字との対応（絞った → 全体は `origin`、
全体 → 絞ったは `sub_index`）、`warnings`（描く部品が無いものの説明）を持ちます。どの値が全体の添字でどれが絞ったほうの添字かは、`View` の doc に表があります
（図形の `What` は全体の添字、`Diagram::layout`・`routing` は絞ったほうの添字）。
`Node` に `owner`（持ち主）・`owner_basis`（何から決めたか）・`clk`（FF のクロックのビット）、`Netlist` に `instances`・`nets` が増えました。
`Error` に `UnknownInstance`・`NothingSelected { names, reason }`（`NothingReason` は `NoNames`・`NoParts`・`NoTopLogic`）・`UnknownLane { name, known }` が増えました。

**分かっている限界**

- ノードの持ち主は名前から決めます（`$flatten\u_dp.$…` の接頭辞、レジスタ・FSM・メモリの名前の階層、接頭辞の無い素の名前 = トップ）。
  Yosys の最適化が作った `$auto$…` の組み合わせセルは名前に手がかりが無いので、つながり先の持ち主（まず出力側の多数決、無ければ入力側）で決めます
  （`Node::owner_basis` が `Neighbors`）。試験用の 2 例と c1〜c7 では、mac_pipe 4 個・axis_proc 4 個・c2 1 個で、残りは 0 個でした（手で確かめ済み）。
  1 つのセルが別々のインスタンスの FF に使われていると、多数の側の持ち主になります。
- Yosys が親と子の同じ論理を 1 つのセルにまとめる（`opt_merge`）と、そのセルは flatten の接頭辞が付いた側（子）の持ち主になります。
  親の `wire en = !full` と子の `!full` が同じセルになる場合など、親の論理が子の図に出て、親を選ぶと範囲の外とのつながり（旗）になります。
- 絞った図の帯の名前は、選んだインスタンスの名前と同じとは限りません。`func` 属性（`(* func = "input" *)`）が付いた部品は、その機能の帯に入ります。
  持ち主が `.`（トップ）の論理は、後段・前段の FF のレーンに入るので、`.` を選ぶと、ほかのインスタンスの名前の帯が出ます。
  `u_a.u_b` を選んだ図の帯は、持ち主の先頭の要素（`u_a`）です。
- 旗の幅は文字数からの見積もりです（半角を 1、U+024F を超える文字を 1.75 とする）。字体が違う環境では、はみ出すことがあります。
- 全インスタンスと `.` を選んだときだけ、全体の図と同じ（空の列も残す）になります。そうでない選び方では、全体の図で空の列（同期読み出しのメモリで飛ぶ段など）も詰めます。

## レーンで選んで描く

インスタンスでなく、レーン（機能）の名前で選んで描きます。設計書（`rtl2doc`）の機能ごとの回路図が、これを使います。

```
rtl2sch axis_proc.sv --top axis_proc --lane u_dp,u_fifo -o out/dp_fifo.svg
```

- 部品も入力・出力ポートも、そのレーンに割り当てられたものだけを描きます。描く範囲の外とつながる配線は旗です（`--labels none` でも）。
- 段数・領域・深さ・`⟲` は設計全体の値のまま、部品の無い列は詰めます。全部のレーンを選ぶと、絞らない図と同じ図になります。
- 題は `<top> / u_dp, u_fifo`（`--title` があればそれ）。標準出力の段数表と状態遷移図も、選んだレーンの分だけです。`--only` とは同時に使えません。
- 知らない名前は終了コード 1（`Error::UnknownLane`。ある名前を添えます）。何も選ばなければ `Error::NothingSelected`。
  選べる名前は `Schematic::lanes()`（図の並びの順。例の `axis_proc` なら `u_slice`・`u_dp`・`u_fifo`・`top`・`u_ctrl`）です。
- ライブラリでは `schematic.diagram_of_lanes(&["u_dp".to_string()], &draw)`。

## ライブラリとして使う

```rust
use std::path::PathBuf;
use rtl2sch::{build, Options, YosysFrontend};

fn main() -> Result<(), rtl2sch::Error> {
    // RTL を Yosys で読んで解析する（Yosys は PATH か環境変数 RTL2SCH_YOSYS で見つける。YosysFrontend の `yosys` 欄で直接指してもよい）
    let schematic = build(
        &YosysFrontend::default(),
        &[PathBuf::from("mac_pipe.sv")],
        Options { top: "mac_pipe".into(), ..Options::default() },
    )?;

    print!("{}", schematic.stage_table());       // 段数表
    let scene = schematic.scene();                // 図形のリスト。scene.items の各要素が `what`（何の絵か）と `shape` を持つ
    println!("図形 {} 個", scene.items.len());
    std::fs::write("mac_pipe.sch.svg", schematic.svg()).expect("SVG を書けなかった");   // SVG の文字列
    for node in &schematic.netlist.nodes {        // 解読した FSM（状態・遷移・リセット状態）
        if let Some(fsm) = &node.fsm_info {
            println!("{} {}", fsm.name, fsm.states.len());
        }
    }
    let dots = schematic.fsm_diagrams();          // 状態遷移図（dot の文字列）
    println!("状態遷移図 {} 枚", dots.len());
    Ok(())
}
```

動く例は `examples/library.rs`（`cargo run -p rtl2sch --example library -- <RTL> <top>`）で、上のコードと同じ中身です。
Yosys を起動せず、Yosys が書いた JSON（flatten 後と前の 2 つ）から作る入口もあります：
`from_netlist(netlist_from_json(main_json, pre_json, "top")?, options)`。この形は `src/lib.rs` の doctest として
`cargo test -p rtl2sch` で確かめています。

| 型・関数 | 役割 |
|---|---|
| `Frontend` / `YosysFrontend` | RTL → `Netlist`。別のフロントエンドに差し替えられる |
| `Netlist` | ノード（FF・FSM・メモリ・組み合わせ・ポート）と辺。ノードは元のコードの位置（`src`）を持つ |
| `Analysis` | 段数・⟲・領域・深さ・機能（レーン）。ノードと同じ添字 |
| `Schematic` | 解析まで済んだもの。`layout()`・`diagram()`・`scene()`・`svg()`・`stage_rows()`。`design`（flatten 前のポート・パラメータ・インスタンスの接続。設計書が使う） |
| `Scene` | 図形（矩形・線・円・パス・文字）のリスト。各図形が「どのノード・ネット・レーン・列の絵か」（`What`）を持つ。SVG の文字列は作らない |
| `fsm::FsmInfo` | 解読した FSM（状態・符号・遷移・リセット状態・入力名・出力名・警告） |
| `Error` | 失敗の種類（`match` で場合分けできる。`#[non_exhaustive]`） |

`Error` の種類：`InputNotFound`・`YosysNotFound`・`YosysSpecNotFound`・`YosysSpawn`・`YosysFailed`（全文は `yosys_log()`）・
`Io`・`Json`・`MissingModule`（候補は Yosys が読んだモジュール名）・`InvalidTop`・`InvalidPath`（スクリプトを壊す文字）・
`NothingToDraw`（FF も組み合わせも無い）・`UnknownInstance`・`UnknownLane`・`NothingSelected`（選んで描くとき）。`$fsm` が壊れているときは
エラーにせず、`FsmInfo::warnings` に理由を入れて、読めた分だけで続けます。

**旗と名前のための API**（旗の設定は `Options::draw` が既定で、引数で替えて描き直せる。解析も Yosys もやり直さない）

| 型・関数 | 役割 |
|---|---|
| `DrawSettings`（`labels`・`fanout_label`・`fanout_global`・`long_span`・`names`） | 描き方の設定。`Default` は CLI の既定と同じ |
| `LabelMode`（`Auto`・`All`・`None`）・`NameMode`（`Short`・`Full`） | 旗にする接続・名前の出し方。`parse` は CLI の書き方（`auto` など）から |
| `Schematic::diagram_with(&DrawSettings)`・`diagram_of_with(&Selection, &DrawSettings)` | 設定を替えて描く（`diagram`・`diagram_of` は `options.draw` で） |
| `Schematic::diagram_of_lanes(&[String], &DrawSettings)`・`lanes()` | レーンで選んで描く・選べるレーンの名前 |
| `Schematic::with_order(&[String])` | 解析をやり直さず、レーンの並びだけ替えた複製 |
| `Schematic::net_name(ノード, ピン)`・`net_names()`（`NetNames`） | 信号の名前（旗・設計書の表と同じ） |
| `Diagram::shown_name(全部の名前)`・`shortener()`（`Shortener`） | その図に書く短い名前 |
| `ExtLink`・`ExtNet`（`View::ext`） | 範囲の外とつながる旗の元の情報 |
| `DesignInfo`（`ModuleInfo`・`PortInfo`・`InstanceInfo`・`PortDirection`） | flatten 前のポート・パラメータ・インスタンスの接続。`Schematic::design`。設計書の表の材料 |
| `from_netlist_with_design(netlist, options, design)`・`netlist_and_design_from_json`・`netlist_and_design_from_files`・`Frontend::netlist_with_design` | `DesignInfo` つきで作る入口（`from_netlist` は空の `DesignInfo`） |
| `tidy_name` | `$func$<パス>:<行>` のパスをファイル名だけにする |
| `Options::bare` | 題と凡例を描かない（画面が自分の言葉で出すとき） |

## Python 版との違い

| 項目 | Python 版 | Rust 版 |
|---|---|---|
| ラッチ | `dlatch` を FF にする | FF にしない（仕様書どおり。依頼者の決定）。段数に数えず「その他」の矩形 |
| FF の AD ピン | 無い | `$aldff` の AD を data のピンに残す |
| FSM の入力名の式 | 比較の入力で深さを数え直すので、深さの制限が効かない | 深さ 2 まで（仕様書どおり）。60 文字を超える式は `in<i>` |
| dot | 時間切れが無く、名前を逃がさない | 30 秒で止める（環境変数で変更）。`"` と `\` を逃がす。ファイル名は `.` 以外の記号も `_` にして 80 文字まで。dot が無い・失敗・時間切れなら `.dot` だけ残して警告し、古い `.svg` は消す |
| `--order` | 重複を考えていない | 重複は最初のものだけ |
| 旗の幅 | 位置とチャネルの幅を `label_w(名前)` で決めたあと、描くときにバス幅の ` [16]` を足す（旗が記号に重なる） | 描く文字（` [16]` を含む）で先に決める。全角は 1.75 倍 |
| 同じ入力ピンに来る旗 | 1 本ごとに旗を置く | 1 つにまとめて `{a, b} [17]`（4 個以上は `…+N`）。そのピンに来る接続は全部旗 |
| 下向きのピンの旗 | 重なることがある | 部品の左下に置き、部品の下に高さを空ける |
| 名前 | グローバルな辞書。自動の名前は全部の型を通した連番で、呼ばれた順 | `Schematic::net_name`。自動の名前は型ごとの連番で、作ったときに 1 回。図の範囲からの短い名前（`--names`） |
| 描く範囲の外とのつながり | 無い（選んで描く機能が無い） | 旗（`ExtLink`）。インスタンスでもレーンでも選べる |
| 包みの top | 扱わない | 根を決めて 1 つ下からレーンを分ける |
| 壊れた入力 | 壊れた入力で例外になることがある | 外から来るデータで panic しない。JSON・`$fsm` の壊れは `Error` か警告 |
| 標準出力 | 書いたファイル名（`→ …`）が段数表と同じ標準出力に混ざる | 段数表だけ（ファイル名・警告は標準エラー） |
| 比較記号（`<` `<=` `>` `>=`） | SVG に escape せず書くので、XML として壊れる | escape する |
| メモリの枠の幅 | 96 固定（題 `RAM 16×17b 非同期読出` が枠からはみ出す） | 「96 と、題が収まる幅」の大きいほう。題の幅は半角 6.0px・全角 10.0px（太字 10px）と左右 6px の余白から見積もる |
| 速さ | FF ごとに入力側を全部たどる | 組み合わせセルごとに届く前段を 1 回だけ求めて使い回す（結果は同じ。3 万セルの塊を 3 万 FF が共有する入力で 42 秒 → 0.16 秒）。レーン決めの探索も 1 回の伝播にした |
| エラーの出方 | 例外 | 日本語のメッセージ（何が悪いか・どうするか）と終了コード 1。Yosys の失敗は末尾 30 行を見せ、全文は `.yosys.log` |
| `.cmd`/`.bat` の Yosys | — | `cmd /C` で包まず標準ライブラリに任せる（空白を含むパス・`/` 区切りや `./` の相対パスでも通る） |
| ゲートレベルの型（`$_DFF_*`・`$_MUX_`・`$_AND_` など） | FF として扱い、ゲートにも記号を当てる | 「その他」の矩形（FF にしない）。今の Yosys スクリプトでは出ない形 |
| `--top` や入力のパス | 確かめずに使う | スクリプトを壊す文字（`;`・引用符・改行など）は Yosys を起動する前に断る（コマンドの注入を防ぐ） |
| 再帰 | 再帰で書かれ、再帰の上限を 10 万に上げている（深い入力ではスタックが足りなくなりうる） | 解析は再帰しない（SCC も自前の反復版。組み合わせや FF が何万段続いても落ちない） |
| ネットリストの名前 | `x.sch.svg` → `x.sch.netlist.json` | 同じ |
| 条件の `!` | 式の先頭に付けるだけ（`!cnt==3'd3`） | そのまま（括弧は付けない） |
| レーン（仕様書 §5.5 と違う点） | 名前から書かれたモジュールが分かるセル（`$flatten\<inst>.…`）だけ、その階層の FF のレーン。Yosys の最適化が作り直したセル（`$auto$…`）は後段／前段の FF のレーンに置く。FF は名前の最初の `.` より前 | 持ち主のインスタンスのレーンに置く（持ち主が `.` の論理は Python 版と同じ規則）。FF・FSM・メモリも持ち主の先頭の要素。依頼者が 2026-11-22 に決めた |

Rust 版の座標は、メモリの枠の幅・旗の幅（` [16]` を含める）・レーンの規則以外は、新しい Python 版と一致するように作ってあります
（旗のない図 `labels = none` は、全座標・全図形を試験で比べています）。ラッチを含む設計は、ラッチの扱い（上の表）が違うので一致しません。
レーンの規則が違うせいで Python 版と値が変わるのは、手元の例では axis_proc の 2 ノード（`$auto$opt_dff…` の組み合わせセル。`u_dp` のレーンから `u_ctrl` のレーンになる）だけです。
その例の期待値は、同じ規則を独立に書いた Python（`tests/golden/owner_lanes.py`）で作ります。
旗のある図（`auto`・`all`）は、同じ入力ピンの旗のまとめ・下向きのピンの旗・名前の短縮が Rust 版だけの決まりなので、Python 版とは座標が一致しません。
下の「開発」に、どの期待値が Python 由来で、どれが Rust の出力かを書きました。

## 既知の課題

仕様書の課題（そのまま）：

- Yosys が CE の条件を作り直した論理（例 `!= 2'd2` と `red`）は、RTL の記述との対応が見えにくい。
- 規模が大きいと、レーン下の横配線（経路 C）が増えて混み合う。
- 段数は「通る FF の数」で、valid や CE でデータが止まる場合の実サイクル数とは異なる。
- 複数クロックの区別、SystemVerilog の interface（Yosys 標準パーサが読めない）には未対応。

移植で分かったもの：

- Yosys の版でセルの並びが変わり、同じ RTL でも部品の縦の並びが変わりうる。
- FSM の下の状態名の一覧が、記号の枠より広くなることがある（そのまま）。
- 全角の名前だと、FSM の記号の幅が足りない（幅は文字数で見積もるため）。
- 長い名前が、隣の部品の名前と重なることがある。
- 出力名の `st∈{…}` と `f(st,in)` は、Yosys が実際に作る形で確かめられていない（試験の RTL に出てこない）。
- 組み合わせループに関わるセルは、レーン決めが遅い経路に落ちる（結果は同じ。ループが大きいと遅い）。
- 規模が大きいと SVG が大きくなる（3 万 FF の入力で約 48 MB）。
- Yosys の標準パーサが読めない構文（interface・一部の SystemVerilog）は読めない。`package` は、上の順の決まりで読める。
- このリポジトリでブロック図の側（RTLScope）が使う SystemVerilog のパーサ `sv-parser-parser` は、途中結果の表が 1024 件で固定されていて、
  あふれると正しい式が構文エラーになる。上流（0.13.5 が最新）が直るまで、`vendor/sv-parser-parser/` の写し（表を 300,000 件にしただけ。`VENDORED.md`）を `[patch.crates-io]` で使う。
- 旗を付けると、図が横に広がる。myGPU の `u_gpu_draw.u_raster` は、線だけ（`labels = none`）で 10,447 px、旗を付けると約 22,000 px（実装の側の実測）。
  チャネルごとに旗の幅が足されるため。名前を短くする（`--names short`）のは、この広がりを抑えるため。旗の幅の合計を減らす案（旗の置き場を列に分けるなど）は、まだ無い。
- 旗の幅は文字数からの見積もりで、旗の位置は部品の枠・ほかの線と重ならないように試験（`tests/flag_overlap.rs`）で数えているが、字体が違う環境の見え方は確かめていない。
- 呼ぶ側：このリポジトリでは `rtlscope sch …`（中身は同じ `rtl2sch::cli::run_from`。終わりの値は実行ファイルと同じで、0＝書けた、1＝描けなかった、2＝引数の誤り）と、`rtlscope-docs`（`rtlscope design`・GUI・MCP）。
  Decision Hub は path で参照し、ブロック図の画面の回路図（`crates/dh-rtl` の `schematic.rs`）・設計書（画面の「設計書」と `decision-hub rtl design`）・`decision-hub rtl sch …` で使う。
- 日本語を含むパスは、Yosys（Windows の msys 版 0.66 で確かめた）に渡らず、「ファイルが無い」になる。
- メモリの題の幅は、Windows の Edge の字体で合わせてある。Helvetica・Arial の無い環境では、題が枠からはみ出しうる。
- 入力ファイルが数百あると、Yosys に渡すコマンドラインが長さの上限（Windows で約 3.2 万文字）を超えうる。
- 解析は再帰しないが、配置・配線・SVG の書き出しを何十万ノードで試してはいない（SVG は規模に比例して大きくなる）。

## 開発

```
cargo test -p rtl2sch
cargo clippy -p rtl2sch --all-targets -- -D warnings
cargo doc -p rtl2sch --no-deps
```

Yosys が無いと、Yosys を使う試験は `skipping` と出して飛ばします。

**期待値の種類**（`tests/golden/`）

| ファイル | 作り方 |
|---|---|
| `*.layout.txt`・`*.nodes.txt`・`*.fsm.txt`・`*.none.scene.txt` | Python 版から作った（`make_*_golden.py`）。Rust の出力は写していない。旗なし（`labels = none`・`names = full`）の図を、全座標・全図形で比べる |
| `*.stages.txt` | 仕様書の表と Python 版の報告から手で作った（`tests/stages.rs`） |
| `*.scene.txt`（`auto`）・`*.all.scene.txt`（`all`） | **Rust の出力から作ったスナップショット**。Python 版が持たない決まり（旗のまとめ・下向きの旗・名前の短縮）が入るため、突き合わせられない。作ったあとに画像にして目で確かめ、`tests/flag_overlap.rs`（重なりの数え上げ）と `tests/labels.rs`・`tests/merged_flags.rs`（性質）で守る |
| `*.only_*.scene.txt`（選んで描く） | Rust の出力から作ったスナップショット（同上） |

作り直し：Rust の期待値は `RTL2SCH_BLESS=1 cargo test -p rtl2sch --test scene`（選んで描くものは `--test select`）。差分は人が読むこと。

**Python 由来の期待値の作り直し**：`tests/golden/make_*_golden.py` は、移植元の Python 版（`rtl2blk/rtl2sch.py`）を呼んで期待値を作ります。
Rust の出力は写しません。

1. Python 版の置き場：git には入っていません。新しい版は、このリポジトリの本体のチェックアウトの `doc/rtl2doc.zip`
   （無ければ依頼者からもらう）を適当なフォルダに展開すると、`rtl2blk/rtl2sch.py` ができます（古い版は `doc/rtlscopeupdate2/rtl2sch.zip`。旗とレーンの並びは新しい版で作る）。
   この `rtl2blk` のフォルダが、スクリプトの第 1 引数です。
2. 作り直し（クレートのフォルダで）：

```
python -I tests/golden/make_layout_golden.py <rtl2blk のフォルダ> tests/fixtures/<名前>.netlist.json tests/fixtures/<名前>.netlist.json.pre <top> [--order a,b,c] > tests/golden/<名前>.layout.txt
```

   `make_scene_golden.py` も同じ引数（`<名前>.scene.txt`）。`make_nodes_golden.py` と `make_fsm_golden.py` は各ファイルの頭の説明を見てください。
3. Python 版そのままでは Rust 版と違う所は、スクリプトの中で Python 側を包んで合わせてあります（何をなぜ合わせたかは各スクリプトの頭にも書いてあります）：

   | スクリプト | Python 側にそろえること |
   |---|---|
   | `make_nodes_golden.py` | レーン（`R.assign_lanes` の代わりに `owner_lanes.py` を使う。下を見る） |
   | `make_layout_golden.py` | メモリの枠の幅（`layout_pins` を包んで、Rust 版と同じ式で幅と出力ピンの x を直す）。レーン（同上） |
   | `make_scene_golden.py` | メモリの枠の幅（同上）。レーン（同上）。旗の幅（`new_py.py`。Python 版は ` [16]` を後から足すので、Rust 版と同じく描く文字で先に決める）。比較記号（`<` `<=` `>` `>=`）の escape（Python 版は escape しないので XML が壊れる）。比較記号の文字の末尾の空白（Python は定数が無いと `== `、Rust は `==`。両側とも前後の空白を落とす） |

   レーンの規則は、Rust 版が仕様書 §5.5（Python 版）と違い、ノードの持ち主（書かれたインスタンス）のレーンに置くので、
   Python 側の `assign_lanes` を `tests/golden/owner_lanes.py` に置き換えています（3 つのスクリプトで共有）。そのファイルは、
   Python 版のデータから、持ち主を「セルの id の `$flatten\<inst>.` → FSM・メモリ・`$auto$` の FF の名前の階層 → 接頭辞の無い素の名前はトップ →
   つながり先の多数決 → トップ」で独立に求め、レーンを Rust 版と同じ規則で決め直します（Rust の出力は読み込みません）。
   理由：名前から持ち主が分からないセルを、Python 版のように後段の FF のレーンに置くと、`u_ctrl` だけを選んだ図に `u_dp` の帯が出るため。
   手元の例では axis_proc だけが変わります（ほかの例の期待値は 1 バイトも変わりません）。

4. 手で直した期待値：ラッチ（`$dlatch`）は Rust 版では FF ではないので、`tests/golden/c3.nodes.txt` の `$auto$proc_dlatch…` の行は
   Python 版の出力ではなく、仕様書に合わせて手で直してあります（`comb`・領域 1・深さ 1・段数なし・⟲ なし・レーン `top`。
   行は `…proc_dlatch$24<TAB>comb<TAB>…<TAB>1<TAB>1<TAB>-<TAB>-<TAB>top`）。`make_nodes_golden.py` で c3 を作り直すと
   Python 版の値（FF の行）に戻ってしまうので、作り直したあとにこの行を直してください。`c3.layout.txt` は Python 版の出力のままで、
   試験（`case_c3_differs_from_python_only_around_the_latch`）がラッチまわりだけの差を許しています。
5. `tests/fixtures/*.netlist.json` は `yosys` が書いたものなので、RTL を変えたら `rtl2sch` で作り直してください。
