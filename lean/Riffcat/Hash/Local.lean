/-
Per-node local digests, mirroring `crates/riff-catalog-core/src/hash/local.rs`.

`local_node_digests`: for each requested dimension, a `node.local` record over
the node's key (identity mode only), kind (Structure only), and this dimension's
fields sorted by (name, value).
-/

import Riffcat.Sort
import Riffcat.Schema
import Riffcat.Policy
import Riffcat.Encode

namespace Riffcat
namespace Hash

open Encode

/-- Sort fields by (name, value), matching the Rust `sort_by` on
`(name.as_str(), &value)`. -/
private def fieldLt (a b : Field) : Bool :=
  if decide (a.name.asStr = b.name.asStr) then Value.lt a.value b.value
  else bytesLt a.name.asStr.toUTF8 b.name.asStr.toUTF8

/-- One node's `node.local` digest for a single dimension. -/
def localNodeDigest (policy : HashPolicy) (node : Node) (dimension : Dimension)
    : Except String Digest :=
  digestRecord policy dimension "node.local" fun b =>
    let b := if decide (policy.keys = Keys.bound) then pushNodeKey b node.key else b
    let b := if decide (dimension = Dimension.structure_) then pushStr b node.kind.asStr else b
    let fields := sortArray fieldLt
      (node.fields.filter (fun f => decide (f.dimension = dimension))).toArray
    fields.foldl (fun b f => pushValue (pushStr b f.name.asStr) f.value)
      (pushU32 b (UInt32.ofNat fields.size))

/-- Local digests for one node across all requested dimensions, as an
association list keyed by dimension (in `dimensions` order, which is the
canonical `Dimension` order). -/
def localNodeDigests (policy : HashPolicy) (node : Node) (dimensions : List Dimension)
    : Except String (List (Dimension × Digest)) :=
  dimensions.mapM (fun d => do
    let dig ← localNodeDigest policy node d
    return (d, dig))

end Hash
end Riffcat
