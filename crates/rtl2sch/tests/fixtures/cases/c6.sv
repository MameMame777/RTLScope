// FSM の入力・出力の名前の形：名前の無い入力が !x・(a&b)・比較・深さ 3 以上（?）・XOR（in<i>）になるもの、
// 状態が 5 つ、1 つの (元, 先) に条件が複数あって | でまとまるもの、出力が st==X・st!=X になるもの（st∈{…} と f(st,in) は Yosys がこの形の $fsm を作らないので、fsm.rs の単体の試験で守る）
typedef enum logic [2:0] {IDLE, LOAD, RUN, FLUSH, DONE} st6_t;
module top6(input logic clk, input logic arst_n, input logic a, input logic b, input logic c,
            input logic [3:0] cnt_in, output logic o_load, output logic o_notidle, output logic o_mid, output logic [3:0] q, output logic [3:0] qw);
  st6_t st;
  logic [3:0] r;
  always_ff @(posedge clk or negedge arst_n)
    if (!arst_n) st <= IDLE;
    else case (st)
      IDLE:  if (!a) st <= LOAD;
      LOAD:  if (a && b) st <= RUN;
             else if (cnt_in == 4'd9) st <= FLUSH;
      RUN:   if (cnt_in < 4'd3) st <= RUN;
             else if (!(a && !(b && c))) st <= FLUSH;
             else st <= DONE;
      FLUSH: if (a ^ b) st <= DONE;
      DONE:  st <= IDLE;
      default: st <= IDLE;
    endcase
  assign o_load = (st == LOAD);
  assign o_notidle = (st != IDLE);
  assign o_mid = (st == RUN) | (st == FLUSH);
  always_ff @(posedge clk) r <= cnt_in + {3'b0, o_load};
  logic [3:0] w;
  always_ff @(posedge clk) if (st != DONE) w <= cnt_in;
  assign q = r;
  assign qw = w;
endmodule
