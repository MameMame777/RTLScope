//! Yosys の `write_json` の型。使う欄だけ読む。
//!
//! 表（modules・ports・cells・netnames・connections）は `IndexMap` で受けて、JSON の並びを保つ。
//! 並びは名前の候補の同点やノードを回る順に効くので、`HashMap` にしない。

use indexmap::IndexMap;
use serde::de::{self, Deserializer, Visitor};
use serde::Deserialize;

use crate::netlist::Bit;

#[derive(Debug, Deserialize)]
pub struct YosysJson {
    #[serde(default)]
    pub modules: IndexMap<String, YModule>,
}

#[derive(Debug, Default, Deserialize)]
pub struct YModule {
    #[serde(default)]
    pub ports: IndexMap<String, YPort>,
    #[serde(default)]
    pub cells: IndexMap<String, YCell>,
    #[serde(default)]
    pub netnames: IndexMap<String, YNet>,
    /// モジュールのパラメータの既定値（flatten 前の JSON にある。設計書のパラメータの表に使う）
    #[serde(default)]
    pub parameter_default_values: IndexMap<String, Param>,
}

#[derive(Debug, Deserialize)]
pub struct YPort {
    #[serde(default)]
    pub direction: String,
    #[serde(default)]
    pub bits: Vec<Bit>,
}

#[derive(Debug, Deserialize)]
pub struct YCell {
    #[serde(rename = "type")]
    pub ty: String,
    #[serde(default)]
    pub parameters: IndexMap<String, Param>,
    #[serde(default)]
    pub port_directions: IndexMap<String, String>,
    #[serde(default)]
    pub connections: IndexMap<String, Vec<Bit>>,
    #[serde(default)]
    pub attributes: IndexMap<String, Param>,
}

#[derive(Debug, Deserialize)]
pub struct YNet {
    #[serde(default)]
    pub hide_name: i64,
    #[serde(default)]
    pub bits: Vec<Bit>,
    #[serde(default)]
    pub attributes: IndexMap<String, Param>,
}

/// パラメータ・属性の値。文字列（2 進の並びを含む）か整数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Param {
    Int(i64),
    Str(String),
}

impl Param {
    /// 2 進の文字列も整数も数として読む。読めなければ 0（Python 版の `pint`）。
    pub fn as_int(&self) -> i64 {
        match self {
            Param::Int(n) => *n,
            Param::Str(s) => i64::from_str_radix(s, 2).unwrap_or(0),
        }
    }

    /// 文字列として読む。整数は 2 進に直す。
    pub fn text(&self) -> String {
        match self {
            Param::Int(n) => format!("{n:b}"),
            Param::Str(s) => s.clone(),
        }
    }

    /// 属性（func など）を表す文字列。整数はそのまま 10 進。
    pub fn attr_text(&self) -> String {
        match self {
            Param::Int(n) => n.to_string(),
            Param::Str(s) => s.clone(),
        }
    }
}

impl<'de> Deserialize<'de> for Param {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Param;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a string or an integer")
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Param, E> {
                Ok(Param::Int(v))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Param, E> {
                Ok(Param::Int(i64::try_from(v).unwrap_or(i64::MAX)))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Param, E> {
                Ok(Param::Str(v.to_string()))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Param, E> {
                Ok(Param::Int(v as i64))
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Param, E> {
                Ok(Param::Int(i64::from(v)))
            }
        }
        d.deserialize_any(V)
    }
}

impl<'de> Deserialize<'de> for Bit {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Bit;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a net number or one of \"0\" \"1\" \"x\" \"z\"")
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Bit, E> {
                Ok(Bit::Net(v))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Bit, E> {
                u64::try_from(v)
                    .map(Bit::Net)
                    .map_err(|_| E::custom("negative net number"))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Bit, E> {
                Ok(match v {
                    "0" => Bit::Zero,
                    "1" => Bit::One,
                    "z" => Bit::Z,
                    // `x` と、Yosys が他に出しうる未定義値（`-` など）
                    _ => Bit::X,
                })
            }
        }
        d.deserialize_any(V)
    }
}
