"""Scene（図形）の期待値を、移植元の Python 版（rtl2blk/rtl2sch.py）が出す SVG から作る。

使い方:  python make_scene_golden.py <rtl2blk のフォルダ> <netlist.json> <netlist.json.pre> <top> [--order a,b,c] [--labels auto|all|none] > out.scene.txt
Rust 版の出力は使わない。Python 版の `render` が出した SVG を読み、図形ごとに 1 行のテキストにして、並べ替えて出す
（図形の順は比べない。分岐点 ● の順は Python の集合の順で決まらないので、並べ替えれば足りる）。

行の形（数値は小数 1 桁、不透明度は小数 2 桁。色は #rrggbb の 6 桁）:
  size W H
  rect x y w h rx=.. fill=.. stroke=.. sw=.. op=.. cap=..
  line x1 y1 x2 y2 fill=.. stroke=.. sw=.. op=.. cap=..
  circle cx cy r fill=.. stroke=.. sw=.. op=.. cap=..
  path d fill=.. stroke=.. sw=.. op=.. cap=..       （d は命令の文字と数値を空白で区切った形）
  text x y anchor=.. size=.. bold=0|1 color=#.. | 内容
sw は線が無いとき `-`。Rust 側（tests/scene.rs の `scene_lines`）が同じ形の行にして比べる。

Rust 版との違いを合わせる所（比べる前に Python 側を直す）:
- メモリの記号の枠の幅：Python 版は 96 固定だが、Rust 版は「96 と、題（`RAM 16×17b 非同期読出` など）が収まる幅の大きいほう」。
  題の幅は 半角 6.0px・全角 10.0px（太字 10px）の文字数の和に左右 6px ずつの余白を足して切り上げる。Python 側の
  layout_pins を包んで同じ式で幅と右のピンの x を直してから期待値を作る（メモリを含む例だけ、メモリの列から右の x が変わる）。
- 比較記号の文字は、定数が無いとき Python は `== `（末尾に空白）、Rust は `==`。内容は両側とも前後の空白を落とす。
- Python 版は比較記号（`<` `<=` `>` `>=`）の文字を escape せずに SVG へ書くので、`$lt` などを含む RTL（c5）では
  SVG が XML として読めない。Rust 版は escape する（正しい）ので、Python 側の OPSYM の値を escape してから描かせる
  （読み戻すと同じ文字になる）。そのほかの Python の文字列（FF のピン名のラベルなど）は、試験の RTL では記号を含まない。

新しい Python 版（2026-11-23）：旗（ネットラベル）・凡例・レーンの既定の並びを含む。旗の幅だけは Rust 版の決まり
（描く文字で先に決める）に合わせて `new_py.py` で Python 側を直す。旗の線（ピンから旗まで）は、Python 版は配線の線に混ざるので、
線分の違いは出ない（線は 1 本ずつの `M..L..` で、順は比べない）。

レーンの決め方：Rust 版は、仕様書 §5.5（Python 版）と違い、ノードの持ち主（書かれたインスタンス）のレーンに置く
（依頼者が 2026-11-22 に決めた）。Python 版の `assign_lanes` の代わりに、同じ規則を独立に書いた `owner_lanes.py` を使う
（持ち主の決め方とレーンの規則はそのファイルの頭に書いてある）。Rust の出力は読み込まない。持ち主が違うと Python 版の
レーンが変わるのは、名前から書かれたモジュールが分からないセル（`$auto$…`）だけで、手元の例では axis_proc の 2 ノードだけ。
"""
import json
import re
import sys
import xml.etree.ElementTree as ET

args = sys.argv[1:]
order = []
if "--order" in args:
    k = args.index("--order")
    order = [x for x in args[k + 1].split(",") if x]
    del args[k:k + 2]
mode = "auto"
if "--labels" in args:
    k = args.index("--labels")
    mode = args[k + 1]
    del args[k:k + 2]
rtl2blk, main_path, pre_path, top = args[:4]
sys.path.insert(0, rtl2blk)
import rtl2sch as R  # noqa: E402
import os  # noqa: E402
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import owner_lanes  # noqa: E402
import new_py  # noqa: E402

new_py.patch(R)  # 旗の幅を、描く文字（バス幅を含む）で決める（Rust 版の決まり）

# 旗の線（ピンから旗まで）は、Python 版は配線の線に混ざる。Rust 版は旗の図形（`Line`）なので、Python の SVG の配線から外して
# 別の線として数える。旗の位置は route が返すので、そこから線の座標を作る。
_orig_route = R.route
_flags = {}


