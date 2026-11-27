# sv-parser-parser（手元に置いた写し）

- 元：crates.io の `sv-parser-parser` 0.13.5（上流は https://github.com/dalance/sv-parser の `sv-parser-parser`。0.13.5 が最新版で、上げる先は無い）。
- 上流との違いは、`src/lib.rs` の途中結果の表の大きさ 1 行だけ：`nom_packrat::storage!(AnyNode, bool, 1024)` → `300000`。
  ほかのファイルは上流の 0.13.5 と 1 バイトも違わない（`.gitattributes` で改行の書き換えも止めている）。
  `Cargo.toml` は公開されたもの。`.cargo-ok`・`.cargo_vcs_info.json`・`Cargo.lock`・`Cargo.toml.orig` は写していない。

## なぜ

表（packrat）があふれて古い順に捨てられると、正しい式が構文エラーになる。表の鍵は「規則・位置・指示子の中か」だけだが、
左再帰の守りの状態も結果に効くので、捨てたあとの引き直しで結果が変わる。
再現は `crates/rtlscope-sv/tests/data/packrat_cache_comparisons.sv`（試験は `crates/rtlscope-sv/tests/packrat_cache.rs`）。
myGPU の `gpu_draw.sv` も、1024 件では読めなかった。

## 300,000 件にした根拠

手元の SystemVerilog 96 ファイル（myGPU の rtl 全部・ワークスペースの `tests/fixtures/`・各クレートの試験の入力）を、
表を無制限にして 1 ファイルずつ読み、そのあいだに表へ入る件数の最大を測った（`release` ビルド。測るための一時の差し替えで、このフォルダには入っていない）。

| 見たもの | 値 |
|---|---|
| 1 ファイルで表に入った最大の件数 | 74,890（`raster.sv`、17 KB）。73,121（`axi4_demo.sv`、22 KB）が次 |
| 1 バイトあたりの件数の最大 | 約 4.9（`gpu_regs_pkg.sv`、50,495 件 / 10 KB） |
| 1024 件のときに読めなかったもの | `gpu_draw.sv`・`packrat_cache_comparisons.sv`（無制限なら、どちらも読める） |

最大の 74,890 の約 4 倍の 300,000 件にした。1 件は約 2.4 KB を使う（値の `AnyNode` が大きい）ので、
表を大きくすると、読んだあとにメモリが残る（表は `clear()` でも容量を返さず、`thread_local` なので読む側のスレッドごとに 1 つ）。

| 表の大きさ | 最大のファイルの読み込み（22 KB） | 増えたメモリ（最大のファイル） | 96 ファイルを同じスレッドで続けて読んだあとの増え方 |
|---|---|---|---|
| 1024（上流） | 76 ms | 約 15 MB | 約 17 MB |
| 300,000 | 146 ms | 約 311 MB | 約 677 MB |
| 1,000,000 | 163 ms | 約 372 MB | 約 2.3 GB |
| 無制限 | 178 ms | 約 176 MB | 約 190 MB |

ファイルを読むスレッドは、読み終わると終わる（`crates/rtlscope-sv/src/lower/files.rs`。同時に最大 8 本）ので、表のメモリは読み終われば返る。
読んでいるあいだは、最大で「8 本 × 表 1 つぶん」まで増えうる。

1,000,000 は余裕が 13 倍あるが、続けて読むと 2.3 GB まで膨らむので避けた。無制限は小さく済むが、巨大なファイルで上限なく増える（1 バイトあたり約 10 KB）。
300,000 は、約 60 KB（1 バイトあたり約 4.9 件で計算）までのファイルを正しく読む。これより大きいファイルは、今までどおり構文エラーになりうる。

## 外す条件

上流が表の大きさ（または捨て方）を直した版を出したら、ルートの `Cargo.toml` の `[patch.crates-io]` と `exclude = ["vendor"]` と、
このフォルダを消す。`crates/rtlscope-sv/tests/packrat_cache.rs` は、そのまま通るはず。

## ライセンス

上流と同じ MIT OR Apache-2.0。文面は `LICENSE-MIT`・`LICENSE-APACHE`（上流のリポジトリの同名のファイルの写し）。
