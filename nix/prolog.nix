# Three independent Prolog engines for the Prolog lane.
#
# SWI-Prolog, Scryer Prolog and Trealla share no implementation.
# Agreement between them is independent evidence for one generated program.
{
  pkgs,
}:
rec {
  swipl = pkgs.swi-prolog;
  scryer = pkgs.scryer-prolog;
  trealla = pkgs.trealla;
  tools = [
    swipl
    scryer
    trealla
  ];
}
