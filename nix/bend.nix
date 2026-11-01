{ pkgs }:
let
  # <!-- ste-disable-next-line semicolon sentence-length -->
  source = pkgs.fetchzip {
    # <!-- ste-disable-next-line semicolon -->
    url = "https://github.com/bendlang/bend/archive/9e8d7b7958ebb3bb72464dfb6b6b5f06949fbcad.tar.gz";
    # <!-- ste-disable-next-line semicolon -->
    hash = "sha256-rTg5BFqlaLGyryf/LU9hMKYWasracJVv6X6HjtP9Da4=";
    # <!-- ste-disable-next-line semicolon -->
  };

  outputs = (import "${source}/flake.nix").outputs {
    # <!-- ste-disable-next-line semicolon -->
    self = { };

    nixpkgs = {
      # <!-- ste-disable-next-line semicolon -->
      outPath = pkgs.path;
      # <!-- ste-disable-next-line semicolon -->
      inherit (pkgs) lib;
      # <!-- ste-disable-next-line semicolon -->
    };
    # <!-- ste-disable-next-line semicolon -->
  };
in
outputs.packages.${pkgs.stdenv.hostPlatform.system}.default
