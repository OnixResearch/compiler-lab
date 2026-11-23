include "array_find.dfy"

method {:test} TestFind() {
  var xs := new int[] [3, 5, 7];
  var i := Find(xs, 5);
  expect i == 1;
  var j := Find(xs, 9);
  expect j == -1;
  var empty := new int[0];
  var k := Find(empty, 1);
  expect k == -1;
}
