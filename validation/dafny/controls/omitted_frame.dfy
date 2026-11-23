method Bad(xs: array<int>)
  requires xs.Length > 0
  ensures xs[0] == 0
{
  xs[0] := 1;
}
