lemma ArrayFindVacuity(index: int, xs: array<int>, key: int)
  ensures index == -1 || (0 <= index < xs.Length && xs[index] == key)
  ensures index == -1 ==> forall j :: 0 <= j < xs.Length ==> xs[j] != key
{}
