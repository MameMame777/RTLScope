"""レーンの決め方（Rust 版の規則）を、移植元の Python 版のデータから独立に書いたもの。make_*_golden.py の 3 つが共有する。

Rust 版は、Python 版（仕様書 §5.5）と違い、ノードの「持ち主（どのインスタンスに書かれたか）」でレーンを決める
（依頼者が 2026-11-22 に決めた）。Python 版は、セルの名前に `$flatten\\<inst>.` があるときだけ「書かれたモジュール」を知り、
Yosys の最適化が作り直したセル（名前が `$auto$…`）は後段／前段の FF のレーンに置く。そのため、持ち主を決めてレーンを
決め直す処理をここに書き、Python 側の `R.assign_lanes` の代わりに使う。Rust の出力は読み込まない。

持ち主の決め方（上から順。インスタンスの階層名は flatten 前の JSON のセルのうち、型がモジュールのもの）:
  1. セルの id の `$flatten\\<inst>.` の `<inst>`（入れ子は `\\` を除いて `a.b`）
  2. FSM・メモリ：名前（`u_ctrl.st`・`u_fifo.mem`）の最も長いインスタンスの接頭辞。無ければトップ
  3. `$auto$…` の FF：レジスタ名の最も長いインスタンスの接頭辞（名前が `$` で始まれば決まらない）。`$auto$…` の組み合わせは決まらない
  4. 接頭辞の無い素の `$…` 名（`$add$x.sv:3$4`・`$procdff$44`）はトップ。名前付きのセルは名前の接頭辞
  5. 決まらないものは、つながり先の持ち主の多数決（まず出力側、決まらなければ入力側。ポートは数えない。同数は先に出たもの）
  6. それでも決まらなければトップ。インスタンスが無い設計は全部トップ

レーン（Python 版の assign_lanes を、次の 3 点だけ変えたもの）:
  - FF・FSM・メモリ：`func` 属性 → 持ち主の先頭の要素 → `top`（持ち主がトップのとき）
  - 組み合わせ：`func` 属性 → 持ち主がトップでなければ、その階層（持ち主）の FF のレーンの多数決（FF が無ければ持ち主の先頭の要素）
    → 後段 FF → 前段 FF → `top`
  - 多数決の票は、FF の名前ではなく持ち主の階層（`u_a.u_b` の FF は `u_a` と `u_a.u_b` に 1 票ずつ）で数える
  - 結線だけのトップ（2026-11-23。Python 版の `pure_structural_top` と同じ）：トップに直接書かれた FF・FSM・メモリが 1 つも無く、
    インスタンスの中にはあるとき、トップに直接書かれた組み合わせ論理は、近くの FF の多数決でなくレーン `top`（`func` 属性が先）
    （包みの top の根の扱いは、ここでは扱わない。手元の例に包みの top は無い）
"""
import json
from collections import defaultdict

TOP = "."
BS = chr(92)


def instances(pre_path, top):
    """flatten 前の JSON から、インスタンスの階層名の集合。"""
    mods = json.load(open(pre_path, encoding="utf-8"))["modules"]
    found = set()
    stack = [(top, "")]
    while stack:
        mname, prefix = stack.pop()
        for cname, c in mods.get(mname, {}).get("cells", {}).items():
            if c["type"] in mods:
                path = prefix + cname.lstrip(BS)
                found.add(path)
                stack.append((c["type"], path + "."))
    return found


def prefix_of(name, insts):
    parts = name.split(".")
    for k in range(len(parts) - 1, 0, -1):
        p = ".".join(parts[:k])
        if p in insts:
            return p
    return None


def flatten_prefix(cid):
    head = "$flatten" + BS
    if not cid.startswith(head):
        return None
    path = cid[len(head):].split(".$")[0].replace(BS, "")
    return path or None


