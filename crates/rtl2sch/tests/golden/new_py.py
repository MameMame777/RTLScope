"""新しい Python 版（rtl2doc/new/rtl2blk/rtl2sch.py）を、Rust 版の決まりに合わせるための差し替え。make_*_golden.py が共有する。

Rust 版が Python 版と違う所（比べる前に Python 側を直す）:
- 旗（ネットラベル）の幅：Python 版は、受け側の旗の位置とチャネルの幅を `label_w(名前)` で決めたあと、描くときにバス幅の
  ` [16]` の分だけ幅を足す（旗が記号に重なる）。Rust 版は、描く文字（` [16]` を含む）で先に幅を決める。
  Python 側の `net_name` が ` [幅]` つきの名前を返し、`draw_flag` が二重に足した分を戻すように包む。
"""


def patch(R):
    orig_net_name = R.net_name

    def net_name(nodes, key):
        name = orig_net_name(nodes, key)
        w = max(len(b) for p, b in nodes[key[0]].outs if p == key[1])
        return f"{name} [{w}]" if w > 1 else name

    R.net_name = net_name
    orig_draw_flag = R.draw_flag

    def draw_flag(s, x, y, text, t, kind, width):
        if width > 1:
            suffix = f" [{width}]"
            if text.endswith(suffix + suffix):
                text = text[: -len(suffix)]
            t = t - 6.2 * (len(str(width)) + 3)
        return orig_draw_flag(s, x, y, text, t, kind, width)

    R.draw_flag = draw_flag
