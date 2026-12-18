# CHICKEN Scheme for the CHICKEN lane.
#
# `csc` translates the emitted source to C and then to a native binary.
# `csi` interprets the same source without a C stage.
{
  pkgs,
}:
rec {
  chicken = pkgs.chicken;
  tools = [ chicken ];
}
