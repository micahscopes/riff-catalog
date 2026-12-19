/-
Self-describing references, mirroring `crates/riff-catalog-core/src/reference.rs`.

Mirrors: Facet, facet_id, AddressValue, FacetAddress::new / ::joint +
address_digest, the combined projection of graph-level digests onto a facet
(`GraphHashes::needs_joint`, `GraphHashes::facet_address`), the free
`facet_address` that falls back to the joint pass, `Address` (an address with
whether it is exact), `GraphHashes::facet_exact` / `facet_exact_with_joint`, and
`facet_address_with_exactness` / `graph_address_with_exactness`.

`dimensions` is a sorted set in Rust (`BTreeSet<Dimension>` iterated in
`Dimension` order); we keep a canonical-ordered list (filter `Dimension.all`).
-/

import Riffcat.Schema
import Riffcat.Policy
import Riffcat.Encode
import Riffcat.Hash
import Riffcat.Hash.Types

namespace Riffcat

open Encode

/-- A facet: a policy id plus the dimension subset compared on. Stored in
canonical `Dimension` order. -/
structure Facet where
  policyId : Digest
  dimensions : List Dimension
deriving Inhabited

namespace Facet

private def canonicalize (ds : List Dimension) : List Dimension :=
  Dimension.all.filter (fun d => ds.any (fun e => decide (e = d)))

def new (policyId : Digest) (dimensions : List Dimension) : Except String Facet :=
  let ds := canonicalize dimensions
  if ds.isEmpty then .error "a facet must include at least one dimension"
  else .ok { policyId := policyId, dimensions := ds }

/-- All five dimensions: the finest facet. -/
def full (policyId : Digest) : Facet :=
  { policyId := policyId, dimensions := Dimension.all }

/-- Everything except Names. -/
def namesBlind (policyId : Digest) : Facet :=
  { policyId := policyId, dimensions := Dimension.all.filter (fun d => !decide (d = Dimension.names)) }

/-- Structure only. -/
def structureOnly (policyId : Digest) : Facet :=
  { policyId := policyId, dimensions := [Dimension.structure_] }

def facetId (f : Facet) : Digest :=
  digestMeta "riffcat.facet" fun b =>
    f.dimensions.foldl (fun b d => pushStr b d.asStr)
      (pushU32 (pushDigest b f.policyId) (UInt32.ofNat f.dimensions.length))

/-- The byte string `facetId` hashes: the same record, before the hash. -/
def facetIdBytes (f : Facet) : ByteArray :=
  metaBytes "riffcat.facet" fun b =>
    f.dimensions.foldl (fun b d => pushStr b d.asStr)
      (pushU32 (pushDigest b f.policyId) (UInt32.ofNat f.dimensions.length))

theorem facetId_eq (f : Facet) : f.facetId = digestBytes f.facetIdBytes := rfl

end Facet

/-- The value an address is computed from. Mirrors `AddressValue`.
`combined` holds the per-dimension digests in canonical `Dimension` order,
matching the `BTreeMap` iteration in `address_digest`; `joint` holds one
joint-pass digest. -/
inductive AddressValue where
  | combined (digests : List (Dimension × Digest))
  | joint (digest : Digest)
deriving Inhabited

/-- A graph's address at a facet: equal addresses mean the graphs are the same
once only the facet's facts are kept. -/
structure FacetAddress where
  facet : Facet
  value : AddressValue
deriving Inhabited

namespace FacetAddress

/-- A combined address from the facet's per-dimension digests. Mirrors
`FacetAddress::new`. -/
def new (facet : Facet) (digests : List (Dimension × Digest)) : Except String FacetAddress :=
  let keys := (digests.map (·.1))
  -- exact dimension-set match (as sets, both canonical-ordered here)
  if decide ((Dimension.all.filter (fun d => keys.any (fun e => decide (e = d)))) = facet.dimensions) then
    .ok { facet := facet, value := .combined digests }
  else
    .error "facet address dimensions do not match the facet's dimension set"

