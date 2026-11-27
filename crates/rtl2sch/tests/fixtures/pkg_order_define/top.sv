import p_pkg::*;

module top (input logic clk, input logic [X-1:0] d, output logic [X-1:0] o);
    always_ff @(posedge clk) o <= d;
endmodule
