//! A window of a recorded dump, as a chart — and a chart from a run, written
//! back out as WaveDrom.

use rtlscope_wave::{Dump, Undefined, WaveValue};
use serde_json::{Value, json};

use crate::{Axis, Chart, Lane, Row, Val};

/// Pixels the window is drawn across, whatever its length in ticks.
pub const WIDTH_PX: f64 = 860.0;

/// One signal to draw.
#[derive(Debug, Clone, Default)]
pub struct Pick {
    /// The full dotted path in the dump.
    pub path: String,
    /// What to call it on the chart (the last part of the path if `None`).
    pub label: Option<String>,
    /// Names for values — an FSM's states, an enum's members — written instead
    /// of the number.
    pub names: Vec<(u64, String)>,
}

impl Pick {
    pub fn new(path: &str) -> Self {
        Pick { path: path.to_string(), ..Default::default() }
    }
}

fn val_of(value: &WaveValue, width: u32, names: &[(u64, String)]) -> Val {
    if let Some(undefined) = value.undefined() {
        return match undefined {
            Undefined::HighZ => Val::Z,
            Undefined::X | Undefined::PartlyHighZ => Val::X,
        };
    }
    if width == 1 {
        return if value.as_bool() == Some(true) { Val::High } else { Val::Low };
    }
    let text = match value.as_u64() {
        Some(v) => names
            .iter()
            .find(|(n, _)| *n == v)
            .map(|(_, s)| s.clone())
            .unwrap_or_else(|| format!("{v:x}")),
        None => {
            // 64 ビットより広いものは、2進の文字列を16進に直す
            let bits = value.bit_string();
            let pad = (4 - bits.len() % 4) % 4;
            let bits = format!("{}{bits}", "0".repeat(pad));
            bits.as_bytes()
                .chunks(4)
                .map(|c| {
                    format!(
                        "{:x}",
                        u8::from_str_radix(std::str::from_utf8(c).unwrap_or("0"), 2).unwrap_or(0)
                    )
                })
                .collect::<String>()
                .trim_start_matches('0')
                .to_string()
        }
    };
    Val::Data { text, color: 0 }
}

/// The signals picked, from tick `from` to tick `to`.
pub fn from_dump(dump: &mut Dump, picks: &[Pick], from: u64, to: u64) -> Result<Chart, String> {
    if to <= from {
        return Err("終わりの時刻が始まりより前".into());
    }
    let mut vars = Vec::new();
    for p in picks {
        vars.push(dump.find(&p.path).ok_or_else(|| format!("波形に {} が無い", p.path))?);
    }
    dump.load(&vars).map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    for (p, var) in picks.iter().zip(&vars) {
        let width = dump.width(*var).unwrap_or(1);
        let name = p
            .label
            .clone()
            .unwrap_or_else(|| p.path.rsplit('.').next().unwrap_or(&p.path).to_string());
        let mut lane = Lane { name, ..Default::default() };
        let mut at = from as f64;
        let mut held = dump
            .value_at(*var, from)
            .map_err(|e| e.to_string())?
            .map(|v| val_of(&v, width, &p.names))
            .unwrap_or(Val::X);
        for (t, v) in dump.changes(*var).map_err(|e| e.to_string())? {
            if t <= from {
                continue;
            }
            if t >= to {
                break;
            }
            let next = val_of(&v, width, &p.names);
            if next == held {
                continue;
            }
            lane.push(at, t as f64, held);
            at = t as f64;
            held = next;
        }
        lane.push(at, to as f64, held);
        rows.push(Row::Lane(lane));
    }
    let ns_per_unit = dump.ns_of_ticks(1_000_000).map(|ns| ns / 1_000_000.0);
    Ok(Chart {
        rows,
        start: from as f64,
        end: to as f64,
        axis: Axis::Time { ns_per_unit },
        unit_px: WIDTH_PX / (to - from) as f64,
        head: None,
        foot: None,
        arrows: Vec::new(),
    })
}

/// Rising edges of a lane that holds a bit: where it goes from low to high.
fn rising_edges(lane: &Lane) -> Vec<f64> {
    lane.runs
        .windows(2)
        .filter(|w| w[0].val == Val::Low && w[1].val == Val::High)
        .map(|w| w[1].from)
        .collect()
}

