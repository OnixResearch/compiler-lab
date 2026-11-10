# Verilog lane tools: Icarus Verilog, Verilator, and Yosys from the pinned nixpkgs.
#
# Verilator 5.048 ships a pregenerated lexer. On Darwin 26 hosts, its own
# src/flexfix rewrites the lexer signatures to size_t, which disagrees with the
# flex 2.6.4 header. Disabling that rewrite keeps the build reproducible.
{
  pkgs,
}:
rec {
  iverilog = pkgs.iverilog;
  yosys = pkgs.yosys;
  verilator = pkgs.verilator.overrideAttrs (old: {
    postPatch = (old.postPatch or "") + ''
      sed -i 's/if platform.system() == "Darwin":/if False:/' src/flexfix
    '';
  });
  tools = [
    iverilog
    verilator
    yosys
  ];
}
