method Reach(adj: seq<seq<bool>>) returns (r: array<bool>)
  requires |adj| == 3
  requires forall i :: 0 <= i < 3 ==> |adj[i]| == 3
  ensures r.Length == 3
  ensures r[0]
  ensures r[1] == (adj[0][1] || (adj[0][2] && adj[2][1]))
  ensures r[2] == (adj[0][2] || (adj[0][1] && adj[1][2]))
{
  r := new bool[3](_ => false);
  r[0] := true;
  if adj[0][1] { r[1] := true; }
  if adj[0][2] { r[2] := true; }
  if adj[0][1] && adj[1][2] { r[2] := true; }
  if adj[0][2] && adj[2][1] { r[1] := true; }
}
