// FSM が 2 つある設計。1 つは同期リセット、もう 1 つは非同期リセット。出力が入力に依存する形（Mealy）を狙う
typedef enum logic [1:0] {P0, P1, P2} pa_t;
typedef enum logic [1:0] {Q0, Q1, Q2} pb_t;
module top7(input logic clk, input logic srst, input logic arst_n, input logic go, input logic stop,
            output logic busy, output logic pulse, output logic [3:0] n);
  pa_t pa;
  pb_t pb;
  always_ff @(posedge clk)
    if (srst) pa <= P0;
    else case (pa)
      P0: if (go) pa <= P1;
      P1: pa <= P2;
      P2: if (stop) pa <= P0;
      default: pa <= P0;
    endcase
  always_ff @(posedge clk or negedge arst_n)
    if (!arst_n) pb <= Q0;
    else case (pb)
      Q0: if (go && !stop) pb <= Q1;
      Q1: pb <= Q2;
      Q2: if (stop) pb <= Q0;
      default: pb <= Q0;
    endcase
  assign busy = (pa != P0);
  always_comb begin
    pulse = 1'b0;
    case (pa)
      P0: if (go) pulse = 1'b1;
      P1: pulse = 1'b0;
      default: pulse = stop;
    endcase
  end
  always_ff @(posedge clk) if (pb == Q1) n <= n + 4'd1;
endmodule