/-- A joint address from one joint-pass digest. Mirrors `FacetAddress::joint`. -/
def joint (facet : Facet) (digest : Digest) : FacetAddress :=
  { facet := facet, value := .joint digest }

/-- The digest that defines "equal at this facet". Combined and joint addresses
are hashed under different tags, so they never coincide. -/
def addressDigest (a : FacetAddress) : Digest :=
  match a.value with
  | .combined digests =>
    digestMeta "riffcat.facet_address" fun b =>
      digests.foldl (fun b (dimension, digest) => pushDigest (pushStr b dimension.asStr) digest)
        (pushDigest b a.facet.facetId)
  | .joint digest =>
    digestMeta "riffcat.facet_address.joint" fun b =>
      let b := pushDigest b a.facet.facetId
      pushDigest b digest

/-- The byte string `addressDigest` hashes: the same record, before the hash. -/
def addressBytes (a : FacetAddress) : ByteArray :=
  match a.value with
  | .combined digests =>
    metaBytes "riffcat.facet_address" fun b =>
      digests.foldl (fun b (dimension, digest) => pushDigest (pushStr b dimension.asStr) digest)
        (pushDigest b a.facet.facetId)
  | .joint digest =>
    metaBytes "riffcat.facet_address.joint" fun b =>
      let b := pushDigest b a.facet.facetId
      pushDigest b digest

theorem addressDigest_eq (a : FacetAddress) : a.addressDigest = digestBytes a.addressBytes := by
  unfold addressDigest addressBytes
  split <;> rfl

end FacetAddress

/-- The error text of `CatalogError::FacetNeedsJointPass`. -/
def Hash.facetNeedsJointPass : String :=
  "this graph's address at the facet needs the joint pass; pass the graph"

/-- Whether this graph's address at `facet` needs the joint pass. Mirrors
`GraphHashes::needs_joint`. -/
def Hash.GraphHashes.needsJoint (gh : Hash.GraphHashes) (facet : Facet) : Bool :=
  Hash.maskNeedsJoint gh.mixedPairs facet.dimensions

/-- The combined address at a facet. Refuses a facet that needs the joint pass,
since combining would over-match there; use `Hash.facetAddress` with the graph
instead. Mirrors `GraphHashes::facet_address`. -/
def Hash.GraphHashes.facetAddress (gh : Hash.GraphHashes) (facet : Facet)
    : Except String FacetAddress := do
  unless facet.policyId == gh.policyId do
    .error "index policy mismatch"
  if gh.needsJoint facet then
    .error Hash.facetNeedsJointPass
  let digests ← facet.dimensions.foldlM (fun (digests : List (Dimension × Digest)) dimension =>
    match gh.graph.get dimension with
    | some d => .ok (digests ++ [(dimension, d)])
    | none => .error (strCat ["graph hashes are missing dimension ", dimension.asStr])) []
  FacetAddress.new facet digests

/-- The address of a graph at a facet: combined from the stored per-dimension
digests where that is exact, otherwise from the joint pass. Mirrors the free
function `facet_address`. -/
def Hash.facetAddressH (policy : HashPolicy) (g : Graph) (gh : Hash.GraphHashes)
    (facet : Facet) : Hashing FacetAddress := do
  if !(facet.policyId == gh.policyId) || !gh.needsJoint facet then
    return ← gh.facetAddress facet
  return FacetAddress.joint facet (← Hash.jointDigest policy g facet.dimensions)

/-- `Hash.facetAddressH` with the log dropped. -/
def Hash.facetAddress (policy : HashPolicy) (g : Graph) (gh : Hash.GraphHashes)
    (facet : Facet) : Except String FacetAddress :=
  (Hash.facetAddressH policy g gh facet).result

/-- A graph's address at a facet together with whether that address is exact.
Mirrors `Address` in `reference.rs`.

