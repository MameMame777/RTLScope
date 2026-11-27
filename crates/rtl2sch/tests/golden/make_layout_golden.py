"""配置・配線の期待値を、移植元の Python 版（rtl2blk/rtl2sch.py）から作る。

使い方:  python -I make_layout_golden.py <rtl2blk のフォルダ> <netlist.json> <netlist.json.pre> <top> [--order a,b,c] > out.layout.txt
Rust 版の出力は使わない。build_nodes → build_edges → analyze → assign_lanes → place → route を呼び、
結果を並べ替えたテキストにする。数値は小数 4 桁で丸めて、末尾の 0 を落とす。

Rust 版との違いを合わせる所（比べる前に Python 側を直す）:
- メモリの記号の枠の幅：Python 版は 96 固定だが、Rust 版は「96 と、題（`RAM 16×17b 非同期読出` など）が収まる幅の大きいほう」。
  題の幅は 半角 6.0px・全角 10.0px（太字 10px）の文字数の和に左右 6px ずつの余白を足して切り上げる。Python 側の
  layout_pins を包んで同じ式で幅と右のピンの x を直してから期待値を作る（メモリを含む例だけ、メモリの列から右の x が変わる）。
- 分岐点（junctions）は Python の set の順で出るので、(x, y) の昇順に並べる。
- ネットの並びは (駆動ノード, 出力ピン) の文字列順にする。ネットの中の線分の並びは Python 版のまま。

出力（1 行ずつ、字下げは無い）:
  size  W  H
  stages  S  OUTZ  ncols
  col  i  zone  kind  sub  x  w
  lane  i  name  y  body  extra
  node  id  col  lane  shape  x  y  w  h  label_h
  pin  <node id>  name  dx  dy  in|out
  net  <src id>  <spin>  width
  seg  x1 y1 x2 y2
  junction  x y

新しい Python 版（2026-11-23）：レーンの既定の並び（FSM を含むレーンは下・FF の最終段が早い順）と、結線だけのトップの論理のレーン `top`
（`owner_lanes.py` に独立に書いた）を含む。旗（ネットラベル）は `none` にして、配線は旗の無い版と同じであることを確かめる。

レーンの決め方：Rust 版は、仕様書 §5.5（Python 版）と違い、ノードの持ち主（書かれたインスタンス）のレーンに置く
（依頼者が 2026-11-22 に決めた）。Python 版の `assign_lanes` の代わりに、同じ規則を独立に書いた `owner_lanes.py` を使う
（持ち主の決め方とレーンの規則はそのファイルの頭に書いてある）。Rust の出力は読み込まない。持ち主が違うと Python 版の
レーンが変わるのは、名前から書かれたモジュールが分からないセル（`$auto$…`）だけで、手元の例では axis_proc の 2 ノードだけ。
"""
import json
import sys

args = sys.argv[1:]
order = []
if "--order" in args:
    k = args.index("--order")
    order = [x for x in args[k + 1].split(",") if x]
    del args[k:k + 2]
rtl2blk, main_path, pre_path, top = args[:4]
sys.path.insert(0, rtl2blk)
import rtl2sch as R  # noqa: E402
import os  # noqa: E402
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import owner_lanes  # noqa: E402

# メモリの記号の枠の幅とポートの記号の幅（Rust 版の決まり。Python 版は 96・86 固定）：題が収まる幅と 96 の大きいほう。
# 題は太字 10px。半角（U+024F まで）1 文字 6.0px・全角 10.0px・左右の余白 6px ずつ、整数に切り上げる。
# 右のピン（出力）の x も枠の右端に付ける。Python の layout_pins を呼んだあとに直す。
import math  # noqa: E402

_orig_layout_pins = R.layout_pins


def _layout_pins_width(n, consts):
    _orig_layout_pins(n, consts)
    if n.shape == "mem":
        title = "RAM " + n.params.get("size", "") + (" 同期読出" if n.params.get("sync") else " 非同期読出")
        tw = sum(6.0 if ord(c) < 0x250 else 10.0 for c in title)
        w = max(96, math.ceil(tw + 12))
        n.w = w
        n.pin = {k: ((w if p is None else px), py, p) for k, (px, py, p) in n.pin.items()}
    elif n.shape == "port":
        # ポートの記号の幅（Rust 版の決まり。Python 版は 86 固定）：名前が収まる幅と 86 の大きいほう。
        # 名前は太字 11px。半角（U+024F まで）1 文字 7.0px・全角 11.0px・左右の余白 14px ずつ、整数に切り上げる。
        w = max(86, math.ceil(sum(7.0 if ord(c) < 0x250 else 11.0 for c in n.name) + 28))
        n.w = w
        n.pin = {k: ((w if p is None else px), py, p) for k, (px, py, p) in n.pin.items()}


R.layout_pins = _layout_pins_width

mod = json.load(open(main_path, encoding="utf-8"))["modules"][top]
R.collect_port_nets(json.load(open(pre_path, encoding="utf-8")), top)
nodes, owners = R.build_nodes(mod)
edges, consts = R.build_edges(nodes)

A = R.analyze(nodes, edges)
lane = owner_lanes.assign_lanes(R, nodes, A, pre_path, top)
cols, col_of, lanes, ly = R.place(nodes, A, lane, order, consts)
# 旗なし（labels = none）の配線。旗の座標は make_scene_golden.py の期待値（SVG）で比べる
segs, flags, xcol, colw, lane_y, lane_body, extra, W, H = R.route(nodes, edges, cols, col_of, lanes, lane, ly, "none")


def f(v):
    s = ("%.4f" % v).rstrip("0").rstrip(".")
    return "0" if s in ("-0", "") else s


print(f"size\t{f(W)}\t{f(H)}")
print(f"stages\t{A['S']}\t{A['OUTZ']}\t{len(cols)}")
for i, (z, kind, sub) in enumerate(cols):
    print(f"col\t{i}\t{z}\t{kind}\t{sub}\t{f(xcol[i])}\t{f(colw[i])}")
for i, ln in enumerate(lanes):
    print(f"lane\t{i}\t{ln}\t{f(lane_y[ln])}\t{f(lane_body[ln])}\t{extra[ln]}")
for nid, n in nodes.items():
    if nid not in col_of:
        continue
    print(f"node\t{nid}\t{col_of[nid]}\t{lane[nid]}\t{n.shape}\t{f(n.x)}\t{f(n.y)}\t{f(n.w)}\t{f(n.h)}\t{f(n.label_h)}")
    for pin, (px, py, p) in n.pin.items():
        print(f"pin\t{nid}\t{pin}\t{f(px)}\t{f(py)}\t{'out' if p is None else 'in'}")
for key in sorted(segs):
    ss = segs[key]
    src = nodes[key[0]]
    width = max(len(bits) for p, bits in src.outs if p == key[1])
    print(f"net\t{key[0]}\t{key[1]}\t{width}")
    for (x1, y1, x2, y2) in ss:
        print(f"seg\t{f(x1)}\t{f(y1)}\t{f(x2)}\t{f(y2)}")
    for (x, y) in sorted(R.junctions(ss)):
        print(f"junction\t{f(x)}\t{f(y)}")
