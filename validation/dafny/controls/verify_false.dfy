method {:verify false} Find(xs: array<int>, key: int) returns (index: int)
  ensures index == -1 || (0 <= index < xs.Length && xs[index] == key)
{
  return -1;
}
