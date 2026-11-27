// Correct SystemVerilog that sv-parser 0.13.5 rejects as a syntax error.
// Its packrat memo table is capped at 1024 entries and ignores the left-
// recursion flags a result depended on, so whether this parses depends on what
// was evicted. See `tests/packrat_cache.rs`.
module packrat_cache_comparisons;
    localparam bit P = a < 1 || (b % 2) != 0 || c > 4 || d < 1 || e > 4;
endmodule
