/-
CondenseScc orchestration, mirroring
`crates/riff-catalog-core/src/hash/condensed.rs`.

Tarjan condensation, WL refinement per component, condensation-DAG folding, and
per-node component-context digests. Components are processed in Tarjan emission
order (every component a member reaches is finished first), so a member's
outgoing cross-component edges can be folded into its WL initial color
(`wl.init`). Cross-incoming edges stay out (context, not content, invariant I3).

The per-component results (`member_colors`, `component_tree`) accumulate as we
walk emission order, exactly as in Rust; `cross_edge_record` reads the already
computed successor-component fold and target-member color.
-/

import Riffcat.Core
import Riffcat.Sort
import Riffcat.Hash.View
import Riffcat.Hash.Types
import Riffcat.Hash.Scc
import Riffcat.Hash.Wl
import Riffcat.Policy
import Riffcat.Encode

namespace Riffcat
namespace Hash

open Encode View

/-- A component's per-dimension member colors: dimension -> (member id -> color).
Held as an association list keyed by dimension (canonical order). -/
private abbrev PerDimColors := List (Dimension × ColorMap)

private def PerDimColors.get (m : PerDimColors) (d : Dimension) : ColorMap :=
  match m.find? (fun (k, _) => decide (k = d)) with
  | some (_, c) => c
  | none => []

/-- A reporting `ComponentHash`, mirroring the Rust struct (only the fields the
golden vectors and the structural spec exercise). -/
structure ComponentHash where
  componentIndex : UInt32
  members : Array NodeKey
  digests : DimDigests
deriving Inhabited

/-- One edge of the condensation: a child or Dependency edge whose ends lie in
different components. Mirrors `ComponentEdge`; the role is the name it is hashed
under. -/
structure ComponentEdge where
  role : String
  label : String
  ordinal : UInt32
  source : NodeKey
  target : NodeKey
  fromComp : Nat
  toComp : Nat
deriving Inhabited

/-- What the fold returns, mirroring `Condensed`: the per-node final digests, the
components, the edges between them, and the component of each node (by id). -/
structure Condensed where
  nodes : Array DimDigests
  components : Array ComponentHash
  componentEdges : Array ComponentEdge
  componentOf : Array Nat

/-- Order two strings as Rust orders `str`: by their UTF-8 bytes. -/
private def strOrd (a b : String) : Ordering :=
  if bytesLt a.toUTF8 b.toUTF8 then Ordering.lt
  else if bytesLt b.toUTF8 a.toUTF8 then Ordering.gt
  else Ordering.eq

/-- The order the condensation edges are kept in: by source component, target
component, source id, target id, role, label, then ordinal. Each key decides
unless it ties, in which case the next one does. -/
private def edgeOrder (compOf : Array Nat) (a b : RecEdge) : Ordering :=
  match compare compOf[a.src.toNat]! compOf[b.src.toNat]! with
  | Ordering.lt => Ordering.lt
  | Ordering.gt => Ordering.gt
  | Ordering.eq =>
  match compare compOf[a.dst.toNat]! compOf[b.dst.toNat]! with
  | Ordering.lt => Ordering.lt
  | Ordering.gt => Ordering.gt
  | Ordering.eq =>
  match compare a.src b.src with
  | Ordering.lt => Ordering.lt
  | Ordering.gt => Ordering.gt
  | Ordering.eq =>
  match compare a.dst b.dst with
  | Ordering.lt => Ordering.lt
  | Ordering.gt => Ordering.gt
  | Ordering.eq =>
  match strOrd a.role b.role with
  | Ordering.lt => Ordering.lt
  | Ordering.gt => Ordering.gt
  | Ordering.eq =>
  match strOrd a.label b.label with
  | Ordering.lt => Ordering.lt
  | Ordering.gt => Ordering.gt
  | Ordering.eq => compare a.ordinal b.ordinal

/-- Record for one outgoing cross-component edge: role, label, ordinal, then the
target component's fold and the target member's color. -/
private def crossEdgeRecord (edge : InternalEdge) (targetTree targetColor : Digest) : ByteArray :=
  let r := empty
  let r := pushStr r edge.role
  let r := pushStr r edge.label
  let r := pushU32 r edge.ordinal
  let r := pushDigest r targetTree
  pushDigest r targetColor

/-- Accumulator across components processed in emission order. -/
private structure CondAccum where
  memberColors : Array PerDimColors      -- per component index
  wlComponent : Array DimDigests
  componentTree : Array DimDigests

/-- Each outgoing cross-component edge of a member as a record, for the member's
`wl.init` digest and the component's `component.tree` digest. -/
private def crossRecord (acc : CondAccum) (compOf : Array Nat) (dimension : Dimension)
    (edge : InternalEdge) : ByteArray :=
  let targetComp := compOf[edge.dst.toNat]!
  let targetTree := (acc.componentTree[targetComp]!).getD dimension
  let targetColor := ((acc.memberColors[targetComp]!).get dimension).get edge.dst
  crossEdgeRecord edge targetTree targetColor

