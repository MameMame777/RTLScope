"""FSM の解読と状態遷移図（dot）の期待値を、移植元の Python 版（rtl2blk/rtl2sch.py）から作る。

使い方:  python -I make_fsm_golden.py <rtl2blk のフォルダ> <netlist.json> <netlist.json.pre> <top> > out.fsm.txt
Rust 版の出力は使わない。build_nodes が作った $fsm のノード（fsm_node）の中身と、fsm_dot の文字列をそのまま出す。
Python 版の出力を直さずに使う（Rust 版との違いを合わせる前処理は無い）。

出力（1 行ずつ。dot は `dot` の行から `enddot` の行の前まで、Python が返した文字列そのまま）:
  fsm  <ノード id>  <名前>
  state  <添字>  <状態名>  <符号>
  reset  <添字>
  input  <k>  <名前>              （CTRL_IN のビット k。ピンのラベルと同じ）
  inlabel  <ピン名>  <ラベル>      （n.ins の FSM の入力ピン。I<k> と ARST）
  output  <pin>  <名前>           （CTRL_OUT のビット。n.out_labels）
  trans  <元>  <条件の文字列>  <先>  <出力の文字列>   （Yosys の表のまま。右がビット 0）
  dot
  ...
  enddot
"""
import json
import sys

rtl2blk, main_path, pre_path, top = sys.argv[1:5]
sys.path.insert(0, rtl2blk)
import rtl2sch as R  # noqa: E402

mod = json.load(open(main_path, encoding="utf-8"))["modules"][top]
R.collect_port_nets(json.load(open(pre_path, encoding="utf-8")), top)
nodes, owners = R.build_nodes(mod)
sys.stdout.reconfigure(encoding="utf-8", newline="\n")
for nid, n in nodes.items():
    if n.type != "$fsm":
        continue
    f = n.fsm
    print(f"fsm\t{nid}\t{n.name}")
    for i, (s, c) in enumerate(zip(f["states"], f["codes"])):
        print(f"state\t{i}\t{s}\t{c}")
    print(f"reset\t{f['rst']}")
    for k, name in enumerate(f["ins"]):
        print(f"input\t{k}\t{name}")
    for (pin, bits, side, lab, inv) in n.ins:
        print(f"inlabel\t{pin}\t{lab}")
    for pin, lab in n.out_labels.items():
        print(f"output\t{pin}\t{lab}")
    for (si, ci, so, co) in f["trans"]:
        print(f"trans\t{si}\t{ci}\t{so}\t{co}")
    print("dot")
    print(R.fsm_dot(n))
    print("enddot")
