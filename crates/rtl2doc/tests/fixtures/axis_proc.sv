// 実務寄りのテスト: AXI-Stream 入力スライス → 3段データパス → 同期FIFO → 出力
// 制御FSMが tlast を数えてパケット単位で動作を切り替える。
// func 属性は付けない（インスタンス名で機能を分ける想定）。

// ---------------------------------------------------------------- 入力レジスタスライス
module axis_slice #(parameter W = 16) (
  input  logic         clk, rst_n,
  input  logic [W-1:0] s_data,
  input  logic         s_last, s_valid,
  output logic         s_ready,
  output logic [W-1:0] m_data,
  output logic         m_last, m_valid,
  input  logic         m_ready
);
  logic [W-1:0] data_r;
  logic         last_r, valid_r;
  assign s_ready = !valid_r || m_ready;
  always_ff @(posedge clk or negedge rst_n) begin
    if (!rst_n) valid_r <= 1'b0;
    else if (s_ready) valid_r <= s_valid;
  end
  always_ff @(posedge clk) begin
    if (s_ready && s_valid) begin
      data_r <= s_data;
      last_r <= s_last;
    end
  end
  assign m_data  = data_r;
  assign m_last  = last_r;
  assign m_valid = valid_r;
endmodule

// ---------------------------------------------------------------- データパス (×gain → +offset → 飽和)
module datapath #(parameter W = 16) (
  input  logic         clk, rst_n, en,   // en=0 で全段を保持
  input  logic [W-1:0] in_data,
  input  logic         in_last, in_valid,
  input  logic [7:0]   gain,             // 乗算係数
  input  logic [W-1:0] offset,           // 加算オフセット
  output logic [W-1:0] out_data,         // (in*gain+offset) を W ビットで飽和
  output logic         out_last, out_valid
);
  logic [W+7:0] mul_r;
  logic [W+8:0] add_r;
  logic [W-1:0] sat_r;
  logic [2:0]   v_r, l_r;
  always_ff @(posedge clk) begin
    if (en) begin
      mul_r <= in_data * gain;
      add_r <= mul_r + offset;
      sat_r <= (add_r[W+8:W] != 0) ? {W{1'b1}} : add_r[W-1:0];
      l_r   <= {l_r[1:0], in_last};
    end
  end
  always_ff @(posedge clk or negedge rst_n) begin
    if (!rst_n)  v_r <= '0;
    else if (en) v_r <= {v_r[1:0], in_valid};
  end
  assign out_data  = sat_r;
  assign out_last  = l_r[2];
  assign out_valid = v_r[2];
endmodule

// ---------------------------------------------------------------- 同期FIFO
module sync_fifo #(parameter W = 17, parameter D = 16) (
  input  logic         clk, rst_n,
  input  logic         wr_en,
  input  logic [W-1:0] wr_data,
  output logic         full,
  input  logic         rd_en,
  output logic [W-1:0] rd_data,
  output logic         empty
);
  localparam AW = $clog2(D);
  logic [W-1:0] mem [D];
  logic [AW:0]  wp, rp;
  always_ff @(posedge clk) if (wr_en && !full) mem[wp[AW-1:0]] <= wr_data;
  always_ff @(posedge clk or negedge rst_n) begin
    if (!rst_n) begin wp <= '0; rp <= '0; end
    else begin
      if (wr_en && !full)  wp <= wp + 1'b1;
      if (rd_en && !empty) rp <= rp + 1'b1;
    end
  end
  assign rd_data = mem[rp[AW-1:0]];
  assign empty = (wp == rp);
  assign full  = (wp[AW-1:0] == rp[AW-1:0]) && (wp[AW] != rp[AW]);
endmodule

// ---------------------------------------------------------------- 制御FSM
module ctrl_fsm (
  input  logic clk, rst_n,
  input  logic start, stop,
  input  logic beat_last,       // パケット最終ビートの通過
  output logic run,
  output logic [7:0] pkt_cnt
);
  typedef enum logic [1:0] {IDLE, RUN, DRAIN} st_t;
  st_t st;
  always_ff @(posedge clk or negedge rst_n) begin
    if (!rst_n) begin st <= IDLE; pkt_cnt <= '0; end
    else begin
      case (st)
        IDLE:  if (start) begin st <= RUN; pkt_cnt <= '0; end
        RUN:   begin
                 if (beat_last) pkt_cnt <= pkt_cnt + 1'b1;
                 if (stop) st <= DRAIN;
               end
        DRAIN: if (beat_last) st <= IDLE;
        default: st <= IDLE;
      endcase
    end
  end
  assign run = (st != IDLE);
endmodule

// ---------------------------------------------------------------- トップ
module axis_proc #(parameter W = 16) (
  input  logic         clk, rst_n,
  input  logic         start, stop,      // 処理の開始 / 停止要求（1クロックパルス）
  input  logic [7:0]   gain,             // 乗算係数（符号なし）
  input  logic [W-1:0] offset,           // 加算オフセット
  input  logic [W-1:0] s_tdata,          // 入力ストリーム データ
  input  logic         s_tlast, s_tvalid,// 入力ストリーム 最終ビート / 有効
  output logic         s_tready,         // 入力ストリーム 受け入れ可
  output logic [W-1:0] m_tdata,          // 出力ストリーム データ（飽和済み）
  output logic         m_tlast, m_tvalid,// 出力ストリーム 最終ビート / 有効
  input  logic         m_tready,         // 出力ストリーム 受け入れ可
  output logic [7:0]   pkt_cnt           // RUN 中に通過したパケット数
);
  logic [W-1:0] sl_data, dp_data;
  logic sl_last, sl_valid, sl_ready, dp_last, dp_valid;
  logic full, empty, run;
  logic [W:0] fifo_out;

  wire en = !full;              // FIFOが満杯ならパイプラインを止める
  assign sl_ready = en && run;

  axis_slice #(.W(W)) u_slice (
    .clk, .rst_n, .s_data(s_tdata), .s_last(s_tlast), .s_valid(s_tvalid), .s_ready(s_tready),
    .m_data(sl_data), .m_last(sl_last), .m_valid(sl_valid), .m_ready(sl_ready));

  datapath #(.W(W)) u_dp (
    .clk, .rst_n, .en, .in_data(sl_data), .in_last(sl_last), .in_valid(sl_valid && sl_ready),
    .gain, .offset, .out_data(dp_data), .out_last(dp_last), .out_valid(dp_valid));

  sync_fifo #(.W(W+1), .D(16)) u_fifo (
    .clk, .rst_n, .wr_en(dp_valid && en), .wr_data({dp_last, dp_data}), .full,
    .rd_en(m_tready), .rd_data(fifo_out), .empty);

  ctrl_fsm u_ctrl (
    .clk, .rst_n, .start, .stop, .beat_last(dp_valid && dp_last && en),
    .run, .pkt_cnt);

  assign m_tdata  = fifo_out[W-1:0];
  assign m_tlast  = fifo_out[W];
  assign m_tvalid = !empty;
endmodule
