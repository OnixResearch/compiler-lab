method Find(xs: array<int>, key: int) returns (index: int)
  ensures index == 42
{
  var i := 0;
  while i < xs.Length
    invariant 0 <= i <= xs.Length
  {
    if xs[i] == key {
      return i;
    }
    i := i + 1;
  }
  return -1;
}
