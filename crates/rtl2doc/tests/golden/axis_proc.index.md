# axis_proc 設計書

axis_proc.sv ／ 機能 5 ／ 記憶素子 17 ／ 最大 5 段 ／ 自動生成

設計意図（全体） ／ インタフェース ／ 全体図 ／ 機能ごとの詳細 ／ レイテンシ ／ 状態遷移 ／ 機能をまたぐ制御 ／ 警告と情報

## 設計意図（全体）

（未記入）

## インタフェース

### ポート

| 束 | ポート | 向き | 幅 | 機能 | 説明 |
|---|---|---|---|---|---|
|  | clk | 入力 | 1 | （未接続） |  |
|  | gain | 入力 | 8 | u_dp | 乗算係数（符号なし） |
| m_* | m_tdata | 出力 | 16 | u_fifo | 出力ストリーム データ（飽和済み） |
| m_* | m_tlast | 出力 | 1 | u_fifo | 出力ストリーム 最終ビート / 有効 |
| m_* | m_tready | 入力 | 1 | u_fifo | 出力ストリーム 受け入れ可 |
| m_* | m_tvalid | 出力 | 1 | u_fifo | 出力ストリーム 最終ビート / 有効 |
|  | offset | 入力 | 16 | u_dp | 加算オフセット |
|  | pkt_cnt | 出力 | 8 | u_ctrl | RUN 中に通過したパケット数 |
|  | rst_n | 入力 | 1 | u_dp |  |
| s_* | s_tdata | 入力 | 16 | u_slice | 入力ストリーム データ |
| s_* | s_tlast | 入力 | 1 | u_slice | 入力ストリーム 最終ビート / 有効 |
| s_* | s_tready | 出力 | 1 | u_slice | 入力ストリーム 受け入れ可 |
| s_* | s_tvalid | 入力 | 1 | u_slice | 入力ストリーム 最終ビート / 有効 |
|  | start | 入力 | 1 | u_ctrl | 処理の開始 / 停止要求（1クロックパルス） |
|  | stop | 入力 | 1 | u_ctrl | 処理の開始 / 停止要求（1クロックパルス） |

### パラメータ（既定値）

| 名前 | 値 |
|---|---|
| W | 16 |

## 全体図

![全体図](img/overview.svg)

### 機能の一覧

| 機能 | FF数 | FFビット数 | 段の範囲 | 含む要素 |
|---|---|---|---|---|
| u_slice | 3 | 18 | 1–1 |  |
| u_dp | 9 | 71 | 2–4 |  |
| u_fifo | 3 | 27 | 1–5 | RAM |
| top | 0 | 0 | - |  |
| u_ctrl | 2 | 8 | 1–1 | FSM |

全体の回路図: [img/schematic_all.svg](img/schematic_all.svg)

## 機能ごとの詳細

### 1. u_slice

**設計意図**

（未記入）

**ポート**（module axis_slice）

| ポート | 向き | 幅 | 接続 | 説明 |
|---|---|---|---|---|
| clk | 入力 | 1 | clk |  |
| rst_n | 入力 | 1 | rst_n |  |
| s_data | 入力 | 16 | s_tdata |  |
| s_last | 入力 | 1 | s_tlast |  |
| s_valid | 入力 | 1 | s_tvalid |  |
| s_ready | 出力 | 1 | s_tready |  |
| m_data | 出力 | 16 | sl_data |  |
| m_last | 出力 | 1 | sl_last |  |
| m_valid | 出力 | 1 | sl_valid |  |
| m_ready | 入力 | 1 | sl_ready |  |

![u_slice の回路図](img/func_u_slice.svg)

**記憶素子**

| 名前 | 種類 | 幅 | 段 | リセット | CE | ループ |
|---|---|---|---|---|---|---|
| u_slice.data_r | FF | 16 | 1 | - | s_tready, s_tvalid |  |
| u_slice.last_r | FF | 1 | 1 | - | s_tready, s_tvalid |  |
| u_slice.valid_r | FF | 1 | 1 | 非同期・負 → 0 | s_tready |  |

**入力**

| 信号 | 送り元 | 種類 |
|---|---|---|
| rst_n | 外部入力 | 制御 |
| s_tdata | 外部入力 | データ |
| s_tlast | 外部入力 | データ |
| s_tvalid | 外部入力 | データ・制御 |
| sl_ready | top | データ・制御 |

**出力**

| 信号 | 行き先 | 種類 |
|---|---|---|
| u_slice.data_r | u_dp | データ |
| u_slice.last_r | u_dp | データ |
| u_slice.valid_r | top | データ |
| s_tready | 外部出力 | データ |


### 2. u_dp

**設計意図**

（未記入）

**ポート**（module datapath）