/// The chart as WaveDrom, one character per clock period.
///
/// The periods are the rising edges of `clock` when there is one (each lane
/// written as what it held just after the edge, which is what a register took),
/// and otherwise even steps as wide as the shortest run on the chart, so no
/// change is lost. At most `max` periods; the rest is cut and said so in the
/// foot.
pub fn to_wavedrom(chart: &Chart, clock: Option<&str>, max: usize) -> Value {
    let lanes: Vec<&Lane> = chart.lanes().collect();
    let clock_lane = clock.and_then(|c| lanes.iter().find(|l| l.name == c).copied());
    let mut times: Vec<f64> = match clock_lane {
        Some(l) => rising_edges(l),
        None => {
            let shortest = lanes
                .iter()
                .flat_map(|l| l.runs.iter().map(|r| r.to - r.from))
                .filter(|w| *w > 0.0)
                .fold(f64::INFINITY, f64::min);
            let step = if shortest.is_finite() {
                shortest.max((chart.end - chart.start) / max as f64)
            } else {
                chart.end - chart.start
            };
            let n = ((chart.end - chart.start) / step).ceil() as usize;
            (0..n).map(|i| chart.start + i as f64 * step).collect()
        }
    };
    let cut = times.len() > max;
    times.truncate(max);
    // 区間の中で値を見る時刻：エッジの直後（クロックがあれば）か、区間の真ん中
    let probe = |i: usize| match clock_lane {
        Some(_) => times[i] + 1e-6,
        None => {
            let next = times.get(i + 1).copied().unwrap_or(chart.end);
            (times[i] + next) / 2.0
        }
    };
    let mut signal = Vec::new();
    for lane in &lanes {
        if clock_lane.is_some_and(|c| std::ptr::eq(c, *lane)) {
            signal.push(json!({ "name": lane.name, "wave": format!("p{}", ".".repeat(times.len().saturating_sub(1))) }));
            continue;
        }
        let mut wave = String::new();
        let mut data = Vec::new();
        let mut last: Option<&Val> = None;
        for i in 0..times.len() {
            let v = lane.at(probe(i));
            let same = matches!((last, v), (Some(a), Some(b)) if a == b);
            if same {
                wave.push('.');
                continue;
            }
            wave.push(match v {
                Some(Val::Low) => '0',
                Some(Val::High) => '1',
                Some(Val::Z) => 'z',
                Some(Val::Data { text, .. }) => {
                    data.push(text.clone());
                    '='
                }
                Some(Val::Clock { .. }) => 'p',
                Some(Val::X) | None => 'x',
            });
            last = v;
        }
        let mut row = json!({ "name": lane.name, "wave": wave });
        if !data.is_empty() {
            row["data"] = json!(data);
        }
        signal.push(row);
    }
    let mut out = json!({ "signal": signal });
    if cut {
        out["foot"] = json!({ "text": format!("（{max} 周期で切った）") });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fsm_dump() -> Dump {
        Dump::open(&rtlscope_fixtures::wave("fsm.vcd")).unwrap()
    }

    #[test]
    fn a_window_of_a_run_becomes_runs() {
        let mut dump = fsm_dump();
        let names: Vec<String> = dump.vars().map(|(n, _)| n.to_string()).collect();
        let clk = names.iter().find(|n| n.ends_with(".clk")).expect("a clock in fsm.vcd").clone();
        let end = dump.max_time();
        let chart = from_dump(&mut dump, &[Pick::new(&clk)], 0, end).unwrap();
        let lane = chart.lanes().next().unwrap();
        assert!(lane.runs.len() > 2, "a clock toggles: {:?}", lane.runs);
        assert!(lane.runs.windows(2).all(|w| w[0].to == w[1].from), "runs are contiguous");
        assert_eq!(lane.runs.first().unwrap().from, 0.0);
        assert_eq!(lane.runs.last().unwrap().to, end as f64);
        assert!(matches!(chart.axis, Axis::Time { .. }));
    }

    #[test]
    fn named_values_are_written_by_name_and_a_run_goes_back_out_as_wavedrom() {
        let mut dump = fsm_dump();
        let names: Vec<String> = dump.vars().map(|(n, _)| n.to_string()).collect();
        let clk = names.iter().find(|n| n.ends_with(".clk")).unwrap().clone();
        let state = names
            .iter()
            .find(|n| n.ends_with(".state"))
            .expect("a state register in fsm.vcd")
            .clone();
        let end = dump.max_time();
        let picks = [
            Pick::new(&clk),
            Pick {
                path: state.clone(),
                label: Some("state".into()),
                names: vec![(0, "IDLE".into())],
            },
        ];
        let chart = from_dump(&mut dump, &picks, 0, end).unwrap();
        let st = chart.lanes().nth(1).unwrap();
        assert!(
            st.runs.iter().any(|r| r.val == Val::Data { text: "IDLE".into(), color: 0 }),
            "{:?}",
            st.runs
        );
        let wd = to_wavedrom(&chart, Some("clk"), 16);
        let rows = wd["signal"].as_array().unwrap();
        assert!(rows[0]["wave"].as_str().unwrap().starts_with('p'));
        let w = rows[1]["wave"].as_str().unwrap();
        assert_eq!(
            w.chars().count(),
            rows[0]["wave"].as_str().unwrap().chars().count(),
            "one character per period on every lane"
        );
        // 書き出したものは、読み戻せる
        let (back, warnings) = crate::wavedrom::parse(&wd.to_string()).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(back.lanes().count(), 2);
    }

    #[test]
    fn a_backwards_window_is_refused() {
        let mut dump = fsm_dump();
        assert!(from_dump(&mut dump, &[], 10, 5).is_err());
    }
}
