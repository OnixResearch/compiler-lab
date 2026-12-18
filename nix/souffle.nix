# Souffle with a 64-bit unsigned domain.
#
# The stock nixpkgs build keeps SOUFFLE_DOMAIN_64BIT off, so RamUnsigned is 32 bits.
# That build cannot hold a compiler-lab model word.
# The override turns the 64-bit domain on and leaves every other flag unchanged.
{
  pkgs,
}:
rec {
  souffle = pkgs.souffle.overrideAttrs (old: {
    cmakeFlags = (old.cmakeFlags or [ ]) ++ [ "-DSOUFFLE_DOMAIN_64BIT=ON" ];
  });
  tools = [ souffle ];
}
