method Find(xs: array<int>, key: int) returns (index: int)
  ensures index == -1 || (0 <= index < xs.Length && xs[index] == key)
  ensures index == -1 ==> forall j :: 0 <= j < xs.Length ==> xs[j] != key
{
  var i := 0;
  while i < xs.Length
    invariant 0 <= i <= xs.Length
    invariant forall j :: 0 <= j < i ==> xs[j] != key
  {
    if xs[i] == key {
      return i;
    }
    i := i + 1;
  }
  return -1;
}