def _route(*a, **k):
    r = _orig_route(*a, **k)
    _flags["v"] = r[1]
    return r


R.route = _route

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

import html  # noqa: E402
R.OPSYM = {k: html.escape(v) for k, v in R.OPSYM.items()}
svg = R.render(nodes, edges, A, lane, cols, col_of, lanes, ly, top, consts, mode)


def f1(v):
    s = "%.1f" % float(v)
    return "0.0" if s == "-0.0" else s


def color(v):
    if v is None:
        return "none"
    v = {"white": "#ffffff", "black": "#000000", "none": "none"}.get(v, v)
    if re.fullmatch(r"#[0-9a-f]{3}", v):
        v = "#" + "".join(c * 2 for c in v[1:])
    return v


def style(a, default_fill):
    fill = color(a.get("fill", default_fill))
    stroke = color(a.get("stroke"))
    sw = f1(a.get("stroke-width", "1")) if stroke != "none" else "-"
    op = "%.2f" % float(a.get("opacity", "1"))
    cap = a.get("stroke-linecap", "butt")
    return f"fill={fill} stroke={stroke} sw={sw} op={op} cap={cap}"


root = ET.fromstring(svg)
lines = [f"size {f1(root.get('width'))} {f1(root.get('height'))}"]
for e in root:
    tag = e.tag.split("}")[1]
    a = e.attrib
    if tag == "rect" and a.get("width") == "100%":
        continue
    if tag == "rect":
        lines.append(f"rect {f1(a['x'])} {f1(a['y'])} {f1(a['width'])} {f1(a['height'])} rx={f1(a.get('rx', '0'))} "
                     + style(a, "black"))
    elif tag == "line":
        lines.append(f"line {f1(a['x1'])} {f1(a['y1'])} {f1(a['x2'])} {f1(a['y2'])} " + style(a, "none"))
    elif tag == "circle":
        lines.append(f"circle {f1(a['cx'])} {f1(a['cy'])} {f1(a['r'])} " + style(a, "black"))
    elif tag == "path":
        # 命令の文字と数値だけを取り出して、数値を丸める。A の回転・フラグは整数なので丸めても同じ
        toks = re.findall(r"[MLQAZ]|-?\d+\.?\d*(?:e-?\d+)?", a["d"])
        if a.get("fill") == "none" and "stroke-linecap" in a and "Z" not in toks:
            # 配線：1 本ずつの線分に分け、旗の線を外す
            nums = [float(t) for t in toks if not t.isalpha()]
            segs_ = [tuple(nums[i:i + 4]) for i in range(0, len(nums), 4)]
            stubs = []
            for (fx, fy, _txt, ft, fkind, _key) in _flags.get("v", []):
                if fkind == "src":
                    stubs.append((fx - 8, fy, fx, fy))
                elif fkind == "snk":
                    stubs.append((fx + ft, fy, fx + ft + 8, fy))
                else:
                    stubs.append((fx + ft / 2, fy - 8, fx + ft / 2, fy))
            keep = []
            for sg in segs_:
                hit = next((t for t in stubs if all(abs(u - v) < 0.01 for u, v in zip(t, sg))), None)
                if hit is None:
                    keep.append(sg)
                else:
                    stubs.remove(hit)
                    lines.append(f"line {f1(sg[0])} {f1(sg[1])} {f1(sg[2])} {f1(sg[3])} " + style(a, "none"))
            if keep:
                d = " ".join(f"M {f1(x1)} {f1(y1)} L {f1(x2)} {f1(y2)}" for x1, y1, x2, y2 in keep)
                lines.append(f"path {d} " + style(a, "black"))
            continue
        d = " ".join(t if t.isalpha() else f1(t) for t in toks)
        lines.append(f"path {d} " + style(a, "black"))
    elif tag == "text":
        bold = 1 if a.get("font-weight") == "bold" else 0
        lines.append(f"text {f1(a['x'])} {f1(a['y'])} anchor={a.get('text-anchor', 'start')} "
                     f"size={f1(a.get('font-size', '11'))} bold={bold} color={color(a.get('fill', '#000000'))} "
                     f"| {''.join(e.itertext()).strip()}")
    else:
        raise SystemExit(f"unexpected element {tag}")
sys.stdout.reconfigure(encoding="utf-8", newline="\n")
print(lines[0])
for l in sorted(lines[1:]):
    print(l)
