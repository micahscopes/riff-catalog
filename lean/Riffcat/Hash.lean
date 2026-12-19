/-
Per-dimension digest orchestration, mirroring
`crates/riff-catalog-core/src/hash/mod.rs` (`digest_graph`).

`digestGraph`:
  - check policy supported, graph key matches, validate;
  - build the indexed view;
  - local digests per node;
  - per cycle policy: Reject / NonRecursiveGraphEdges check acyclicity; every
    policy then uses the condensed fold;
  - graph.full per dimension, with the final colours of every node;
  - the bare shape digest and its colours, then the mixed-pairs mask;
  - assemble GraphHashes (policy id, per-node local/tree/component, components,
    graph-level digests, shape digest, mixed-pairs mask, and the unhashed
    discreteness of the bare shape and of each dimension).

The joint pass (`jointGraph`, `jointPass`, `jointDigest`, `jointPasses`, `jointDigests`),
the per-node form of it (`nodeAddresses`), the mask
helpers (`pairBit`, `maskNeedsJoint`, `dimensionsKey`) and the exactness decision
(`facetIsExact`) live here too, as in the Rust `hash/mod.rs`; the facet-level entry
points that need `Facet` are in `Riffcat/Reference.lean`.

We model the dimension set as the canonical-ordered `Dimension.all` (the common
case and what the golden vectors use). The Rust `DigestRequest` carries a
`BTreeSet<Dimension>` iterated in `Dimension` order, which `Dimension.all`
reproduces.
-/

import Riffcat.Core
import Riffcat.Sort
import Riffcat.Hash.View
import Riffcat.Hash.Types
import Riffcat.Hash.Local
import Riffcat.Hash.Condensed
import Riffcat.Hash.GraphDigest
import Riffcat.Policy
import Riffcat.Encode

namespace Riffcat
namespace Hash

open View

/-- Per-node digest bundle, mirroring `NodeHashes` (Rust field `local` is
spelled `localD` here, since `local` is a Lean keyword). -/
structure NodeHashes where
  localD : DimDigests
  tree : DimDigests
  component : Option DimDigests
  /-- Position of the node's component in `GraphHashes.components`. -/
  componentIndex : Nat
deriving Inhabited

/-- Full result, mirroring `GraphHashes` (the parts the lockstep exercises). -/
structure GraphHashes where
  policyId : Digest
  nodes : List (NodeKey × NodeHashes)
  components : Array ComponentHash
  /-- The edges between components: with `components`, the condensation DAG. -/
  componentEdges : Array ComponentEdge
  graph : DimDigests
  /-- The bare shape: nodes and edges with no facts and no kinds. -/
  shape : Digest
  /-- Pairs of dimensions that vary together inside one group of nodes the bare
  shape cannot tell apart (bit `pairBit`). Not hashed. -/
  mixedPairs : UInt32
  /-- Whether the colouring of the bare shape gives every node a colour of its own.
  Not hashed. Mirrors `GraphHashes::shape_discrete`. -/
  shapeDiscrete : Bool
  /-- The computed dimensions at which the final colouring of the whole-graph
  refinement gives every node a colour of its own, in dimension order. Not hashed.
  Mirrors `GraphHashes::graph_discrete`. -/
  graphDiscrete : List Dimension
deriving Inhabited

/-- The position of the bit for a pair of distinct dimensions in
`GraphHashes.mixedPairs`. -/
private def pairShift (i j : Nat) : Nat :=
  let n := Dimension.all.length
  let before : Nat := (List.range i).foldl (fun acc k => acc + (n - 1 - k)) 0
  before + (j - i - 1)

/-- The bit for a pair of distinct dimensions in `GraphHashes.mixedPairs`; no
bit for a dimension paired with itself.
Mirrors `pair_bit`: pairs are numbered in the order (0,1), (0,2), ..., (0,n-1),
(1,2), ... by position in the closed dimension set. -/
def pairBit (a b : Dimension) : UInt32 :=
  if a.ord == b.ord then 0 else
  if a.ord < b.ord then UInt32.ofNat (2 ^ pairShift a.ord b.ord)
  else UInt32.ofNat (2 ^ pairShift b.ord a.ord)

