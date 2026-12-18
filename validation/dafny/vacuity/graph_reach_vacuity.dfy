lemma GraphReachVacuity(adj: seq<seq<bool>>, r: array<bool>)
  requires |adj| == 3
  requires forall i :: 0 <= i < 3 ==> |adj[i]| == 3
  ensures r.Length == 3
  ensures r[0]
  ensures r[1] == (adj[0][1] || (adj[0][2] && adj[2][1]))
  ensures r[2] == (adj[0][2] || (adj[0][1] && adj[1][2]))
{}
