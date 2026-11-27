//! `package` のファイルが名前順で後ろになる入力を、順を直して読めること。Yosys が無ければ飛ばす。

use std::path::{Path, PathBuf};

use rtl2sch::frontend::yosys::packages_first;
use rtl2sch::{Frontend, YosysFrontend};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pkg_order")
}

fn have_yosys() -> bool {
    if rtl2sch::frontend::yosys::locate(None).is_none() {
        eprintln!("skipping: yosys not found");
        return false;
    }
    true
}

fn by_name() -> Vec<PathBuf> {
    // 名前順：a_use（2 つのパッケージを import する側）、y_pkg、z_pkg
    ["a_use.sv", "y_pkg.sv", "z_pkg.sv"].iter().map(|n| dir().join(n)).collect()
}

#[test]
fn packages_come_first_in_their_original_order() {
    let o = packages_first(&by_name(), None);
    let names: Vec<_> =
        o.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["y_pkg.sv", "z_pkg.sv", "a_use.sv"]);
}

#[test]
fn name_ordered_input_with_late_packages_goes_through_yosys() {
    if !have_yosys() {
        return;
    }
    let nl =
        YosysFrontend::default().netlist(&by_name(), "a_use").expect("パッケージを先に読めば通る");
    let q = nl.nodes.iter().find(|n| n.name == "q").expect("FF q");
    // WIDTH = 8
    assert_eq!(q.outs[0].bits.len(), 8);
}

#[test]
fn work_dir_with_relative_paths_is_also_reordered() {
    if !have_yosys() {
        return;
    }
    let fe = YosysFrontend { work_dir: Some(dir()), ..Default::default() };
    let files: Vec<PathBuf> =
        ["a_use.sv", "y_pkg.sv", "z_pkg.sv"].iter().map(PathBuf::from).collect();
    fe.netlist(&files, "a_use").expect("相対パスでも順を直せる");
}

fn define_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pkg_order_define")
}

fn define_files() -> Vec<PathBuf> {
    // `define だけのファイルが先頭。パッケージはそのマクロを使うので、この順でないと読めない
    ["a_defs.sv", "p_pkg.sv", "top.sv"].iter().map(|n| define_dir().join(n)).collect()
}

#[test]
fn define_file_before_the_package_keeps_its_place() {
    assert_eq!(packages_first(&define_files(), None), define_files());
}

#[test]
fn define_file_before_the_package_goes_through_yosys() {
    if !have_yosys() {
        return;
    }
    let nl = YosysFrontend::default().netlist(&define_files(), "top").expect("元の順のまま通る");
    let o =
        nl.nodes.iter().find(|n| n.outs.iter().any(|p| p.bits.len() == 8)).expect("8 ビットの FF");
    assert_eq!(o.outs[0].bits.len(), 8);
}

#[test]
fn package_after_its_user_moves_only_that_far() {
    let d = dir();
    // a_use.sv（y・z を使う）, y_pkg.sv, z_pkg.sv → y・z が a_use の直前に動く
    let files: Vec<PathBuf> = [d.join("a_use.sv"), d.join("y_pkg.sv"), d.join("z_pkg.sv")].to_vec();
    let o = packages_first(&files, None);
    assert_eq!(o, [d.join("y_pkg.sv"), d.join("z_pkg.sv"), d.join("a_use.sv")]);
}
