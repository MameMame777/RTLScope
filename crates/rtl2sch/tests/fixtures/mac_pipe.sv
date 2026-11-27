// サンプル: FSM制御つき 積和(MAC)パイプライン
// 機能は (* func = "..." *) 属性で指定する。未指定ならインスタンス名で分類する。
module mul_stage #(parameter W = 8) (
  input  logic           clk,
  input  logic [W-1:0]   a, b,
  output logic [2*W-1:0] p
);
  // 属性なし → インスタンス名 "u_mul" が機能名になる
  logic [2*W-1:0] prod_r;
  always_ff @(posedge clk) prod_r <= a * b;
  assign p = prod_r;
endmodule

module mac_pipe #(parameter W = 8, parameter N = 4) (
  input  logic          clk, rst_n,
  input  logic          start,
  input  logic          in_valid,
  input  logic [W-1:0]  in_a, in_b,
  output logic          out_valid,
  output logic [2*W+3:0] out_data
);
  // ---- 入力取り込み ----
  (* func = "input" *) logic [W-1:0] a_r, b_r;
  always_ff @(posedge clk) begin
    a_r <= in_a;
    b_r <= in_b;
  end

  // ---- 乗算（サブモジュール） ----
  logic [2*W-1:0] prod;
  mul_stage #(.W(W)) u_mul (.clk(clk), .a(a_r), .b(b_r), .p(prod));

  // ---- 制御 FSM ----
  typedef enum logic [1:0] {IDLE, RUN, DONE} st_t;
  (* func = "ctrl" *) st_t  state;
  (* func = "ctrl" *) logic [2:0] cnt;
  (* func = "ctrl" *) logic v1, v2, v3;
  always_ff @(posedge clk or negedge rst_n) begin
    if (!rst_n) begin
      state <= IDLE; cnt <= '0;
    end else begin
      case (state)
        IDLE: if (start) begin state <= RUN; cnt <= '0; end
        RUN : if (v2) begin
                cnt <= cnt + 1'b1;
                if (cnt == N-1) state <= DONE;
              end
        DONE: state <= IDLE;
        default: state <= IDLE;
      endcase
    end
  end
  always_ff @(posedge clk) begin
    v1 <= in_valid;
    v2 <= v1;
    v3 <= v2 && (state == RUN) && (cnt == N-1);
  end

  // ---- 累算（自己ループあり） ----
  (* func = "acc" *) logic [2*W+3:0] acc_r;
  always_ff @(posedge clk) begin
    if (state == IDLE)      acc_r <= '0;
    else if (v2)            acc_r <= acc_r + prod;
  end

  // ---- 出力 ----
  (* func = "output" *) logic [2*W+3:0] out_r;
  (* func = "output" *) logic           ov_r;
  always_ff @(posedge clk) begin
    out_r <= acc_r;
    ov_r  <= v3;
  end
  assign out_data  = out_r;
  assign out_valid = ov_r;
endmodule