The law: invariance always (graphs that are the same once only the facet's facts
are kept have equal addresses), and injectivity up to hash collision when `exact`
(equal addresses then mean the same graph in that sense). When `exact` is false,
equal addresses mean only that colour refinement cannot tell the graphs apart.
The bit is derived after hashing and is not part of any address or id. -/
structure Address where
  address : FacetAddress
  exact : Bool
deriving Inhabited

/-- Whether the address of this graph at `facet` is exact, given the
`dimensionsKey` of every joint pass whose colouring is discrete. False for a facet
of another policy and for a facet with a dimension that was not computed. Mirrors
`GraphHashes::facet_exact_with_joint`. -/
def Hash.GraphHashes.facetExactWithJoint (gh : Hash.GraphHashes) (facet : Facet)
    (jointDiscrete : List String) : Bool :=
  facet.policyId == gh.policyId
    && facet.dimensions.all (fun d => (gh.graph.get d).isSome)
    && Hash.facetIsExact gh.mixedPairs gh.shapeDiscrete gh.graphDiscrete jointDiscrete
         facet.dimensions

/-- `facetExactWithJoint` with no joint pass known: false for every facet that needs
the joint pass. Mirrors `GraphHashes::facet_exact`. -/
def Hash.GraphHashes.facetExact (gh : Hash.GraphHashes) (facet : Facet) : Bool :=
  gh.facetExactWithJoint facet []

/-- `Hash.facetAddress` with whether the address is exact. Where the facet needs the
joint pass, the joint digest and whether its colouring is discrete come from the
same `Hash.jointPass`. Mirrors `facet_address_with_exactness`. -/
def Hash.facetAddressWithExactnessH (policy : HashPolicy) (g : Graph) (gh : Hash.GraphHashes)
    (facet : Facet) : Hashing Address := do
  if !(facet.policyId == gh.policyId) || !gh.needsJoint facet then
    return { address := ← gh.facetAddress facet, exact := gh.facetExact facet }
  let pass ← Hash.jointPass policy g facet.dimensions
  let jointDiscrete : List String :=
    if pass.discrete then [Hash.dimensionsKey facet.dimensions] else []
  return { address := FacetAddress.joint facet pass.digest
           exact := gh.facetExactWithJoint facet jointDiscrete }

/-- `Hash.facetAddressWithExactnessH` with the log dropped. -/
def Hash.facetAddressWithExactness (policy : HashPolicy) (g : Graph) (gh : Hash.GraphHashes)
    (facet : Facet) : Except String Address :=
  (Hash.facetAddressWithExactnessH policy g gh facet).result

/-- The address of a graph at a facet and whether it is exact, in one call: hashes
every dimension, then `Hash.facetAddressWithExactness`. Mirrors
`graph_address_with_exactness`. -/
def Hash.graphAddressWithExactnessH (policy : HashPolicy) (g : Graph) (facet : Facet)
    : Hashing Address := do
  let gh ← Hash.digestGraphH policy g.graphKey g Dimension.all
  Hash.facetAddressWithExactnessH policy g gh facet

/-- `Hash.graphAddressWithExactnessH` with the log dropped. -/
def Hash.graphAddressWithExactness (policy : HashPolicy) (g : Graph) (facet : Facet)
    : Except String Address :=
  (Hash.graphAddressWithExactnessH policy g facet).result

/-- Every byte string hashed to compute the address of `g` at `facet` and its
digest: the pipeline log of `Hash.graphAddressWithExactnessH`, then the facet id's
bytes, then the address's bytes. Empty when the computation fails. -/
def Hash.graphAddressHashed (policy : HashPolicy) (g : Graph) (facet : Facet) : List ByteArray :=
  match (Hash.graphAddressWithExactnessH policy g facet).run #[] with
  | .ok (a, log) => log.toList ++ [facet.facetIdBytes, a.address.addressBytes]
  | .error _ => []

end Riffcat
