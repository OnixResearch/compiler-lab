# Check two protocol branches through Lattice

## Why

The [protocol correspondence receipt](../../../validation/protocol_correspondence/receipt.json) records no Trellis artifacts, Choregraph conversion, or Lattice execution. [Compiler Lab #187](https://github.com/OnixResearch/compiler-lab/issues/187) defines the intended comparison. A valid bundle digest alone cannot show whether each receiver gets its message.

## What Changes

Check one finite three-role protocol with two branch choices. Compare the global contract with the projected local protocols, then check the actual Lattice session for each branch. Save a trace that a maintainer can replay.

## Impact

Trellis owns projection. [Choregraph](https://github.com/OnixResearch/choregraph) owns source conversion and canonical protocol artifacts. [Lattice](https://github.com/OnixResearch/lattice) owns intake and execution. Compiler-lab checks correspondence without replacing those interfaces.

## Out of Scope

Use a bounded local session with explicit fixture authority. No production dispatch, unbounded liveness proof, or claim about payload bytes that the adapter does not observe.
