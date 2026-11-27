// `'0` / `'1` as a localparam value: the declared width gives them one.
module fill_localparam #(
    parameter logic [3:0] H_ZERO = '0,
    parameter logic [3:0] H_ONES = '1
) (
    input  logic       clk,
    output logic [3:0] q
);
    localparam int W = 4;
    localparam logic [W-1:0] ZERO = '0;
    localparam logic [W-1:0] ONES = '1;
    always_ff @(posedge clk) q <= ONES;
endmodule
