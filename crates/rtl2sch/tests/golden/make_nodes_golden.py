"""全ノードの期待値（領域・深さ・段数・⟲・レーン）を、移植元の Python 版（rtl2blk/rtl2sch.py）から作る。

使い方:  python -I make_nodes_golden.py <rtl2blk のフォルダ> <netlist.json> <netlist.json.pre> <top> > out.nodes.txt
Rust 版の出力は使わない。1 行 = 1 ノード（Python の dict の並び順）:
  id  kind  name  zone  depth  stage  loop  lane      （無い値は -、loop は 1/0）
kind は in/out/comb/ff（FSM・メモリは ff）。depth は組み合わせセルだけ、stage と loop は ff だけ。

レーンの決め方：Rust 版は、仕様書 §5.5（Python 版）と違い、ノードの持ち主（書かれたインスタンス）のレーンに置く
（依頼者が 2026-11-22 に決めた）。Python 版の `assign_lanes` の代わりに、同じ規則を独立に書いた `owner_lanes.py` を使う
（持ち主の決め方とレーンの規則はそのファイルの頭に書いてある）。Rust の出力は読み込まない。持ち主が違うと Python 版の
レーンが変わるのは、名前から書かれたモジュールが分からないセル（`$auto$…`）だけで、手元の例では axis_proc の 2 ノードだけ。
"""
import json
import sys

rtl2blk, main_path, pre_path, top = sys.argv[1:5]
sys.path.insert(0, rtl2blk)
import rtl2sch as R  # noqa: E402
import os  # noqa: E402
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import owner_lanes  # noqa: E402

mod = json.load(open(main_path, encoding="utf-8"))["modules"][top]
R.collect_port_nets(json.load(open(pre_path, encoding="utf-8")), top)
nodes, owners = R.build_nodes(mod)
edges, consts = R.build_edges(nodes)
A = R.analyze(nodes, edges)
lane = owner_lanes.assign_lanes(R, nodes, A, pre_path, top)


def f(v):
    if v is None:
        return "-"
    if isinstance(v, bool):
        return "1" if v else "0"
    return str(v)


print(f"S={A['S']} OUTZ={A['OUTZ']}")
for nid, n in nodes.items():
    print("\t".join([nid, n.kind, n.name, f(A["zone"].get(nid)), f(A["depth"].get(nid)),
                     f(A["stage"].get(nid)), f(A["loop"].get(nid)), f(lane.get(nid))]))
