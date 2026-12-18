include "array_find.dfy"

method Main() {
  var found := new int[] [3, 5, 7];
  var i1 := Find(found, 5);
  print i1, "\n";
  var i2 := Find(found, 9);
  print i2, "\n";
  var empty := new int[0];
  var i3 := Find(empty, 1);
  print i3, "\n";
}
