//! ルール（`rules.toml`）。章の順と有無・レーンの並び・ネットラベルのしきい値・ポートの束ね方を決める。
//!
//! 既定値は Python 版の `DEFAULT_RULES` と同じ。読み方は Python 版と違い、知らない節・知らない鍵・知らない章の名前を
//! エラーにせず `Rules::unknown` に溜める（設計書の「警告と情報」に出る。打ち間違いに気づけるように）。
//! 型が違う（`fanout_label = "a"` など）ときは `RulesError`。

use rtl2sch::{LabelMode, NameMode};
use thiserror::Error;

/// 章。`document.chapters` に書く名前と対応する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Chapter {
    /// 設計意図（全体、人が記入）
    IntentOverall,
    /// インタフェース（ポートの束とパラメータ）
    Interface,
    /// 機能単位の全体図と機能の一覧
    Overview,
    /// 機能ごとの章
    Functions,
    /// 入力 → 出力のレイテンシ表
    Latency,
    /// 状態遷移図と遷移表
    Fsm,
    /// 機能をまたぐ制御の一覧
    Control,
    /// 警告と情報
    Warnings,
}

impl Chapter {
    /// 既定の並び。
    pub const ALL: [Chapter; 8] = [
        Chapter::IntentOverall,
        Chapter::Interface,
        Chapter::Overview,
        Chapter::Functions,
        Chapter::Latency,
        Chapter::Fsm,
        Chapter::Control,
        Chapter::Warnings,
    ];

    /// `rules.toml` に書く名前。
    pub fn key(self) -> &'static str {
        match self {
            Chapter::IntentOverall => "intent_overall",
            Chapter::Interface => "interface",
            Chapter::Overview => "overview",
            Chapter::Functions => "functions",
            Chapter::Latency => "latency",
            Chapter::Fsm => "fsm",
            Chapter::Control => "control",
            Chapter::Warnings => "warnings",
        }
    }

    /// 目次に書く名前。
    pub fn title(self) -> &'static str {
        match self {
            Chapter::IntentOverall => "設計意図（全体）",
            Chapter::Interface => "インタフェース",
            Chapter::Overview => "全体図",
            Chapter::Functions => "機能ごとの詳細",
            Chapter::Latency => "レイテンシ",
            Chapter::Fsm => "状態遷移",
            Chapter::Control => "機能をまたぐ制御",
            Chapter::Warnings => "警告と情報",
        }
    }

    /// 名前から。
    pub fn from_key(s: &str) -> Option<Chapter> {
        Chapter::ALL.into_iter().find(|c| c.key() == s)
    }
}

/// `[lanes]`
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LaneRules {
    /// 機能（レーン）の並び。空なら既定（FSM を含む機能は下、ほかは FF の最終段が早い順）。
    /// 書いた機能が先、書いていない機能は既定の順で後ろに付く。
    pub order: Vec<String>,
}

/// `[schematic]`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchematicRules {
    /// ネットラベル（旗）にする接続
    pub labels: LabelMode,
    /// 受け側がこの数以上：機能をまたぐ・迂回する接続を旗にする
    pub fanout_label: usize,
    /// 受け側がこの数以上：大域信号として全部旗にする
    pub fanout_global: usize,
    /// 後ろ向き・迂回配線でこの列数を超えるものは旗にする
    pub long_span: usize,
    /// 名前の出し方。`Short`（既定）は図の範囲からの相対の短い名前で、機能ごとの章の表の名前も、その章の図と同じにする。
    /// `Full` なら、図も表も階層つきの全部の名前
    pub names: NameMode,
}

impl Default for SchematicRules {
    fn default() -> Self {
        let d = rtl2sch::DrawSettings::default();
        SchematicRules {
            labels: d.labels,
            fanout_label: d.fanout_label,
            fanout_global: d.fanout_global,
            long_span: d.long_span,
            names: d.names,
        }
    }
}

impl SchematicRules {
    /// `rtl2sch` の描き方の設定にする。`..Default::default()` は、`DrawSettings` に欄が増えても壊れないようにするため
    /// （いまは全部の欄を書いているので clippy は「効かない」と言う）。
    #[allow(clippy::needless_update)]
    pub fn draw_settings(&self) -> rtl2sch::DrawSettings {
        rtl2sch::DrawSettings {
            labels: self.labels,
            fanout_label: self.fanout_label,
            fanout_global: self.fanout_global,
            long_span: self.long_span,
            names: self.names,
            ..Default::default()
        }
    }
}

/// `[interface]`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InterfaceRules {
    /// 同じ接頭辞（最初の `_` まで）を持つポートを 1 つの束にまとめる
    pub bundle_by_prefix: bool,
    /// 束にする最小のポート数
    pub min_bundle: usize,
}

