// ties in lane votes / consumers; comb feeding two FFs at different stages; fsm enum; sync-reset with active-low
typedef enum logic [1:0] {A, B, C} st_t;
module sub(input logic clk, input logic [7:0] i, output logic [7:0] o);
  logic [7:0] s1, s2;
  always_ff @(posedge clk) begin s1 <= i; s2 <= s1 + 8'd1; end
  assign o = s2;
endmodule
module top2(input logic clk, input logic srst_n, input logic [7:0] i, input logic go, output logic [7:0] o, output logic [7:0] o2, output logic busy);
  st_t st;
  logic [7:0] w;
  sub u_a(.clk(clk), .i(i), .o(w));
  sub u_b(.clk(clk), .i(w ^ i), .o(o2));
  logic [7:0] f1, f2;
  always_ff @(posedge clk) begin
    f1 <= (i & w) | (w ^ 8'h0f);
    f2 <= f1 + (i & w);
  end
  assign o = f2;
  always_ff @(posedge clk) begin
    if (!srst_n) st <= A;
    else case (st)
      A: if (go) st <= B;
      B: st <= C;
      C: st <= A;
      default: st <= A;
    endcase
  end
  assign busy = (st != A);
endmodule
