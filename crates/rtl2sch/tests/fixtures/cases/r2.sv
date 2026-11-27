module fsm_a (input logic clk, rst_n, go, done, output logic busy, output logic [1:0] ph);
  typedef enum logic [1:0] {S0,S1,S2} st_t; st_t st;
  always_ff @(posedge clk or negedge rst_n) begin
    if (!rst_n) st <= S0; else case (st) S0: if (go) st <= S1; S1: st <= S2; S2: if (done) st <= S0; default: st <= S0; endcase
  end
  assign busy = st != S0; assign ph = st;
endmodule
module ram_u #(parameter AW=3, DW=8) (input logic clk, we, input logic [AW-1:0] wa, ra, input logic [DW-1:0] wd, output logic [DW-1:0] rd);
  logic [DW-1:0] mem [2**AW]; logic [DW-1:0] rd_r;
  always_ff @(posedge clk) begin if (we) mem[wa] <= wd; rd_r <= mem[ra]; end
  assign rd = rd_r;
endmodule
module cons (input logic clk, input logic en, input logic [1:0] ph, input logic [7:0] d, output logic [7:0] q);
  logic [7:0] q_r;
  always_ff @(posedge clk) if (en && ph == 2'd1) q_r <= d + 8'd3;
  assign q = q_r;
endmodule
module r2 (input logic clk, rst_n, go, done, we, input logic [2:0] wa, ra, input logic [7:0] wd, output logic [7:0] q, output logic [7:0] rdo, output logic busy);
  logic b; logic [1:0] ph; logic [7:0] rd;
  fsm_a u_f (.clk, .rst_n, .go, .done, .busy(b), .ph);
  ram_u #(.AW(3),.DW(8)) u_r (.clk, .we(we & b), .wa, .ra, .wd, .rd);
  cons u_c (.clk, .en(b), .ph, .d(rd), .q);
  logic [7:0] t_r;
  always_ff @(posedge clk) if (b) t_r <= rd + wd;
  assign rdo = t_r; assign busy = b & ~done;
endmodule
