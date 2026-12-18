/-
Indexed view of a graph, mirroring `crates/riff-catalog-core/src/hash/view.rs`.

INVARIANT (I5): no `u32` id ever enters a hash payload. Ids order traversal;
digests and (in identity mode) canonical keys order payloads.

`build`:
  - nodes sorted by canonical key, ids assigned in that order;
  - children per parent, each sorted by (ordinal, label, child-id);
  - recursive edges = children (role "child", real ordinal) then Dependency
    edges (role "dependency", ordinal 0), in that construction order;
  - recursive_succ per node, sorted ascending and deduped.
-/

import Riffcat.Core
import Riffcat.Sort
import Riffcat.Schema

namespace Riffcat
namespace View

/-- A child edge in id space (label/ordinal kept for payload-time ordering). -/
structure ChildRef where
  label : String
  ordinal : UInt32
  child : UInt32
deriving Inhabited

/-- A recursive edge: a child edge or a Dependency edge, in id space. -/
structure RecEdge where
  role : String
  label : String
  ordinal : UInt32
  src : UInt32
  dst : UInt32
deriving Inhabited

/-- The indexed view: parallel arrays indexed by `u32` node id. -/
structure IndexedGraph where
  keys : Array NodeKey
  nodes : Array Node
  children : Array (Array ChildRef)
  recursive : Array RecEdge
  recursiveSucc : Array (Array UInt32)
deriving Inhabited

def IndexedGraph.len (v : IndexedGraph) : Nat := v.keys.size
def IndexedGraph.key (v : IndexedGraph) (id : Nat) : NodeKey := v.keys[id]!
def IndexedGraph.node (v : IndexedGraph) (id : Nat) : Node := v.nodes[id]!

/-- Id of a key (linear scan over canonical keys, matching the BTreeMap lookup
semantics; graphs are small). -/
def IndexedGraph.idOf (v : IndexedGraph) (k : NodeKey) : Option UInt32 :=
  let kb := k.canonicalKeyBytes
  ((List.range v.keys.size).find? (fun i => v.keys[i]!.canonicalKeyBytes == kb)).map
    UInt32.ofNat

/-- Sort by canonical key (Rust `sort_by_key(canonical_key)`, a stable sort over
distinct keys). Strings compare by their UTF-8 bytes, as Rust compares `str`. -/
private def sortNodesByKey (nodes : List Node) : Array Node :=
  sortArray (fun a b => bytesLt a.key.canonicalKeyBytes b.key.canonicalKeyBytes) nodes.toArray

/-- Child traversal order: (ordinal, label) then child id. -/
private def childLt (a b : ChildRef) : Bool :=
  if decide (a.ordinal = b.ordinal) then
    if decide (a.label = b.label) then decide (a.child < b.child)
    else bytesLt a.label.toUTF8 b.label.toUTF8
  else decide (a.ordinal < b.ordinal)

/-- Ascending u32 sort + dedup of a successor list. -/
private def sortDedup (xs : Array UInt32) : Array UInt32 :=
  (sortArray (fun a b => decide (a < b)) xs).foldl
    (fun out x =>
      match out.back? with
      | none => out.push x
      | some last => if decide (last = x) then out else out.push x) #[]

def build (g : Graph) : IndexedGraph :=
  let nodes := sortNodesByKey g.nodes
  let keys := amap (fun n => n.key) nodes
  let n := keys.size
  let keyBytes := amap (fun k => k.canonicalKeyBytes) keys
  -- id lookup helper over the sorted keys.
  let idOf (k : NodeKey) : UInt32 :=
    let kb := k.canonicalKeyBytes
    match (List.range n).find? (fun i => keyBytes[i]! == kb) with
    | some i => UInt32.ofNat i
    | none => 0  -- unreachable on a validated graph
  -- children per parent
  let unsorted : Array (Array ChildRef) :=
    g.children.foldl (fun children c =>
      let p := (idOf c.parent).toNat
      let cref : ChildRef :=
        { label := c.label.asStr, ordinal := c.ordinal, child := idOf c.child }
      children.set! p (children[p]!.push cref)) (Array.replicate n #[])
  let children := amap (fun list => sortArray childLt list) unsorted
  -- recursive edges: children first (role "child"), then Dependency edges.
  let childEdges : Array RecEdge :=
    (List.range n).foldl (fun recursive parent =>
      children[parent]!.foldl (fun recursive c =>
        recursive.push {
          role := "child", label := c.label, ordinal := c.ordinal,
          src := UInt32.ofNat parent, dst := c.child }) recursive) #[]
  let recursive : Array RecEdge :=
    g.edges.foldl (fun recursive e =>
      if e.role.isRecursive then
        recursive.push {
          role := "dependency", label := e.label.asStr, ordinal := 0,
          src := idOf e.source, dst := idOf e.target }
      else recursive) childEdges
  -- recursive successor lists, sorted + deduped.
  let succ : Array (Array UInt32) :=
    recursive.foldl (fun succ e =>
      let s := e.src.toNat
      succ.set! s (succ[s]!.push e.dst)) (Array.replicate n #[])
  { keys := keys
    nodes := nodes
    children := children
    recursive := recursive
    recursiveSucc := amap sortDedup succ }

end View
end Riffcat