/-- One component, for every dimension: the per-dimension member colors, the
`wl.component` digests and the `component.tree` digests. -/
private def processComponent (policy : HashPolicy) (dimensions : List Dimension)
    (localDigs : Array DimDigests) (compOf : Array Nat) (members : Array UInt32)
    (internal : Array InternalEdge) (crossByComponent : Array InternalEdge)
    (crossByMember : Array (Array InternalEdge)) (acc : CondAccum)
    : Except String CondAccum := do
  let (perDim, component, tree) ←
    dimensions.foldlM (fun (st : PerDimColors × DimDigests × DimDigests) dimension => do
      let (perDim, component, tree) := st
      -- wl.init per member: local digest + sorted outgoing cross-edge records
      let init ← members.foldlM (fun (init : ColorMap) member => do
        let records : List ByteArray :=
          (crossByMember[member.toNat]!).toList.map (crossRecord acc compOf dimension)
        let dig ← digestRecord policy dimension "wl.init" fun b =>
          let b := pushDigest b ((localDigs[member.toNat]!).getD dimension)
          pushSortedRecords b records
        return init ++ [(member, dig)]) []
      let colors ← refine policy dimension members internal init
      let compDig ← componentDigest policy dimension members internal colors
      -- component.tree: own component digest + cross-edge records over final colors
      let records : List ByteArray := crossByComponent.toList.map (fun edge =>
        -- prepend the source member's final color
        pushDigest empty (colors.get edge.src) ++ crossRecord acc compOf dimension edge)
      let treeDig ← digestRecord policy dimension "component.tree" fun b =>
        let b := pushDigest b compDig
        pushSortedRecords b records
      return (perDim ++ [(dimension, colors)], component ++ [(dimension, compDig)],
              tree ++ [(dimension, treeDig)])) ([], [], [])
  return { memberColors := acc.memberColors.push perDim
           wlComponent := acc.wlComponent.push component
           componentTree := acc.componentTree.push tree }

def condensedDigests (policy : HashPolicy) (v : IndexedGraph) (dimensions : List Dimension)
    (localDigs : Array DimDigests)
    : Except String Condensed := do
  let components := stronglyConnectedComponents v.recursiveSucc
  let nComp := components.size
  let nNodes := v.len
  -- comp_of[node id] = component index
  let compOf : Array Nat :=
    (List.range nComp).foldl (fun compOf ci =>
      components[ci]!.foldl (fun compOf member => compOf.set! member.toNat ci) compOf)
      (Array.replicate nNodes 0)
  -- partition recursive edges: inside a component, leaving a component (by
  -- component), leaving a component (by member)
  let asInternal (edge : RecEdge) : InternalEdge :=
    { role := edge.role, label := edge.label, ordinal := edge.ordinal,
      src := edge.src, dst := edge.dst }
  let internal : Array (Array InternalEdge) :=
    v.recursive.foldl (fun internal edge =>
      let sc := compOf[edge.src.toNat]!
      if sc == compOf[edge.dst.toNat]! then internal.set! sc (internal[sc]!.push (asInternal edge))
      else internal) (Array.replicate nComp #[])
  let crossByComponent : Array (Array InternalEdge) :=
    v.recursive.foldl (fun cross edge =>
      let sc := compOf[edge.src.toNat]!
      if sc == compOf[edge.dst.toNat]! then cross
      else cross.set! sc (cross[sc]!.push (asInternal edge))) (Array.replicate nComp #[])
  let crossByMember : Array (Array InternalEdge) :=
    v.recursive.foldl (fun cross edge =>
      if compOf[edge.src.toNat]! == compOf[edge.dst.toNat]! then cross
      else cross.set! edge.src.toNat (cross[edge.src.toNat]!.push (asInternal edge)))
      (Array.replicate nNodes #[])

  -- process components in emission order, accumulating colors / trees
  let acc ← (List.range nComp).foldlM (fun acc ci =>
    processComponent policy dimensions localDigs compOf components[ci]! internal[ci]!
      crossByComponent[ci]! crossByMember acc)
    { memberColors := #[], wlComponent := #[], componentTree := #[] }

  -- per-node final digests: node.component_context
  let nodeFinal ← (List.range nNodes).foldlM (fun (nodeFinal : Array DimDigests) id => do
    let ci := compOf[id]!
    let digests ← dimensions.foldlM (fun (digests : DimDigests) dimension => do
      let dig ← digestRecord policy dimension "node.component_context" fun b =>
        let b := if decide (policy.keys = Keys.bound) then pushNodeKey b (v.key id) else b
        let b := pushDigest b ((localDigs[id]!).getD dimension)
        let b := pushDigest b (((acc.memberColors[ci]!).get dimension).get (UInt32.ofNat id))
        pushDigest b ((acc.componentTree[ci]!).getD dimension)
      return digests ++ [(dimension, dig)]) []
    return nodeFinal.push digests) #[]

  -- reporting component hashes
  let componentHashes : Array ComponentHash :=
    (List.range nComp).foldl (fun hashes ci =>
      hashes.push {
        componentIndex := UInt32.ofNat ci
        members := amap (fun m => v.key m.toNat) components[ci]!
        digests := acc.componentTree[ci]! }) #[]

  -- the condensation DAG: the recursive edges whose ends lie in different
  -- components. Nothing here is hashed.
  let cross := v.recursive.filter (fun e => compOf[e.src.toNat]! != compOf[e.dst.toNat]!)
  let sorted := sortArray (fun a b =>
    match edgeOrder compOf a b with
    | Ordering.lt => true
    | Ordering.eq => false
    | Ordering.gt => false) cross
  let componentEdges := amap (fun e =>
    { role := e.role, label := e.label, ordinal := e.ordinal
      source := v.key e.src.toNat, target := v.key e.dst.toNat
      fromComp := compOf[e.src.toNat]!, toComp := compOf[e.dst.toNat]! : ComponentEdge }) sorted

  return { nodes := nodeFinal, components := componentHashes
           componentEdges := componentEdges, componentOf := compOf }

end Hash
end Riffcat
