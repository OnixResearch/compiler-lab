include "graph_reach.dfy"

method {:test} TestReach() {
  var connected := Reach([[false, true, false], [false, false, true], [false, false, false]]);
  expect connected[0] && connected[1] && connected[2];
  var isolated := Reach([[false, false, false], [false, false, false], [false, false, false]]);
  expect isolated[0] && !isolated[1] && !isolated[2];
}
