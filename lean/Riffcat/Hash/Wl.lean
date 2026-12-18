/-
Weisfeiler-Leman color refinement inside one SCC, mirroring
`crates/riff-catalog-core/src/hash/wl.rs`.

`refine`: from an initial color per member (its per-dimension local-derived
digest), refine to a fixpoint. The signature per member is a `wl.signature`
record over the member's own color, its sorted outgoing edge records, and its
sorted incoming edge records. Round cap is |members| (the partition only ever
splits). Stop when the distinct-class count is stable.

`component_digest`: a `wl.component` record over the member count, the sorted
multiset of final colors (duplicates kept), and the byte-sorted quotient edge
multiset over the final colors.

Colors keyed by `u32` id are held as association lists (the components are
small); `colorOf` mirrors the `&color[&id]` lookups, which only fail on a logic
bug in Rust.
-/

import Riffcat.Core
import Riffcat.Sort
import Riffcat.Schema
import Riffcat.Policy
import Riffcat.Encode
import Riffcat.Hash.Types

namespace Riffcat
namespace Hash

open Encode

/-- An internal edge of a component, in id space. -/
structure InternalEdge where
  role : String
  label : String
  ordinal : UInt32
  src : UInt32
  dst : UInt32
deriving Inhabited

/-- A color map keyed by node id. -/
abbrev ColorMap := List (UInt32 × Digest)

def ColorMap.get (m : ColorMap) (id : UInt32) : Digest :=
  match m.find? (fun (k, _) => decide (k = id)) with
  | some (_, d) => d
  | none => ⟨ByteArray.empty⟩

/-- Number of distinct colors (distinct digests). -/
private def distinctCount (m : ColorMap) : Nat :=
  countDistinct (m.map (fun (_, d) => d.bytes))

/-- The edge record fed into a WL signature: role, label, ordinal, neighbor
color. -/
private def edgeRecord (edge : InternalEdge) (neighborColor : Digest) : ByteArray :=
  let r := empty
  let r := pushStr r edge.role
  let r := pushStr r edge.label
  let r := pushU32 r edge.ordinal
  pushDigest r neighborColor

/-- One refinement round: recompute every member's color from its current color
plus sorted out/in edge records. -/
private def refineRound (policy : HashPolicy) (dimension : Dimension)
    (members : Array UInt32) (internal : Array InternalEdge) (color : ColorMap)
    : Except String ColorMap :=
  members.foldlM (fun (next : ColorMap) member => do
    let outRecords : List ByteArray :=
      (internal.filter (fun edge => decide (edge.src = member))).toList.map
        (fun edge => edgeRecord edge (color.get edge.dst))
    let inRecords : List ByteArray :=
      (internal.filter (fun edge => decide (edge.dst = member))).toList.map
        (fun edge => edgeRecord edge (color.get edge.src))
    let dig ← digestRecord policy dimension "wl.signature" fun b =>
      let b := pushDigest b (color.get member)
      let b := pushSortedRecords b outRecords
      pushSortedRecords b inRecords
    return next ++ [(member, dig)]) []

/-- Refine colors to a fixpoint (round cap |members|). -/
def refine (policy : HashPolicy) (dimension : Dimension)
    (members : Array UInt32) (internal : Array InternalEdge) (init : ColorMap)
    : Except String ColorMap :=
  let rec loop (color : ColorMap) (classes : Nat) (fuel : Nat) : Except String ColorMap :=
    match fuel with
    | 0 => .ok color
    | fuel + 1 =>
      match refineRound policy dimension members internal color with
      | .error e => .error e
      | .ok next =>
        let nextClasses := distinctCount next
        if nextClasses == classes then
          .ok next
        else
          loop next nextClasses fuel
  loop init (distinctCount init) members.size

/-- Digest of one component: member count, the sorted multiset of final colors
(duplicates kept), and the byte-sorted quotient edge multiset over colors. -/
def componentDigest (policy : HashPolicy) (dimension : Dimension)
    (members : Array UInt32) (internal : Array InternalEdge) (color : ColorMap)
    : Except String Digest :=
  let colors := sortArray (fun a b => bytesLt a.bytes b.bytes)
    (amap (fun m => color.get m) members)
  digestRecord policy dimension "wl.component" fun b =>
    let b := pushU32 b (UInt32.ofNat members.size)
    let b := colors.foldl (fun b d => pushDigest b d) b
    let records : List ByteArray := internal.toList.map (fun edge =>
      let r := empty
      let r := pushStr r edge.role
      let r := pushStr r edge.label
      let r := pushU32 r edge.ordinal
      let r := pushDigest r (color.get edge.src)
      pushDigest r (color.get edge.dst))
    pushSortedRecords b records

end Hash
end Riffcat
