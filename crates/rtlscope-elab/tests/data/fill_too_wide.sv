// A value that does not fit the 64 bits the evaluator carries is an error, not a wrong number.
module fill_too_wide (
    input  logic clk,
    output logic q
);
    localparam logic [64:0] W65 = '1;
    localparam logic [7:0][7:0] MULTI64 = '1;
    localparam logic [7:0][8:0] MULTI72 = '1;
    always_ff @(posedge clk) q <= 1'b0;
endmodule
