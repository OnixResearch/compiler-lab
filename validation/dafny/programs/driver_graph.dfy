include "graph_reach.dfy"

method Main() {
  var adj := [[false, true, false], [false, false, true], [false, false, false]];
  var r := Reach(adj);
  print r[0], " ", r[1], " ", r[2], "\n";
}
