{ pkgs }:
[
  pkgs.elan
  pkgs.git
  pkgs.python3
  pkgs.stdenv.cc
]
++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [
  pkgs.bubblewrap
]
