//! The screen's SVG: the same picture as the written-out one, with where each
//! part was written, which module an instance is, and — for a state machine — what
//! a recording showed it doing.

use rtlscope_analyse::fsm::{self, Recorded};
use rtlscope_graph::{StateOptions, SvgOptions};
use rtlscope_ir::Design;
use rtlscope_sv::ParseOptions;

fn elaborate(fixture: &str, top: Option<&str>) -> Design {
    let path = rtlscope_fixtures::path(fixture);
    let (uir, _) = rtlscope_sv::lower_files(&[path], &ParseOptions::default());
    let (design, _) = rtlscope_elab::elaborate(&uir, top);
    design.expect("elaboration produced a design")
}

#[test]
fn an_instance_box_says_where_it_was_written_and_which_module_it_is() {
    let design = elaborate("hier.sv", Some("hier_top"));
    let geom = rtlscope_graph::diagram(&design, design.top);
    let svg = rtlscope_graph::render_linked(&geom, &design, &SvgOptions::default());
    assert!(svg.contains(r#"data-module="hier_alu""#), "{svg}");
    assert!(svg.contains("hier.sv:"), "a data-loc names the file: {svg}");
    // The written-out SVG is untouched.
    let plain = rtlscope_graph::render(&geom, &design.files, &SvgOptions::default());
    assert!(!plain.contains("data-"), "{plain}");
}

#[test]
fn a_recording_counts_the_moves_dashes_the_ones_never_made_and_rings_the_cursor() {
    let design = elaborate("fsm.sv", None);
    let machine = fsm::find(&design).into_iter().next().expect("fsm.sv has a state machine");
    let geom = rtlscope_graph::state_diagram(&machine);
    let first = &machine.states[0].name;
    let second = &machine.states[1].name;
    let recorded = Recorded {
        taken: vec![(first.clone(), second.clone(), 3)],
        entered: vec![first.clone(), second.clone()],
        unnamed: 0,
    };
    let svg = rtlscope_graph::render_states_with(
        &geom,
        &design.files,
        &StateOptions { links: true, recorded: Some(&recorded), at: Some(second) },
    );
    assert!(svg.contains("×3"), "{svg}");
    if machine.transitions.len() > 1 {
        assert!(svg.contains(r#"stroke-dasharray="4 3""#), "a move never made is dashed: {svg}");
    }
    if machine.states.len() > 2 {
        assert!(svg.contains(r#"opacity="0.45""#), "a state never entered is faint: {svg}");
    }
    assert!(svg.contains(&format!(r#"data-state="{second}""#)), "{svg}");
    assert!(svg.contains(r##"stroke="#d97706""##), "the cursor's state is ringed: {svg}");
}

/// `<g …>` の開きタグのうち、`data-inst` を持つものの値（箱の順）
fn inst_values(svg: &str) -> Vec<String> {
    svg.lines()
        .filter(|l| l.starts_with("<g "))
        .filter_map(|l| l.split(r#"data-inst=""#).nth(1))
        .map(|rest| rest.split('"').next().unwrap_or("").to_string())
        .collect()
}

#[test]
fn an_instance_box_names_its_instance_and_a_process_box_says_it_is_logic_written_here() {
    let design = elaborate("hier.sv", Some("hier_top"));
    let geom = rtlscope_graph::diagram(&design, design.top);
    let svg = rtlscope_graph::render_linked(&geom, &design, &SvgOptions::default());
    let mut names = inst_values(&svg);
    names.sort();
    assert_eq!(names, vec!["u_alu", "u_ctrl", "u_rf"], "{svg}");
    // data-loc・data-module はそのまま、data-inst は同じ <g> に付く
    let alu = svg.lines().find(|l| l.contains(r#"data-inst="u_alu""#)).expect("u_alu の箱");
    assert!(alu.contains(r#"data-module="hier_alu""#) && alu.contains("data-loc="), "{alu}");
    // hier_top にはプロセスが無い（assign だけ）ので、assign の箱があれば data-proc、無ければ無い。
    // 入出力ポートの箱には data-inst も data-proc も付かない
    let ports = svg.lines().filter(|l| l.starts_with("<g ") && !l.contains("data-inst")).count();
    assert!(ports > 0);
    // 保存用の SVG は変わらない
    let plain = rtlscope_graph::render(&geom, &design.files, &SvgOptions::default());
    assert!(!plain.contains("data-"), "{plain}");
}

#[test]
fn a_folded_box_lists_every_member_and_a_process_box_has_data_proc() {
    let design = elaborate("rows.sv", Some("rows"));
    let geom = rtlscope_graph::diagram(&design, design.top);
    let svg = rtlscope_graph::render_linked(&geom, &design, &SvgOptions::default());
    let values = inst_values(&svg);
    // 番号付きの並び 4 つ（u_lane_0..3）と generate の u_reg（g_pipe[i].u_reg）が、それぞれ 1 つの箱
    let lanes = values
        .iter()
        .find(|v| v.contains("u_lane_0"))
        .unwrap_or_else(|| panic!("{values:?}\n{svg}"));
    assert_eq!(
        lanes.split(' ').collect::<Vec<_>>(),
        vec!["u_lane_0", "u_lane_1", "u_lane_2", "u_lane_3"]
    );
    let pipe =
        values.iter().find(|v| v.contains("g_pipe")).unwrap_or_else(|| panic!("{values:?}\n{svg}"));
    assert_eq!(pipe.split(' ').count(), 4, "{pipe}");
    for name in values.iter().flat_map(|v| v.split(' ')) {
        assert!(!name.is_empty() && !name.chars().any(char::is_whitespace));
    }
    // generate の always_ff を畳んだ箱は data-proc
    assert!(svg.lines().any(|l| l.starts_with("<g ") && l.contains(r#"data-proc="1""#)), "{svg}");
    // data-proc の箱は data-inst を持たない
    assert!(svg.lines().filter(|l| l.contains("data-proc")).all(|l| !l.contains("data-inst")));
}