| ポート | 向き | 幅 | 接続 | 説明 |
|---|---|---|---|---|
| clk | 入力 | 1 | clk | en=0 で全段を保持 |
| rst_n | 入力 | 1 | rst_n | en=0 で全段を保持 |
| en | 入力 | 1 | en | en=0 で全段を保持 |
| in_data | 入力 | 16 | sl_data |  |
| in_last | 入力 | 1 | sl_last |  |
| in_valid | 入力 | 1 | （式） |  |
| gain | 入力 | 8 | gain | 乗算係数 |
| offset | 入力 | 16 | offset | 加算オフセット |
| out_data | 出力 | 16 | dp_data | (in\*gain+offset) を W ビットで飽和 |
| out_last | 出力 | 1 | dp_last |  |
| out_valid | 出力 | 1 | dp_valid |  |

![u_dp の回路図](img/func_u_dp.svg)

**記憶素子**

| 名前 | 種類 | 幅 | 段 | リセット | CE | ループ |
|---|---|---|---|---|---|---|
| u_dp.l_r[0] | FF | 1 | 2 | - | !full |  |
| u_dp.mul_r | FF | 24 | 2 | - | !full |  |
| u_dp.v_r[0] | FF | 1 | 2 | 非同期・負 → 0 | !full |  |
| u_dp.add_r | FF | 25 | 3 | - | !full |  |
| u_dp.l_r[1] | FF | 1 | 3 | - | !full |  |
| u_dp.v_r[1] | FF | 1 | 3 | 非同期・負 → 0 | !full |  |
| u_dp.l_r[2] | FF | 1 | 4 | - | !full |  |
| u_dp.sat_r | FF | 16 | 4 | 同期 → 65535 | !full |  |
| u_dp.v_r[2] | FF | 1 | 4 | 非同期・負 → 0 | !full |  |

**入力**

| 信号 | 送り元 | 種類 |
|---|---|---|
| gain | 外部入力 | データ |
| offset | 外部入力 | データ |
| rst_n | 外部入力 | 制御 |
| u_slice.data_r | u_slice | データ |
| u_slice.last_r | u_slice | データ |
| full | u_fifo | 制御 |
| u_dp.in_valid | top | データ |

**出力**

| 信号 | 行き先 | 種類 |
|---|---|---|
| u_dp.l_r[2] | u_fifo | データ |
| u_dp.sat_r | u_fifo | データ |
| u_dp.l_r[2] | top | データ |
| u_dp.v_r[2] | top | データ |


### 3. u_fifo

**設計意図**

（未記入）

**ポート**（module sync_fifo）

| ポート | 向き | 幅 | 接続 | 説明 |
|---|---|---|---|---|
| clk | 入力 | 1 | clk |  |
| rst_n | 入力 | 1 | rst_n |  |
| wr_en | 入力 | 1 | （式） |  |
| wr_data | 入力 | 17 | dp_data, dp_last |  |
| full | 出力 | 1 | full |  |
| rd_en | 入力 | 1 | m_tready |  |
| rd_data | 出力 | 17 | fifo_out |  |
| empty | 出力 | 1 | empty |  |

![u_fifo の回路図](img/func_u_fifo.svg)

**記憶素子**

| 名前 | 種類 | 幅 | 段 | リセット | CE | ループ |
|---|---|---|---|---|---|---|
| u_fifo.rp | FF | 5 | 1 | 非同期・負 → 0 | m_tready, m_tvalid | ⟲ |
| u_fifo.wp | FF | 5 | 1 | 非同期・負 → 0 | en, u_fifo.wr_en | ⟲ |
| u_fifo.mem | RAM 16×17b・非同期読出 | 17 | 5 | - | 常時 |  |

**入力**

| 信号 | 送り元 | 種類 |
|---|---|---|
| m_tready | 外部入力 | 制御 |
| rst_n | 外部入力 | 制御 |
| u_dp.l_r[2] | u_dp | データ |
| u_dp.sat_r | u_dp | データ |
| u_fifo.wr_en | top | 制御 |

**出力**

| 信号 | 行き先 | 種類 |
|---|---|---|
| full | u_dp | 制御 |
| en | top | データ |
| m_tdata | 外部出力 | データ |
| m_tlast | 外部出力 | データ |
| m_tvalid | 外部出力 | データ |


### 4. top

**設計意図**

（未記入）

![top の回路図](img/func_top.svg)

**記憶素子**

（該当なし）

**入力**

| 信号 | 送り元 | 種類 |
|---|---|---|
| u_slice.valid_r | u_slice | データ |
| u_dp.l_r[2] | u_dp | データ |
| u_dp.v_r[2] | u_dp | データ |
| en | u_fifo | データ |
| run | u_ctrl | データ |

**出力**

| 信号 | 行き先 | 種類 |
|---|---|---|
| sl_ready | u_slice | データ・制御 |
| u_dp.in_valid | u_dp | データ |
| u_fifo.wr_en | u_fifo | 制御 |
| u_ctrl.beat_last | u_ctrl | 制御 |


### 5. u_ctrl