/-- Whether the single bit `bit` (a power of two, or 0 for none) is set in
`mask`. The masks are small, so bits are read with `/` and `%`. -/
private def maskHas (mask bit : UInt32) : Bool :=
  decide (mask.toNat / bit.toNat % 2 = 1)

/-- Set the single bit `bit` in `mask`. -/
private def maskAdd (mask bit : UInt32) : UInt32 :=
  if maskHas mask bit then mask else mask + bit

/-- Whether a mixed-pairs mask flags a pair inside this set of dimensions
(given in canonical order). Mirrors `mask_needs_joint`. -/
def maskNeedsJoint (mixedPairs : UInt32) (dimensions : List Dimension) : Bool :=
  let dims := dimensions.toArray
  (List.range dims.size).any (fun i =>
    (List.range dims.size).any (fun j =>
      decide (i < j) && maskHas mixedPairs (pairBit dims[i]! dims[j]!)))

/-- A stable text key for a set of dimensions: their names joined by `+`, in the
fixed dimension order. Mirrors `dimensions_key`. -/
def dimensionsKey (dimensions : List Dimension) : String :=
  match dimensions with
  | [] => ""
  | d :: ds => strCat (d.asStr :: ds.foldr (fun e rest => "+" :: e.asStr :: rest) [])

/-- Whether the address at a facet with these `dimensions` (canonical order) is
exact, from the unhashed bits a graph carries: its mixed-pairs mask, whether its
shape is discrete, the dimensions whose whole-graph colouring is discrete, and the
`dimensionsKey` of every joint digest whose colouring is discrete. Mirrors
`facet_is_exact`, the one place the decision is made. -/
def facetIsExact (mixedPairs : UInt32) (shapeDiscrete : Bool) (graphDiscrete : List Dimension)
    (jointDiscrete : List String) (dimensions : List Dimension) : Bool :=
  if dimensions.isEmpty then false
  -- discrete shape: the skeleton has no symmetry, for every dimension at once
  else if shapeDiscrete then true
  -- the address is the joint digest of the graph that keeps the facet's facts
  else if maskNeedsJoint mixedPairs dimensions then
    jointDiscrete.any (fun key => decide (key = dimensionsKey dimensions))
  -- the address combines the per-dimension digests: one dimension, discrete
  else
    decide (dimensions.length = 1)
      && dimensions.all (fun d => graphDiscrete.any (fun e => decide (e = d)))

