/-
Order-independent merkle roots over digest sets, mirroring
`crates/riff-catalog-core/src/root.rs` (`set_root`).

Construction, as in Rust:
1. The leaves are a set: duplicates collapse and the input order is forgotten.
2. Sort ascending by the raw digest bytes (`bytesLt`, Rust's `Ord for Digest`).
3. Wrap each leaf as `meta("riffcat.root.leaf", digest)`.
4. Reduce pairwise, left to right, with `meta("riffcat.root.node", left, right)`;
   an unpaired trailing node is promoted unchanged, never duplicated.
5. The empty set has the root `meta("riffcat.root.empty")`.

Rust loops `while level.len() > 1`. A level of `n ≥ 2` nodes has `⌈n/2⌉ < n`
nodes above it, so the loop ends within `n` rounds, and `n` is the fuel here.
The vectors in `golden/support-vectors.json` compare the result with the Rust
roots.
-/

import Riffcat.Core
import Riffcat.Sort
import Riffcat.Schema
import Riffcat.Encode

namespace Riffcat

open Encode

/-- The sorted list `xs` without adjacent repeats. In a sorted list equal digests
are adjacent, so this is the set of its members. -/
def dedupSorted (xs : List Digest) : List Digest :=
  (xs.foldl (fun (acc : List Digest) x =>
    match acc with
    | [] => [x]
    | y :: rest => if y == x then y :: rest else x :: y :: rest) []).reverse

/-- `meta("riffcat.root.leaf", digest)`. -/
def rootLeaf (leaf : Digest) : Digest :=
  digestMeta "riffcat.root.leaf" fun b => pushDigest b leaf

/-- `meta("riffcat.root.node", left, right)`. -/
def rootNode (left right : Digest) : Digest :=
  digestMeta "riffcat.root.node" fun b => pushDigest (pushDigest b left) right

/-- One level up: hash the nodes in pairs from the left; an odd last node is
promoted unchanged (Rust `level.chunks(2)`). -/
def rootLevel : List Digest → List Digest
  | [] => []
  | [x] => [x]
  | l :: r :: rest => rootNode l r :: rootLevel rest

/-- Reduce levels until one node is left (Rust `while level.len() > 1`), with
`fuel` rounds at most. -/
def rootReduce : Nat → List Digest → List Digest
  | 0, level => level
  | fuel + 1, level =>
    match level with
    | [] => []
    | [x] => [x]
    | l :: r :: rest => rootReduce fuel (rootLevel (l :: r :: rest))

/-- The root of the empty set, `meta("riffcat.root.empty")`. -/
def rootEmpty : Digest := digestMeta "riffcat.root.empty" fun b => b

/-- Mirrors `set_root`: the canonical order-independent merkle root of a set of
digests. -/
def setRoot (leaves : List Digest) : Digest :=
  let sorted := dedupSorted (sortArray (fun a b => bytesLt a.bytes b.bytes) leaves.toArray).toList
  match sorted with
  | [] => rootEmpty
  | first :: rest =>
    match rootReduce (rest.length + 1) ((first :: rest).map rootLeaf) with
    | [] => rootEmpty  -- not reached: a non-empty level never reduces to nothing
    | root :: _ => root

end Riffcat