**設計意図**

（未記入）

**ポート**（module ctrl_fsm）

| ポート | 向き | 幅 | 接続 | 説明 |
|---|---|---|---|---|
| clk | 入力 | 1 | clk |  |
| rst_n | 入力 | 1 | rst_n |  |
| start | 入力 | 1 | start |  |
| stop | 入力 | 1 | stop |  |
| beat_last | 入力 | 1 | （式） | パケット最終ビートの通過 |
| run | 出力 | 1 | run |  |
| pkt_cnt | 出力 | 8 | pkt_cnt |  |

![u_ctrl の回路図](img/func_u_ctrl.svg)

**記憶素子**

| 名前 | 種類 | 幅 | 段 | リセット | CE | ループ |
|---|---|---|---|---|---|---|
| u_ctrl.pkt_cnt | FF | 8 | 1 | 非同期・負 → 0 | st==IDLE, st==RUN, start, u_ctrl.beat_last | ⟲ |
| u_ctrl.st | FSM（3状態） | 2 | 1 | 非同期・負 | - |  |

**入力**

| 信号 | 送り元 | 種類 |
|---|---|---|
| rst_n | 外部入力 | 制御 |
| start | 外部入力 | 制御 |
| stop | 外部入力 | 制御 |
| u_ctrl.beat_last | top | 制御 |

**出力**

| 信号 | 行き先 | 種類 |
|---|---|---|
| run | top | データ |
| pkt_cnt | 外部出力 | データ |


## レイテンシ

| 入力 | 出力 | サイクル |
|---|---|---|
| gain | m_tdata | 4 |
| offset | m_tdata | 3 |
| s_tdata | m_tdata | 5 |
| s_tlast | m_tdata | 5 |
| gain | m_tlast | 4 |
| offset | m_tlast | 3 |
| s_tdata | m_tlast | 5 |
| s_tlast | m_tlast | 5 |
| s_tvalid | s_tready | 1 |

データ経路なし: m_tvalid, pkt_cnt

## 状態遷移

### u_ctrl.st（u_ctrl）

リセット: IDLE

| 状態 | 符号 | 遷移先 | 条件 |  |
|---|---|---|---|---|
| IDLE | 00 | IDLE | !start | （とどまる） |
| IDLE | 00 | RUN | start |  |
| DRAIN | 10 | IDLE | u_ctrl.beat_last |  |
| DRAIN | 10 | DRAIN | !u_ctrl.beat_last | （とどまる） |
| RUN | 01 | DRAIN | stop |  |
| RUN | 01 | RUN | !stop | （とどまる） |

出力: `run`, `st==RUN`, `st==IDLE`

## 機能をまたぐ制御

| 信号 | 送り元 | 受け側 | ピン | 記憶素子 |
|---|---|---|---|---|
| !rst_n | 外部入力 | u_slice | CLR | u_slice.valid_r |
| s_tvalid | 外部入力 | u_slice | CE | u_slice.data_r, u_slice.last_r |
| sl_ready | top | u_slice | CE | u_slice.data_r, u_slice.last_r, u_slice.valid_r |
| !full | u_fifo | u_dp | CE | u_dp.add_r, u_dp.l_r[2:0], u_dp.mul_r, u_dp.sat_r, u_dp.v_r[2:0] |
| !rst_n | 外部入力 | u_dp | CLR | u_dp.v_r[2:0] |
| !rst_n | 外部入力 | u_fifo | CLR | u_fifo.rp, u_fifo.wp |
| m_tready | 外部入力 | u_fifo | CE | u_fifo.rp |
| u_fifo.wr_en | top | u_fifo | CE | u_fifo.wp |
| u_fifo.wr_en | top | u_fifo | WE | u_fifo.mem |
| !rst_n | 外部入力 | u_ctrl | CLR | u_ctrl.pkt_cnt |
| rst_n | 外部入力 | u_ctrl | FSM入力 | u_ctrl.st |
| start | 外部入力 | u_ctrl | CE | u_ctrl.pkt_cnt |
| start | 外部入力 | u_ctrl | FSM入力 | u_ctrl.st |
| stop | 外部入力 | u_ctrl | FSM入力 | u_ctrl.st |
| u_ctrl.beat_last | top | u_ctrl | CE | u_ctrl.pkt_cnt |
| u_ctrl.beat_last | top | u_ctrl | FSM入力 | u_ctrl.st |

## 警告と情報

- ⚠ dot（Graphviz）が見つからない（または使わない指定）ので、状態遷移図は作らず、遷移の表だけにした。.dot ファイルは出す
- ⚠ 意図未記入（axis_proc.intent.md）: 全体, u_slice, u_dp, u_fifo, top, u_ctrl
- ℹ ループ（1段扱い）: u_ctrl.pkt_cnt, u_fifo.rp, u_fifo.wp
- ℹ メモリは語単位（語内のビットを区別しない）: u_fifo.mem