impl Default for InterfaceRules {
    fn default() -> Self {
        InterfaceRules { bundle_by_prefix: true, min_bundle: 2 }
    }
}

/// `[document]`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentRules {
    /// 章の順。ここに無い章は出さない
    pub chapters: Vec<Chapter>,
    /// 未記入の意図欄を警告に出す
    pub warn_missing_intent: bool,
}

impl Default for DocumentRules {
    fn default() -> Self {
        DocumentRules { chapters: Chapter::ALL.to_vec(), warn_missing_intent: true }
    }
}

/// ルール全体。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rules {
    /// `[lanes]`
    pub lanes: LaneRules,
    /// `[schematic]`
    pub schematic: SchematicRules,
    /// `[interface]`
    pub interface: InterfaceRules,
    /// `[document]`
    pub document: DocumentRules,
    /// 知らない節・鍵・章の名前など、読んだときに気づいたこと（設計書の「警告と情報」に出る）。`from_toml` が入れる
    pub unknown: Vec<String>,
}

/// ルールを読めなかった。
#[derive(Debug, Error)]
pub enum RulesError {
    /// TOML として読めない。
    #[error("rules.toml を TOML として読めない: {0}")]
    Syntax(String),
    /// 値の型・値が違う。
    #[error("rules.toml の {key} が正しくない: {reason}")]
    Value {
        /// `節.鍵`
        key: String,
        /// 理由
        reason: String,
    },
}

fn bad(key: &str, reason: impl Into<String>) -> RulesError {
    RulesError::Value { key: key.to_string(), reason: reason.into() }
}

fn as_bool(key: &str, v: &toml::Value) -> Result<bool, RulesError> {
    v.as_bool().ok_or_else(|| bad(key, "true か false で書いてください"))
}

fn as_count(key: &str, v: &toml::Value) -> Result<usize, RulesError> {
    v.as_integer()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| bad(key, "0 以上の整数で書いてください"))
}

fn as_strings(key: &str, v: &toml::Value) -> Result<Vec<String>, RulesError> {
    let arr = v.as_array().ok_or_else(|| bad(key, "文字列の配列で書いてください"))?;
    arr.iter()
        .map(|x| {
            x.as_str().map(str::to_string).ok_or_else(|| bad(key, "文字列の配列で書いてください"))
        })
        .collect()
}

impl Rules {
    /// `rules.toml` の文字列から。書かれていない鍵は既定値。知らないものは `unknown` に溜める。
    pub fn from_toml(text: &str) -> Result<Rules, RulesError> {
        let table: toml::Table =
            text.parse().map_err(|e: toml::de::Error| RulesError::Syntax(e.to_string()))?;
        let mut rules = Rules::default();
        for (sec, val) in &table {
            let Some(kv) = val.as_table() else {
                if matches!(sec.as_str(), "lanes" | "schematic" | "interface" | "document") {
                    return Err(bad(sec, "節（[表]）で書いてください"));
                }
                rules.unknown.push(format!("rules.toml に知らない鍵 {sec} がある（無視した）"));
                continue;
            };
            match sec.as_str() {
                "lanes" => {
                    for (k, v) in kv {
                        match k.as_str() {
                            "order" => rules.lanes.order = as_strings("lanes.order", v)?,
                            _ => rules.unknown_key(sec, k),
                        }
                    }
                }
                "schematic" => {
                    for (k, v) in kv {
                        match k.as_str() {
                            "labels" => {
                                let s = v.as_str().ok_or_else(|| {
                                    bad(
                                        "schematic.labels",
                                        "auto・all・none のどれかの文字列で書いてください",
                                    )
                                })?;
                                rules.schematic.labels = LabelMode::parse(s)
                                    .ok_or_else(|| bad("schematic.labels", format!("{s:?} は使えない。auto・all・none のどれかにしてください")))?;
                            }
                            "fanout_label" => {
                                rules.schematic.fanout_label =
                                    as_count("schematic.fanout_label", v)?
                            }
                            "fanout_global" => {
                                rules.schematic.fanout_global =
                                    as_count("schematic.fanout_global", v)?
                            }
                            "long_span" => {
                                rules.schematic.long_span = as_count("schematic.long_span", v)?
                            }
                            "names" => {
                                let s = v.as_str().ok_or_else(|| {
                                    bad("schematic.names", "short か full の文字列で書いてください")
                                })?;
                                rules.schematic.names = NameMode::parse(s).ok_or_else(|| {
                                    bad(
                                        "schematic.names",
                                        format!("{s:?} は使えない。short か full にしてください"),
                                    )
                                })?;
                            }
                            _ => rules.unknown_key(sec, k),
                        }
                    }
                }
                "interface" => {
                    for (k, v) in kv {
                        match k.as_str() {
                            "bundle_by_prefix" => {
                                rules.interface.bundle_by_prefix =
                                    as_bool("interface.bundle_by_prefix", v)?
                            }
                            "min_bundle" => {
                                rules.interface.min_bundle = as_count("interface.min_bundle", v)?
                            }
                            _ => rules.unknown_key(sec, k),
                        }
                    }
                }
                "document" => {
                    for (k, v) in kv {
                        match k.as_str() {
                            "chapters" => {
                                let names = as_strings("document.chapters", v)?;
                                let mut chapters: Vec<Chapter> = Vec::new();
                                for n in names {
                                    match Chapter::from_key(&n) {
                                        Some(c) if chapters.contains(&c) => rules
                                            .unknown
                                            .push(format!("document.chapters に章 {n} が重ねて書いてある（2 つ目は無視した）")),
                                        Some(c) => chapters.push(c),
                                        None => rules
                                            .unknown
                                            .push(format!("document.chapters に知らない章 {n} がある（無視した。使える章: {}）", chapter_keys())),
                                    }
                                }
                                rules.document.chapters = chapters;
                            }
                            "warn_missing_intent" => {
                                rules.document.warn_missing_intent =
                                    as_bool("document.warn_missing_intent", v)?
                            }
                            _ => rules.unknown_key(sec, k),
                        }
                    }
                }
                _ => rules
                    .unknown
                    .push(format!("rules.toml に知らない節 [{sec}] がある（無視した）")),
            }
        }
        Ok(rules)
    }