def owners_of(R, nodes, A, insts):
    """ノードの持ち主。インスタンスが無ければ全部トップ。"""
    owner = {nid: TOP for nid in nodes}
    if not insts:
        return owner
    unknown = []
    for n in nodes.values():
        if n.kind in ("in", "out"):
            continue
        fp = flatten_prefix(n.id)
        if fp is not None:
            if fp in insts:
                owner[n.id] = fp
            else:
                unknown.append(n.id)
            continue
        shape = R.shape_of(n) if n.kind == "ff" else None
        if shape in ("fsm", "mem"):
            owner[n.id] = prefix_of(n.name, insts) or TOP
        elif n.id.startswith("$auto$"):
            if n.kind == "ff" and not n.name.startswith("$"):
                owner[n.id] = prefix_of(n.name, insts) or TOP
            else:
                unknown.append(n.id)
        elif n.id.startswith("$"):
            owner[n.id] = TOP
        else:
            owner[n.id] = prefix_of(n.id, insts) or TOP
    unknown_set = set(unknown)

    def vote(around):
        tally = {}
        for e in around:
            j = e
            if nodes[j].kind in ("in", "out") or j in unknown_set:
                continue
            tally[owner[j]] = tally.get(owner[j], 0) + 1
        if not tally:
            return None
        return max(tally, key=tally.get)  # 同数は先に出たもの（dict は挿入順で、max は先頭を返す）

    succ = {nid: [e["dst"] for e in A["succs"][nid]] for nid in nodes}
    pred = {nid: [e["src"] for e in A["preds"][nid]] for nid in nodes}
    for use_preds in (False, True):
        changed = True
        while changed:
            changed = False
            for nid in list(unknown):
                if nid not in unknown_set:
                    continue
                o = vote(succ[nid])
                if o is None and use_preds:
                    o = vote(pred[nid])
                if o is not None:
                    owner[nid] = o
                    unknown_set.discard(nid)
                    changed = True
    for nid in unknown_set:
        owner[nid] = TOP
    return owner


def assign_lanes(R, nodes, A, pre_path, top):
    insts = instances(pre_path, top)
    owner = owners_of(R, nodes, A, insts)
    lane = {}
    preds, succs, stage = A["preds"], A["succs"], A["stage"]

    def first(o):
        return o.split(".")[0]

    for n in nodes.values():
        if n.kind == "ff":
            o = owner[n.id]
            lane[n.id] = n.func or (first(o) if o != TOP else "top")

    def data_ff_consumers(nid, seen=None):
        seen = seen or set()
        out = []
        for e in succs[nid]:
            d = nodes[e["dst"]]
            if R.pin_kind(d, e["dpin"]) != "data" or d.id in seen:
                continue
            seen.add(d.id)
            if d.kind == "ff":
                out.append(d.id)
            elif d.kind == "comb":
                out += data_ff_consumers(d.id, seen)
        return out

    def upstream_ffs(nid, seen=None):
        seen = seen or set()
        out = []
        for e in preds[nid]:
            s = nodes[e["src"]]
            if s.id in seen:
                continue
            seen.add(s.id)
            if s.kind == "ff":
                out.append(s.id)
            elif s.kind == "comb":
                out += upstream_ffs(s.id, seen)
        return out

    inst_lane = defaultdict(lambda: defaultdict(int))
    for n in nodes.values():
        if n.kind == "ff" and owner[n.id] != TOP:
            parts = owner[n.id].split(".")
            for k in range(1, len(parts) + 1):
                inst_lane[".".join(parts[:k])][lane[n.id]] += 1

    pure_top = not any(n.kind == "ff" and owner[n.id] == TOP for n in nodes.values()) and         any(n.kind == "ff" and owner[n.id] != TOP for n in nodes.values())

    for n in nodes.values():
        if n.kind != "comb":
            continue
        if n.func:
            lane[n.id] = n.func
            continue
        o = owner[n.id]
        if o == TOP and pure_top:
            lane[n.id] = "top"
            continue
        if o != TOP:
            votes = inst_lane.get(o)
            lane[n.id] = max(votes, key=votes.get) if votes else first(o)
            continue
        cons = data_ff_consumers(n.id)
        if cons:
            lane[n.id] = lane[min(cons, key=lambda f: stage[f])]
            continue
        ups = upstream_ffs(n.id)
        if ups:
            lane[n.id] = lane[max(ups, key=lambda f: stage[f])]
            continue
        lane[n.id] = "top"
    for n in nodes.values():
        if n.kind == "out":
            ds = [e["src"] for e in preds[n.id] if e["src"] in lane]
            lane[n.id] = lane[ds[0]] if ds else "top"
    for n in nodes.values():
        if n.kind == "in":
            votes = defaultdict(int)
            for e in succs[n.id]:
                if e["dst"] in lane:
                    votes[lane[e["dst"]]] += 2 if R.pin_kind(nodes[e["dst"]], e["dpin"]) == "data" else 1
            if votes:
                lane[n.id] = max(votes, key=votes.get)
    return lane
