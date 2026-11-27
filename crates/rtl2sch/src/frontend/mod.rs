//! RTL を読んで `Netlist` を作る側。Yosys 以外（slang など）に差し替えられるよう trait にしてある。

use std::path::PathBuf;

use crate::Error;
use crate::netlist::{DesignInfo, Netlist};

pub mod yosys;

/// 名前の中の `$func$<パス>:<行>$<番号>` の `<パス>` を、ファイル名だけにする（フォルダを取る。`/` と `\` の両方）。
///
/// Yosys は関数の中の局所変数に `関数名$func$<ソースのパス>:<行>$<番号>.$result` という名前を付ける。パスは呼び出しの引数
/// （絶対パスのことがある）で決まるので、そのまま図・設計書に出すと、置き場所で成果物が変わり、利用者のフォルダの名前が入る。
/// ネットリストを作るとき（`Netlist` の名前を決める所）で、ノード名・ネット名に使う。
pub fn tidy_name(name: &str) -> String {
    const MARK: &str = "$func$";
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(at) = rest.find(MARK) {
        let (head, tail) = rest.split_at(at + MARK.len());
        out.push_str(head);
        // パスの終わりは、行番号の前の `:`（`E:/` のドライブ名の `:` は後ろが `/` か `\` なので、数字で見分ける）
        let b = tail.as_bytes();
        match (0..b.len().saturating_sub(1)).find(|&i| b[i] == b':' && b[i + 1].is_ascii_digit()) {
            Some(c) => {
                let path = &tail[..c];
                out.push_str(path.rsplit(['/', '\\']).next().unwrap_or(path));
                rest = &tail[c..];
            }
            None => {
                rest = tail;
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// RTL を読んでネットリストにするもの。
pub trait Frontend {
    /// RTL のファイル群と top のモジュール名から、解析に渡すネットリストを作る。
    fn netlist(&self, files: &[PathBuf], top: &str) -> Result<Netlist, Error>;

    /// `netlist` に、flatten 前の設計の情報（ポート・パラメータ・インスタンスの接続先）を添えたもの。
    /// 既定は情報なし（`DesignInfo::default()`）。Yosys のフロントエンドは持たせる。
    fn netlist_with_design(
        &self,
        files: &[PathBuf],
        top: &str,
    ) -> Result<(Netlist, DesignInfo), Error> {
        Ok((self.netlist(files, top)?, DesignInfo::default()))
    }
}
