//! 強連結成分（Tarjan 法）。再帰しない。
//!
//! petgraph の `tarjan_scc` は再帰で実装されていて、一直線に 8000 段ほど続くグラフでスタックがあふれ、プロセスごと落ちる
//! （panic ではないので拾えない。ライブラリを画面や MCP に組み込むとスレッドのスタックは小さく、もっと浅い所で落ちる）。
//! ここでは明示のスタックで同じ順に辿る。

/// 頂点 `0..n` と辺 `(from, to)` から、強連結成分を返す。
///
/// 成分は逆トポロジカル順：辺 `u → v` があって別の成分なら、`v` の成分が先に出る（petgraph の `tarjan_scc` と同じ向き）。
/// 呼び出し側は「依存される側（辺の先）から先に処理したい」ときにこの順に頼る。
/// 範囲外の頂点を指す辺は無視する（外から来るデータで panic しないため）。
pub(crate) fn strongly_connected_components(
    n: usize,
    edges: impl IntoIterator<Item = (usize, usize)>,
) -> Vec<Vec<usize>> {
    // 辺を頂点ごとにまとめる（CSR）。辺の数が多くても 3 本の配列で済む
    let edges: Vec<(usize, usize)> = edges.into_iter().filter(|&(a, b)| a < n && b < n).collect();
    let mut start = vec![0usize; n + 1];
    for &(a, _) in &edges {
        start[a + 1] += 1;
    }
    for i in 0..n {
        start[i + 1] += start[i];
    }
    let mut fill = start.clone();
    let mut to = vec![0usize; edges.len()];
    for &(a, b) in &edges {
        to[fill[a]] = b;
        fill[a] += 1;
    }

    const UNSEEN: usize = usize::MAX;
    let mut index = vec![UNSEEN; n];
    let mut low = vec![0usize; n];
    let mut on_stack = vec![false; n];
    let mut stack: Vec<usize> = Vec::new();
    // 探索の途中の頂点と、次に見る辺の位置
    let mut call: Vec<(usize, usize)> = Vec::new();
    let mut next_index = 0usize;
    let mut out: Vec<Vec<usize>> = Vec::new();

    for root in 0..n {
        if index[root] != UNSEEN {
            continue;
        }
        index[root] = next_index;
        low[root] = next_index;
        next_index += 1;
        stack.push(root);
        on_stack[root] = true;
        call.push((root, start[root]));
        while let Some(&(v, pos)) = call.last() {
            if pos < start[v + 1] {
                if let Some(top) = call.last_mut() {
                    top.1 += 1;
                }
                let w = to[pos];
                if index[w] == UNSEEN {
                    index[w] = next_index;
                    low[w] = next_index;
                    next_index += 1;
                    stack.push(w);
                    on_stack[w] = true;
                    call.push((w, start[w]));
                } else if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
                continue;
            }
            // v の辺を見終わった
            call.pop();
            if let Some(&(parent, _)) = call.last() {
                low[parent] = low[parent].min(low[v]);
            }
            if low[v] == index[v] {
                let mut comp = Vec::new();
                while let Some(w) = stack.pop() {
                    on_stack[w] = false;
                    comp.push(w);
                    if w == v {
                        break;
                    }
                }
                out.push(comp);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components_come_out_with_the_edge_target_first() {
        // 0 → 1 → 2 → 1、2 → 3
        let c = strongly_connected_components(4, [(0, 1), (1, 2), (2, 1), (2, 3)]);
        let pos = |v: usize| c.iter().position(|x| x.contains(&v)).expect("in some component");
        assert!(pos(3) < pos(1) && pos(1) < pos(0));
        assert_eq!(pos(1), pos(2));
        assert_eq!(c.len(), 3);
    }

    #[test]
    fn a_long_chain_does_not_overflow_the_stack_and_out_of_range_edges_are_ignored() {
        let n = 200_000;
        let edges = (0..n - 1).map(|i| (i, i + 1)).chain([(0, n + 5)]);
        let c = strongly_connected_components(n, edges);
        assert_eq!(c.len(), n);
        assert_eq!(c[0], vec![n - 1]);
    }
}
