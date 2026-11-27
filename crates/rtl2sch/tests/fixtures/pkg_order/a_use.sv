import y_pkg::*;
import z_pkg::*;

module a_use (input logic clk, input logic [WIDTH-1:0] d, output logic [WIDTH-1:0] o);
    logic [WIDTH-1:0] q;
    always_ff @(posedge clk) q <= d + OFFSET[WIDTH-1:0];
    assign o = q;
endmodule