    fn unknown_key(&mut self, sec: &str, key: &str) {
        self.unknown.push(format!("rules.toml の [{sec}] に知らない鍵 {key} がある（無視した）"));
    }
}

fn chapter_keys() -> String {
    Chapter::ALL.iter().map(|c| c.key()).collect::<Vec<_>>().join(", ")
}

/// ルールの雛形（説明のコメント付き）。設定の行はコメントにしてあり、そのまま使うと既定値と同じ。
/// 変えたい行のコメントを外して直す。
pub fn rules_template() -> String {
    "\
# 設計書のルールファイル
# チームの「図とドキュメントの標準」をここに書く。コードを変えずに、ここだけで調整する。
# 設定の行は、既定値をコメントにして書いてある。変えたい行だけコメントを外して直す
# （書かなかった鍵は、道具の既定値に従う。道具が新しくなって既定値が変わっても、書いていない鍵は追従する）。

[lanes]
# 機能（レーン）の並び。空なら「FSM を含む機能は下、それ以外は FF の最終段が早い順」
# （= データが流れる順に上から並ぶ）。ここに書いた機能が先、書いていない機能は既定の順で後ろに付く。
# 機能は (* func = \"...\" *) 属性 → なければインスタンス名 → なければ top で決まる。
# 全体の回路図・全体図・章の順の全部に効く。
# order = []

[schematic]
# ネットラベル: auto / all / none
# labels = \"auto\"
# 受け側がこの数以上: 機能をまたぐ・迂回する接続をネットラベルにする
# fanout_label = 4
# 受け側がこの数以上: 大域信号（rst_n など）として全部ネットラベルにする
# fanout_global = 8
# 後ろ向き・迂回配線でこの列数を超えるものはネットラベルにする
# long_span = 4
# 名前の出し方: short / full。short は、図の範囲からの相対の短い名前（機能ごとの章の図と、その章の表の名前が同じになる）。
# full は、図も表も階層つきの全部の名前
# names = \"short\"

[interface]
# 同じ接頭辞（最初の \"_\" まで）を持つポートを 1 つの束にまとめる
# bundle_by_prefix = true
# 束にする最小のポート数
# min_bundle = 2

[document]
# 章の順番。不要な章は消す。
# intent_overall : 設計意図（全体、人が記入）
# interface      : インタフェース（ポートの束とパラメータ）
# overview       : 機能単位の全体図と機能の一覧
# functions      : 機能ごとの章（意図・回路図・FF表・機能間の入出力）
# latency        : 入力→出力のレイテンシ表
# fsm            : 状態遷移図と遷移表
# control        : 機能をまたぐ制御の一覧
# warnings       : 警告と情報
# chapters = [\"intent_overall\", \"interface\", \"overview\", \"functions\",
#             \"latency\", \"fsm\", \"control\", \"warnings\"]
# 未記入の意図欄を警告に出す
# warn_missing_intent = true
"
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_is_the_default() {
        let r = Rules::from_toml(&rules_template()).unwrap();
        assert_eq!(r, Rules::default());
    }
}
