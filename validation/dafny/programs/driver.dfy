include "array_find.dfy"

method Main() {
  var xs := new int[] [3, 5, 7];
  var index := Find(xs, 5);
  print index, "\n";
}
