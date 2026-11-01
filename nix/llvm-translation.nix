# <!-- ste-disable semicolon sentence-length paragraph-length -->
{ pkgs }:
let
  llvm = pkgs.llvmPackages_21;
  revision = "913e1556032ee70a9ebf147b5a0c7e10086b7490";
  alive2 = (pkgs.alive2.override { llvm = llvm.llvm; }).overrideAttrs (old: {
    pname = "compiler-lab-alive2-llvm21";
    version = revision;
    src = pkgs.fetchFromGitHub {
      owner = "AliveToolkit";
      repo = "alive2";
      rev = revision;
      hash = "sha256-LL6/Epn6iHQJGKb8PX+U6zvXK/WTlvOIJPr6JuGRsSU=";
    };
    postPatch = old.postPatch + ''
      substituteInPlace CMakeLists.txt \
        --replace-fail 'COMMAND "''${GIT_EXECUTABLE}" describe --tags --dirty --always' \
          'COMMAND "''${CMAKE_COMMAND}" -E echo "${revision}"'
    '';
    doCheck = false;
  });
  rust = pkgs.rust-bin.stable."1.92.0".minimal;
  tools = pkgs.symlinkJoin {
    name = "compiler-lab-llvm-translation-tools";
    paths = [
      alive2
      llvm.clang
      llvm.llvm
      rust
    ];
  };
in
{
  inherit alive2 rust tools;
  clang = llvm.clang;
}
# <!-- ste-enable semicolon sentence-length paragraph-length -->