/-- For every group of nodes the bare shape cannot tell apart, which dimensions
vary inside it; every pair of dimensions that vary inside one group is
recorded. Mirrors `mixed_pairs`. `colours` holds the final colour of every node
per computed dimension, in dimension order. -/
def mixedPairs (shapeColours : Array Digest) (colours : List (Dimension × Array Digest))
    : UInt32 :=
  -- group node ids by shape colour, groups in order of first appearance
  let groups : Array (ByteArray × Array Nat) :=
    (List.range shapeColours.size).foldl (fun groups id =>
      let key := shapeColours[id]!.bytes
      match (List.range groups.size).find? (fun k => groups[k]!.1 == key) with
      | some k => groups.modify k (fun (key, members) => (key, members.push id))
      | none => groups.push (key, #[id])) #[]
  groups.foldl (fun mask (_, members) =>
    if members.size > 1 then
      let varying : Array Dimension :=
        ((colours.filter (fun (_, c) =>
          members.toList.any (fun m => !(c[m]! == c[members[0]!]!)))).map (·.1)).toArray
      (List.range varying.size).foldl (fun mask i =>
        (List.range varying.size).foldl (fun mask j =>
          if decide (i < j) then maskAdd mask (pairBit varying[i]! varying[j]!) else mask)
          mask) mask
    else mask) 0

/-- The graph carries the requested graph key. -/
def checkGraphKey (graphKey : GraphKey) (g : Graph) : Except String Unit := do
  unless g.graphKey == graphKey do
    .error (strCat ["graph key mismatch: requested ", hexOfBytes graphKey.canonicalKeyBytes,
      ", got ", hexOfBytes g.graphKey.canonicalKeyBytes])

/-- `graph.full` for each of `dimensions`, in order: the digests, and the final colour
of every node per dimension. The per-dimension step of `digestGraphH`. -/
def graphDigestsAndColours (policy : HashPolicy) (g : Graph) (v : IndexedGraph)
    (finalDigests : Array DimDigests) (dimensions : List Dimension)
    : Hashing (DimDigests × List (Dimension × Array Digest)) :=
  dimensions.foldlM (fun (st : DimDigests × List (Dimension × Array Digest)) dimension => do
    let (graphDigests, colours) := st
    let (dig, finalColours) ← graphDigestForDimension policy g v finalDigests dimension
    return (graphDigests ++ [(dimension, dig)], colours ++ [(dimension, finalColours)]))
    ([], [])

/-- Compute per-dimension digests for a graph under a policy and dimension set
(canonical order), as a hashing computation: the log holds every byte string handed
to BLAKE3. `digestGraph` is the same computation with the log dropped. -/
def digestGraphH (policy : HashPolicy) (graphKey : GraphKey) (g : Graph)
    (dimensions : List Dimension) : Hashing GraphHashes := do
  policy.checkSupported
  checkGraphKey graphKey g
  g.validate
  let v := build g
  let n := v.len
  -- local digests per node
  let localDigs ← (List.range n).foldlM (fun (localDigs : Array DimDigests) id => do
    return localDigs.push (← localNodeDigests policy (v.node id) dimensions)) #[]
  -- one fold for every graph
  let { nodes := finalDigests, components, componentEdges, componentOf } ←
    condensedDigests policy v dimensions localDigs
  -- graph.full per dimension
  let (graphDigests, colours) ← graphDigestsAndColours policy g v finalDigests dimensions
  -- the bare shape, and which dimensions vary inside shape-equal groups
  let (shape, shapeColours) ← shapeDigest policy g v
  let mixed := mixedPairs shapeColours colours
  -- derived from the final colours; nothing here is hashed
  let shapeDiscrete := isDiscrete shapeColours
  let graphDiscrete : List Dimension :=
    (colours.filter (fun (_, c) => isDiscrete c)).map (·.1)
  -- per-node bundles
  let nodes : List (NodeKey × NodeHashes) :=
    (List.range n).foldl (fun nodes id =>
      let ci := componentOf[id]!
      nodes ++ [(v.key id, {
        localD := localDigs[id]!
        tree := finalDigests[id]!
        component := some components[ci]!.digests
        componentIndex := ci })]) []
  let policyId ← policy.policyIdH
  return {
    policyId := policyId
    nodes := nodes
    components := components
    componentEdges := componentEdges
    graph := graphDigests
    shape := shape
    mixedPairs := mixed
    shapeDiscrete := shapeDiscrete
    graphDiscrete := graphDiscrete
  }

/-- The graph hashes, with the log dropped. -/
def digestGraph (policy : HashPolicy) (graphKey : GraphKey) (g : Graph)
    (dimensions : List Dimension) : Except String GraphHashes :=
  (digestGraphH policy graphKey g dimensions).result

/-- A joint digest and whether its colouring is discrete: whether the graph that
keeps the facet's facts has a colour of its own for every node. Not hashed.
Mirrors `JointDigest`. -/
structure JointDigest where
  digest : Digest
  discrete : Bool
deriving Inhabited

/-- The graph the joint pass hashes: every fact of `dimensions` moved into the
Structure bin under a name prefixed by its dimension (`<dimension>/<name>`), so
that one digest covers them all. Kinds are kept only when Structure is among the
dimensions, else `_`. The skeleton (keys, children, edges) is unchanged. Mirrors
`joint_graph`. -/
def jointGraph (g : Graph) (dimensions : List Dimension) : Graph :=
  let hasStructure := dimensions.contains Dimension.structure_
  let nodes : List Node := g.nodes.map (fun node =>
    let kind : Name := if hasStructure then node.kind else ⟨"_"⟩
    let fields : List Field :=
      (node.fields.filter (fun f => dimensions.contains f.dimension)).map (fun f =>
        { dimension := Dimension.structure_
          name := ⟨strCat [f.dimension.asStr, "/", f.name.asStr]⟩
          value := f.value })
    { key := node.key, kind := kind, fields := fields })
  { graphKey := g.graphKey, nodes := nodes, children := g.children, edges := g.edges }

/-- The joint pass: hash `jointGraph` in the Structure dimension, and report
whether the colouring of that graph is discrete. Mirrors `joint_pass`. -/
def jointPass (policy : HashPolicy) (g : Graph) (dimensions : List Dimension)
    : Hashing JointDigest := do
  let joint := jointGraph g dimensions
  let hashes ← digestGraphH policy g.graphKey joint [Dimension.structure_]
  match hashes.graph.get Dimension.structure_ with
  | some d =>
    return { digest := d
             discrete := hashes.graphDiscrete.any (fun e => decide (e = Dimension.structure_)) }
  | none => throw "structure requested"

/-- The joint digest of the graph that keeps `dimensions`' facts. Mirrors
`joint_digest`. -/
def jointDigest (policy : HashPolicy) (g : Graph) (dimensions : List Dimension)
    : Hashing Digest := do
  return (← jointPass policy g dimensions).digest

/-- The joint pass of every set of computed dimensions the mask flags, keyed by
`dimensionsKey`, sorted by key (Rust `BTreeMap<String, JointDigest>` order). Empty
for a graph with no flagged pair. Mirrors `joint_passes`. -/
def jointPassesH (policy : HashPolicy) (g : Graph) (hashes : GraphHashes)
    : Hashing (List (String × JointDigest)) := do
  if decide (hashes.mixedPairs = 0) then
    return []
  let computed : Array Dimension := (hashes.graph.map (·.1)).toArray
  -- every non-empty subset of the computed dimensions, as a number whose bit `i`
  -- (in the sense of `/ 2 ^ i % 2`) says whether dimension `i` is in it
  let out ← (List.range (2 ^ computed.size - 1)).foldlM
    (fun (out : Array (String × JointDigest)) k => do
      let subset := k + 1
      let dimensions : List Dimension :=
        ((List.range computed.size).filter (fun i => decide (subset / 2 ^ i % 2 = 1))).map
          (fun i => computed[i]!)
      if decide (dimensions.length > 1) && maskNeedsJoint hashes.mixedPairs dimensions then
        return out.push (dimensionsKey dimensions, ← jointPass policy g dimensions)
      else
        return out) #[]
  return (sortArray (fun a b => bytesLt a.1.toUTF8 b.1.toUTF8) out).toList

/-- The joint passes, with the log dropped. -/
def jointPasses (policy : HashPolicy) (g : Graph) (hashes : GraphHashes)
    : Except String (List (String × JointDigest)) :=
  (jointPassesH policy g hashes).result

/-- The joint digest of every set of computed dimensions the mask flags, keyed by
`dimensionsKey`, sorted by key. Mirrors `joint_digests`. -/
def jointDigests (policy : HashPolicy) (g : Graph) (hashes : GraphHashes)
    : Hashing (List (String × Digest)) := do
  return (← jointPassesH policy g hashes).map (fun (key, pass) => (key, pass.digest))

/-- The address of every node of `g` at the facet whose dimensions (canonical
order) are `dimensions`: the digest of the fragment the node starts (the node,
what it reaches along child links and Dependency edges, and only the facet's
facts), in node order. Mirrors `node_addresses`, without its policy check on a
`Facet` and without the exactness bit, which needs the per-component `residual`
and `tainted` sets that this port does not keep.

For several dimensions the address is the `tree` digest, in Structure, of the
nodes of `jointGraph g dimensions`, so it pairs the facts of different
dimensions the way the graph does. For one dimension it is the node's `tree`
digest at that dimension in `g`. An empty set of dimensions is an error. -/
def nodeAddressesH (policy : HashPolicy) (g : Graph) (dimensions : List Dimension)
    : Hashing (List (NodeKey × Digest)) := do
  let (graph, dimension) : Graph × Dimension ← match dimensions with
    | [] => throw "a facet must include at least one dimension"
    | d :: rest =>
      match rest with
      | [] => pure (g, d)
      | _ :: _ => pure (jointGraph g dimensions, Dimension.structure_)
  let hashes ← digestGraphH policy g.graphKey graph [dimension]
  let out ← hashes.nodes.foldlM (fun (out : Array (NodeKey × Digest)) (key, nh) =>
    match nh.tree.get dimension with
    | some d => pure (out.push (key, d))
    | none => throw "dimension requested") #[]
  return out.toList

/-- The node addresses, with the log dropped. -/
def nodeAddresses (policy : HashPolicy) (g : Graph) (dimensions : List Dimension)
    : Except String (List (NodeKey × Digest)) :=
  (nodeAddressesH policy g dimensions).result

end Hash
end Riffcat
