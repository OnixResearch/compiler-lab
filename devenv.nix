{
  config,
  inputs,
  pkgs,
  ...
}:
let
  environment = import ./nix/dev-environment.nix { inherit pkgs; };
  devenvSourceVersion =
    (builtins.fromTOML (builtins.readFile "${inputs.devenv}/../../Cargo.toml"))
    .workspace.package.version;
in
{
  devenv.latestVersion = devenvSourceVersion;
  packages = environment.packages;
  env.COMPILER_LAB_STATE = config.devenv.state;
  enterShell = environment.shellHook;

  tasks."lab:check" = {
    description = "Check format, unit tests, and protocols";
    after = [ "lab:protocols" ];
    exec = ''
      set -euo pipefail
      ${environment.shellHook}
      cargo fmt --all -- --check
      # A recursive list covers nested packages that the shell glob would skip.
      nixfmt --check flake.nix devenv.nix $(find nix -name '*.nix' | sort)
      cargo clippy --locked --all-targets -- -D warnings
      cargo test --locked
      python3 -m unittest discover -s tests -p "test_*.py"
      python3 nix/check-docs.py
    '';
  };

  tasks."lab:protocols" = {
    description = "Check native protocols and captured compiler events";
    exec = ''
      set -euo pipefail
      ${environment.shellHook}
      bash nix/protocols.sh
    '';
  };

  tasks."lab:smoke" = {
    # <!-- ste-disable-next-line semicolon -->
    description = "Compare Rust, C, C++, and Zig.";
    exec = ''
      set -euo pipefail
      ${environment.shellHook}
      cargo run --locked -- run --lane native --cases 4 --timeout-ms 120000
    '';
  };

  enterTest = ''
    set -euo pipefail
    ${environment.shellHook}
    cargo test --locked
    bash nix/protocols.sh
    cargo run --locked -- run --lane native --cases 4 --timeout-ms 120000
  '';
}
