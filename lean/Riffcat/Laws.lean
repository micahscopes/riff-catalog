/-
The engine's laws, stated over the port's own types.

A law here is either a `theorem` with a proof, or a named proposition (`def ... :
Prop`) that says what is expected to hold and is not proved. A proposition
asserts nothing: it cannot make the development inconsistent, and anything that
needs it must take it as a hypothesis. There are no axioms in this file.

  Law 1  Order independence. PROVED. Sorting a list gives the same result for
         every permutation of it (`Riffcat.Laws.Sorting`); packaged here for
         the record, field and node lists the encoder sorts.
  Law 2  Facets refine. PROVED for per-dimension digest maps
         (`facet_refinement`): maps equal on a set of dimensions are equal on
         every subset. PROVED for addresses (`facet_address_refines`): equal
         combined addresses at a facet give equal per-dimension graph digests
         there, unless the two byte strings hashed for the two address digests
         collide (`CollisionOn` a set of two byte strings).
  Law 3  Transport. PROVED, both directions, for per-dimension digest maps. A
         function on maps factors through the quotient by "agree on a set of
         dimensions" exactly when it respects that relation. Says nothing about
         the hasher.
  Law 4  Free keys. STATED (`FreeKeysRenameInvariant`). With free keys, renaming
         node keys by a renaming that keeps canonical key bytes equal exactly
         when they were equal (`KeyFaithful`) changes no per-dimension graph
         digest, for graphs with fewer than 2^32 nodes.
  Law 5  Colour refinement. Refinement stops splitting within as many rounds as
         there are members (5a, STATED: `RefinementStabilizes`); a component's
         digest does not depend on the order its members are listed in (5b,
         PROVED: `component_digest_order_free`). Colour refinement cannot tell
         every two different graphs apart, and no law here says it can.
  Law 6  Encoding. PROVED (`header_separates`). The record header determines the
         schema version, recipe, bin, keys mode and tag, for text fields shorter
         than 2^64 bytes.

  Law 7  Ordered forests. STATED (`OrderedForestAddressInjective`). An exact
         address of a graph whose nodes form an ordered forest, with every
         width the encoder writes in range (`FitsWidths`), determines the
         graph at the facet, up to renaming of node keys, unless two different
         byte strings that the computation of the two addresses hashed have
         one digest. This is the statement a wrong acceptance would have to
         break.

`CollisionFreeOn` is the hash assumption, as a property of a set of inputs. It
is false of the set of all byte strings for any hash of fixed size, so it is
never assumed globally. `CollisionOn` is the same assumption in the form the
stated laws use: the conclusion holds, or two different byte strings in a
named finite set have one digest. The set is what the computation hands to
BLAKE3, which the pipeline records itself (`Hashing`, `Hash.graphAddressHashed`).
-/

import Riffcat.Schema
import Riffcat.Policy
import Riffcat.Encode
import Riffcat.Reference
import Riffcat.Hash
import Riffcat.SetRoot
import Riffcat.Laws.Sorting
import Riffcat.Laws.Bytes
import Riffcat.Laws.Encoding
import Riffcat.Laws.Hashing

namespace Riffcat
namespace Laws

open Encode
open List

/-! ##############################################################
    ## Law 1: DETERMINISM / order-independence
    ##############################################################

The digest of a (policy, graph) is invariant under permuting field and edge
insertion order and under renumbering internal node ids. The reason is local and
structural: every multiset the engine commits (the field list in
`localNodeDigest`, the record multiset in `pushSortedRecords`, the node list in
`IndexedGraph.build`) is *sorted* before it is hashed, by a total order whose key
does not depend on insertion order or on `u32` ids. So the committed byte
sequence is the unique sorted arrangement of the multiset, which a permutation
cannot change.

The mathematical kernel is fully proved in `Riffcat.Laws.Sorting`:
`isort_perm_invariant`. Here we lift it to the encoder boundary. We model the
canonical commitment of a record multiset as `isort byteLe` (the engine's
`pushSortedRecords` does the same sort, then a fixed count + concat that is a
function of the sorted list alone). -/

/-- A byte-array `Builder`. -/
abbrev RecordList := List ByteArray

/-- The canonical commitment of a record multiset: sort, then the bytes are a
function of the sorted list alone (`pushSortedRecords` pushes a count = length
and concatenates, both determined by the sorted list). We package "what is
hashed" as the sorted list itself; equal sorted lists give equal committed
bytes. -/
def canonicalRecords (byteLe : ByteArray → ByteArray → Bool) (records : RecordList)
    : RecordList :=
  isort byteLe records

/-- LAW 1 (kernel, PROVED): the canonical commitment of a record multiset is
invariant under permuting the records, for any total/antisymmetric byte order.
Permuting field/edge insertion order permutes exactly these record lists, so the
committed bytes, hence the digest, are unchanged. -/
theorem determinism_records
    (byteLe : ByteArray → ByteArray → Bool)
    (total : ∀ x y, byteLe x y = true ∨ byteLe y x = true)
    (trans : ∀ x y z, byteLe x y = true → byteLe y z = true → byteLe x z = true)
    (antisymm : ∀ x y, byteLe x y = true → byteLe y x = true → x = y)
    {r₁ r₂ : RecordList} (h : r₁ ~ r₂) :
    canonicalRecords byteLe r₁ = canonicalRecords byteLe r₂ :=
  isort_perm_invariant byteLe total trans antisymm h

/-- LAW 1 (field commitment, PROVED): `localNodeDigest` sorts the per-dimension
fields by `(name, value)` before committing them, so two field lists that are
permutations of each other commit to the same sorted field list. Stated over the
abstract field comparator (the engine's `fieldLt` is a strict total order; the
canonicalization argument is comparator-agnostic). -/
theorem determinism_fields
    (fieldLe : Field → Field → Bool)
    (total : ∀ x y, fieldLe x y = true ∨ fieldLe y x = true)
    (trans : ∀ x y z, fieldLe x y = true → fieldLe y z = true → fieldLe x z = true)
    (antisymm : ∀ x y, fieldLe x y = true → fieldLe y x = true → x = y)
    {f₁ f₂ : List Field} (h : f₁ ~ f₂) :
    isort fieldLe f₁ = isort fieldLe f₂ :=
  isort_perm_invariant fieldLe total trans antisymm h

/-- LAW 1 (node commitment, PROVED): `IndexedGraph.build` sorts nodes by canonical
key and assigns `u32` ids in that order, so the node ordering, and every id
derived from it, is a function of the key multiset alone. Renumbering or
reordering the input node list cannot change the sorted-by-key order. Stated over
the abstract key comparator. -/
theorem determinism_nodes
    (keyLe : Node → Node → Bool)
    (total : ∀ x y, keyLe x y = true ∨ keyLe y x = true)
    (trans : ∀ x y z, keyLe x y = true → keyLe y z = true → keyLe x z = true)
    (antisymm : ∀ x y, keyLe x y = true → keyLe y x = true → x = y)
    {n₁ n₂ : List Node} (h : n₁ ~ n₂) :
    isort keyLe n₁ = isort keyLe n₂ :=
  isort_perm_invariant keyLe total trans antisymm h

/-! ##############################################################
    ## The hash assumption, in the form the stated laws use
    ##############################################################

A stated law about addresses cannot assume the hash never collides: over all
byte strings that is false for any hash of fixed size, and for the same reason a
collision among all byte strings exists by counting (the digest has 32 bytes), so
"or a collision exists" over all byte strings would hold of every statement and say
nothing. The laws that talk about addresses therefore say "the conclusion holds, or
two different byte strings in this finite set have one digest", and the set is the
byte strings the computation actually hands to BLAKE3. That set is not described
separately: the pipeline runs in the `Hashing` monad, which records every byte
string at the one place it calls BLAKE3, and `Hash.graphAddressHashed` is that
record for the address of a graph at a facet. -/

/-- Two different byte strings in `inputs` have the same digest. -/
def CollisionOn (inputs : ByteArray → Prop) : Prop :=
  ∃ a b : ByteArray, inputs a ∧ inputs b ∧ a.data ≠ b.data ∧
    (Encode.digestBytes a).bytes = (Encode.digestBytes b).bytes

/-- A collision in a smaller set is a collision in a larger one. -/
theorem collisionOn_mono {S T : ByteArray → Prop} (h : ∀ x, S x → T x) :
    CollisionOn S → CollisionOn T
  | ⟨a, b, ha, hb, hne, heq⟩ => ⟨a, b, h a ha, h b hb, hne, heq⟩

/-- For a set of two byte strings, a collision is exactly that the two strings differ
and have one digest. So such a disjunct names its two byte strings and says
nothing else. -/
theorem collisionOn_pair_iff (p q : ByteArray) :
    CollisionOn (fun x => x = p ∨ x = q) ↔
      p.data ≠ q.data ∧ (Encode.digestBytes p).bytes = (Encode.digestBytes q).bytes := by
  constructor
  · rintro ⟨a, b, ha, hb, hne, heq⟩
    rcases ha with rfl | rfl <;> rcases hb with rfl | rfl
    · exact absurd rfl hne
    · exact ⟨hne, heq⟩
    · exact ⟨Ne.symm hne, heq.symm⟩
    · exact absurd rfl hne
  · rintro ⟨hne, heq⟩
    exact ⟨p, q, Or.inl rfl, Or.inr rfl, hne, heq⟩

/-- A set of one byte string has no collision. A law whose set is the same byte string
twice, as when a graph is compared with itself, does not get its conclusion from a
collision. Neither this nor `collisionOn_pair_iff` can be had by counting: counting
needs more than 2^256 inputs. -/
theorem not_collisionOn_pair_self (p : ByteArray) :
    ¬ CollisionOn (fun x => x = p ∨ x = p) :=
  fun h => ((collisionOn_pair_iff p p).1 h).1 rfl

/-! ##############################################################
    ## Law 2: facet refinement, on digest maps
    ##############################################################

This law is about the carrier of per-dimension digest maps (`Hash.DimDigests`),
not about addresses. It is the projection of an equality of maps on a set of
dimensions to an equality on a smaller set: if two maps agree on every
dimension of `larger`, they agree on every dimension of any `smaller` whose
dimensions are all in `larger`. A smaller dimension set is a coarser facet and
commits less.

The connection to addresses is as follows. A combined facet address over `D`
commits the per-dimension graph digests for the dimensions in `D`, in the
canonical order of `facet.dimensions` (`Hash.GraphHashes.facetAddress`, then
`FacetAddress.addressDigest`). The theorems below do not mention that function
or the hash. The address-level form is `facet_address_refines`, proved below
from the bytes the address digest is computed from. -/

open Hash (DimDigests)

/-- Two per-dimension digest maps agree (as `Option Digest`) on every dimension
in `dims`. A combined facet address commits exactly these entries for the
dimensions of its facet, so this is "equal at the facet" before the hash. -/
def EqAtFacet (dims : List Dimension) (m₁ m₂ : DimDigests) : Prop :=
  ∀ d ∈ dims, m₁.get d = m₂.get d

/-- LAW 2 (PROVED, about digest maps): projection of an equality to fewer
dimensions. If two digest maps agree on every dimension of `larger`, and every
dimension of `smaller` is in `larger`, then they agree on every dimension of
`smaller`. -/
theorem facet_refinement
    {larger smaller : List Dimension} (hsub : ∀ d ∈ smaller, d ∈ larger)
    {m₁ m₂ : DimDigests} (h : EqAtFacet larger m₁ m₂) :
    EqAtFacet smaller m₁ m₂ := by
  intro d hd
  exact h d (hsub d hd)

/-- LAW 2 (corollary, PROVED, about digest maps): if the maps agree on
`larger`, the lists of (dimension, digest) pairs over `smaller` are equal. That
is the list a combined address over `smaller` is built from; the theorem does
not say anything about the address digest itself. -/
theorem facet_refinement_projection
    {larger smaller : List Dimension} (hsub : ∀ d ∈ smaller, d ∈ larger)
    {m₁ m₂ : DimDigests} (h : EqAtFacet larger m₁ m₂) :
    smaller.map (fun d => (d, m₁.get d)) = smaller.map (fun d => (d, m₂.get d)) := by
  apply List.map_congr_left
  intro d hd
  rw [facet_refinement hsub h d hd]

/-- LAW 2, at the level of addresses (PROVED). Hash two graphs under one policy,
with every dimension. At a facet `F`, combine each graph's per-dimension graph
digests into a combined address with `Hash.GraphHashes.facetAddress` (this refuses
a facet that needs a joint pass, so neither graph takes a joint pass here). If the
two address digests (`FacetAddress.addressDigest`) are equal, then the
per-dimension graph digests agree on every dimension of `F`, or the two byte
strings hashed for the two address digests (`FacetAddress.addressBytes`) are
different and have one digest.

The scope of the collision is those two byte strings. The bytes of the facet id,
which is also hashed, are not in it: both addresses are at one facet, so the facet
id is one value on both sides and nothing is inferred from its digest.

The proof reads the address bytes as a prefix that depends on the facet alone,
followed by each dimension's name and 32-byte digest in the facet's order
(`addressBytes_combined`). Equal bytes give equal entries (`entries_cancel`, which
needs no bound on the names because they are the same on both sides, and the
widths of the digests, `digestGraph_widths`). Unequal bytes with equal digests are
the collision. -/
theorem facet_address_refines
    (policy : HashPolicy) (g₁ g₂ : Graph) (gh₁ gh₂ : Hash.GraphHashes)
    (facet : Facet) (a₁ a₂ : FacetAddress)
    (h₁ : Hash.digestGraph policy g₁.graphKey g₁ Dimension.all = .ok gh₁)
    (h₂ : Hash.digestGraph policy g₂.graphKey g₂ Dimension.all = .ok gh₂)
    (ha₁ : gh₁.facetAddress facet = .ok a₁) (ha₂ : gh₂.facetAddress facet = .ok a₂)
    (heq : a₁.addressDigest.bytes = a₂.addressDigest.bytes) :
    EqAtFacet facet.dimensions gh₁.graph gh₂.graph ∨
      CollisionOn (fun b => b = a₁.addressBytes ∨ b = a₂.addressBytes) := by
  have w₁ := digestGraph_widths h₁
  have w₂ := digestGraph_widths h₂
  obtain ⟨ds₁, e₁, m₁, g₁'⟩ := facetAddress_spec ha₁
  obtain ⟨ds₂, e₂, m₂, g₂'⟩ := facetAddress_spec ha₂
  rcases Decidable.em (a₁.addressBytes.data = a₂.addressBytes.data) with hb | hb
  · left
    subst e₁ e₂
    have hl := congrArg Array.toList hb
    rw [addressBytes_combined, addressBytes_combined] at hl
    have hent := List.append_cancel_left hl
    have hds : ds₁ = ds₂ :=
      entries_cancel ds₁ ds₂ (m₁.trans m₂.symm)
        (fun e he => w₁ e.1 e.2 (g₁' e he)) (fun e he => w₂ e.1 e.2 (g₂' e he)) hent
    subst hds
    intro d hd
    rw [← m₁] at hd
    obtain ⟨e, he, rfl⟩ := List.mem_map.1 hd
    rw [g₁' e he, g₂' e he]
  · right
    refine ⟨a₁.addressBytes, a₂.addressBytes, Or.inl rfl, Or.inr rfl, hb, ?_⟩
    rw [FacetAddress.addressDigest_eq, FacetAddress.addressDigest_eq] at heq
    exact heq

/-- LAW 2, at the level of addresses, for every pair of graphs at once: the same
statement as `facet_address_refines`, in `∀` form. -/
def FacetAddressRefines : Prop :=
  ∀ (policy : HashPolicy) (g₁ g₂ : Graph) (gh₁ gh₂ : Hash.GraphHashes)
    (facet : Facet) (a₁ a₂ : FacetAddress),
    Hash.digestGraph policy g₁.graphKey g₁ Dimension.all = .ok gh₁ →
    Hash.digestGraph policy g₂.graphKey g₂ Dimension.all = .ok gh₂ →
    gh₁.facetAddress facet = .ok a₁ →
    gh₂.facetAddress facet = .ok a₂ →
    a₁.addressDigest.bytes = a₂.addressDigest.bytes →
    EqAtFacet facet.dimensions gh₁.graph gh₂.graph ∨
      CollisionOn (fun b => b = a₁.addressBytes ∨ b = a₂.addressBytes)

theorem facetAddressRefines : FacetAddressRefines :=
  fun policy g₁ g₂ gh₁ gh₂ facet a₁ a₂ h₁ h₂ ha₁ ha₂ heq =>
    facet_address_refines policy g₁ g₂ gh₁ gh₂ facet a₁ a₂ h₁ h₂ ha₁ ha₂ heq

/-! ##############################################################
    ## Law 3: transport, as the universal property of a quotient
    ##############################################################

This law is about the carrier of per-dimension digest maps and about `Quot`. It
is the universal property of a quotient: a function out of `Quot r` that agrees
with `f` along `Quot.mk` exists exactly when `f` respects `r`. It says nothing
about the hasher, about `FacetAddress` or about any address digest.

Here the carrier is `DimDigests`, `r` is "agree at every dimension of `F`"
(`EqAtFacet`), and a "fact that rides `F`" is a function `fact : Carrier → β`.
Both directions are proved: `fact` factors through the quotient iff it respects
the relation. The name `address` below is the map `Quot.mk`, a model of
normalizing a digest map, and not `FacetAddress`. -/

/-- The carrier of facet observations: a per-dimension digest map. -/
abbrev Carrier := DimDigests

/-- The facet congruence `~_F`: agreement on every dimension of `F`. Two digest
maps are related when their entries on the dimensions of `F` coincide. -/
def FacetRel (F : List Dimension) (a b : Carrier) : Prop := EqAtFacet F a b

/-- The facet quotient: digest maps up to `~_F`. -/
abbrev FacetQuot (F : List Dimension) := Quot (FacetRel F)

/-- The normalization map onto the facet quotient, `Quot.mk`. It is a model of
reading a digest map up to `~_F`, and is not `FacetAddress`. -/
def address (F : List Dimension) (a : Carrier) : FacetQuot F := Quot.mk (FacetRel F) a

/-- LAW 3 (sufficiency, PROVED, about digest maps): a function `fact` that gives
equal results on `~_F`-related maps factors through the quotient. The factoring
map is `Quot.lift`, and recovering `fact` from it holds by `rfl`. -/
theorem transport_factors {β : Type} (F : List Dimension)
    (fact : Carrier → β) (h : ∀ a b, FacetRel F a b → fact a = fact b) :
    ∀ a, (Quot.lift fact h) (address F a) = fact a :=
  fun _ => rfl

/-- LAW 3 (necessity, PROVED, about digest maps): conversely, if a function `g`
out of the facet quotient recovers `fact` along the normalization map
(`g (address F a) = fact a`), then `fact` gives equal results on `~_F`-related
maps. So factoring through the quotient is equivalent to respecting `~_F`. -/
theorem transport_respects {β : Type} (F : List Dimension)
    (fact : Carrier → β) (g : FacetQuot F → β)
    (hg : ∀ a, g (address F a) = fact a) :
    ∀ a b, FacetRel F a b → fact a = fact b := by
  intro a b hrel
  have : address F a = address F b := Quot.sound hrel
  calc fact a = g (address F a) := (hg a).symm
    _ = g (address F b) := by rw [this]
    _ = fact b := hg b

/-! ##############################################################
    ## Law 4: free keys (key renaming never moves a digest)
    ##############################################################

Renaming node keys by a faithful renaming (`KeyFaithful`, below) leaves every
free-keys digest unchanged: with `Keys.free`, no `NodeKey` is ever pushed into a
hash payload (see `localNodeDigest` and the `node.component_context` record: the
`pushNodeKey` calls are guarded by `policy.keys == Keys.bound`), and the graph
key is never hashed. Keys then only order traversal (via `IndexedGraph.build`),
and a faithful renaming is a relabeling of that traversal, which the sorts
re-canonicalize.

This is about keys, not the `names` dimension: `names` facts still count in a
free-keys digest. Forgetting names is the facet that leaves out `names`.

A full proof must show the whole pipeline (`build`, `local`, the fold, the
graph digest) writes no key with free keys, then
that a faithful key renaming induces a permutation of the sorted-by-key order
that the digest is invariant under (Law 1's renumbering clause feeds this).

The statement is made precise with a key renaming over a graph. It is stated,
not proved.

Why the renaming is required to be faithful on canonical key bytes and not
only injective. `Name` has an ordinary constructor, so a `NodeKey` can hold a
name that contains the unit separator byte 0x1f, which `Name.new` refuses. Two
different `NodeKey` values can then have the same canonical key bytes (see
the example below). The engine compares keys by canonical
bytes only, so a renaming that sends two such keys to different canonical bytes
can turn a graph that validates into one that does not, and then one side of the
law is an error and the other is not. A renaming is faithful when it keeps
canonical bytes equal exactly when they were equal. The alternative, not taken
here, is to make `Name` carry its validity (no separator, not empty), which
would remove the collision at the type level and make a plain injectivity
condition enough. -/

/-- Apply a key renaming `ρ` to every key position in a graph (node keys, child
endpoints, edge endpoints, and the graph key's owner). Field/kind/label *names*
are not keys and are untouched; this renames identity only. -/
def renameNodeKey (ρ : NodeKey → NodeKey) : NodeKey → NodeKey := ρ

def renameNode (ρ : NodeKey → NodeKey) (n : Node) : Node :=
  { n with key := ρ n.key }

def renameChild (ρ : NodeKey → NodeKey) (c : ChildEdge) : ChildEdge :=
  { c with parent := ρ c.parent, child := ρ c.child }

def renameEdge (ρ : NodeKey → NodeKey) (e : Edge) : Edge :=
  { e with source := ρ e.source, target := ρ e.target }

/-- Rename every key in a graph by `ρ`. The graph key is supplied by the caller;
it is not hashed. -/
def renameKeys (ρ : NodeKey → NodeKey) (gk : GraphKey) (g : Graph) : Graph :=
  { graphKey := gk
    nodes := g.nodes.map (renameNode ρ)
    children := g.children.map (renameChild ρ)
    edges := g.edges.map (renameEdge ρ) }

/-- Two different `NodeKey` values with the same canonical key bytes. The first
is the derived key with owner `a`, `b`, `c` and local name `d<0x1f>e`; the second
is the derived key with owner `a`, `b`, `c<0x1f>d` and local name `e`. Both
write the bytes `derived:a<0x1f>b<0x1f>c<0x1f>d<0x1f>e`. Neither is a validated
key (each has a name with the separator in it), but the constructors accept
them. -/
example : ∃ k₁ k₂ : NodeKey, k₁ ≠ k₂ ∧
    k₁.canonicalKeyBytes.data = k₂.canonicalKeyBytes.data :=
  ⟨.derived ⟨⟨"a"⟩, ⟨"b"⟩, ⟨"c"⟩⟩ ⟨"d\x1fe"⟩,
   .derived ⟨⟨"a"⟩, ⟨"b"⟩, ⟨"c\x1fd"⟩⟩ ⟨"e"⟩,
   by
    intro h
    injection h with _ h2
    injection h2 with h3
    exact absurd h3 (by decide),
   by decide⟩

/-- A renaming of node keys that keeps canonical key bytes equal exactly when
they were equal: two renamed keys have equal canonical bytes if and only if the
original keys had equal canonical bytes. Stated on bytes, the form the engine
compares keys in. -/
def KeyFaithful (ρ : NodeKey → NodeKey) : Prop :=
  ∀ a b, (ρ a).canonicalKeyBytes = (ρ b).canonicalKeyBytes ↔
    a.canonicalKeyBytes = b.canonicalKeyBytes

/-- The identity renaming is faithful. -/
theorem keyFaithful_id : KeyFaithful id :=
  fun _ _ => Iff.rfl

/-- A composite of faithful renamings is faithful. -/
theorem keyFaithful_comp {ρ σ : NodeKey → NodeKey}
    (hρ : KeyFaithful ρ) (hσ : KeyFaithful σ) : KeyFaithful (ρ ∘ σ) :=
  fun a b => (hρ (σ a) (σ b)).trans (hσ a b)

/-- LAW 4 (stated, not proved): with free keys, a faithful key renaming leaves
every per-dimension graph digest unchanged. `gk` is the graph's own key and `gk'`
the renamed graph's key; neither is hashed.

A proof needs (i) that no key is written into a payload when `keys = free`,
through `local`, the fold and the graph digest, and (ii) that a faithful
renaming permutes the sorted-by-key node order, which Law 1 absorbs.

The law needs no `CollisionOn`. It concludes that digests are equal, which
follows from the hashed bytes being equal, because hashing is a function. Only a
law that goes from equal digests back to equal inputs needs the hash assumption.
It needs no bound on the width of a value or a length either, for the same
reason. One width does matter and is required as a hypothesis: node ids are
`u32` (`View.build`), so in a graph with 2^32 nodes or more two nodes share an
id, which nodes do depends on the key order, and a renaming can change that
order. No Rust value has that many nodes, so `g.nodes.length < 2 ^ 32` is part
of the statement.

The alternative not taken is to make `Name` carry its validity, which removes
the two-keys-one-spelling case at the type level (see the section comment). -/
def FreeKeysRenameInvariant : Prop :=
  ∀ (policy : HashPolicy) (gk gk' : GraphKey) (g : Graph)
    (dims : List Dimension) (ρ : NodeKey → NodeKey),
    policy.keys = Keys.free →
    KeyFaithful ρ →
    g.graphKey = gk →
    g.nodes.length < 2 ^ 32 →
    (Hash.digestGraph policy gk' (renameKeys ρ gk' g) dims).map (·.graph)
      = (Hash.digestGraph policy gk g dims).map (·.graph)

/-! ##############################################################
    ## Law 5: colour refinement
    ##############################################################

Colour refinement gives every member of a strongly connected component a colour,
then repeatedly recolours each member by its own colour and its neighbours'
colours. A round can only split colour classes, never merge them. The number of
classes is at most the number of members, so the splitting stops within that
many rounds; `refine` runs with that many rounds of fuel.

Members that end with the same colour are treated as interchangeable. That is
the one approximation in the digest: there are different graphs that colour
refinement cannot tell apart, and they get equal digests. Nothing here claims
otherwise. -/

/-- A colouring of the members: a map from members to colour classes. -/
abbrev MemberColoring := UInt32 → Nat

/-- `c'` refines `c`: members that `c'` gives one colour, `c` gives one colour.
A refinement round always refines. -/
def Refines (members : List UInt32) (c' c : MemberColoring) : Prop :=
  ∀ a ∈ members, ∀ b ∈ members, c' a = c' b → c a = c b

/-- Two colourings split the members into the same classes. -/
def SamePartition (members : List UInt32) (c' c : MemberColoring) : Prop :=
  ∀ a ∈ members, ∀ b ∈ members, (c' a = c' b ↔ c a = c b)

/-- Iterate `f` `n` times. -/
def iter {β : Type} (f : β → β) : Nat → β → β
  | 0,     x => x
  | n + 1, x => iter f n (f x)

/-- LAW 5a (stated, not proved): a step that only ever splits classes leaves
the classes unchanged at some round no later than the number of members. The
colours themselves may keep changing; the classes are what the digest uses.

A proof counts classes: the count never drops under `Refines`, rises on every
round that changes the classes, and is at most `members.length`. -/
def RefinementStabilizes : Prop :=
  ∀ (members : List UInt32) (step : MemberColoring → MemberColoring)
    (c₀ : MemberColoring),
    (∀ c, Refines members (step c) c) →
    ∃ rounds : Nat, rounds ≤ members.length ∧
      SamePartition members (iter step (rounds + 1) c₀) (iter step rounds c₀)

/-! ### Law 5b: the order of the members does not matter

`componentDigest` uses `members` in two places only: the member count
(`members.size`) and the colour list `sortArray lt (amap (color.get ·) members)`.
A permutation of the members preserves the count and permutes the colour list,
and the sort throws the order of that list away (`isort_perm_invariant`). The
comparator is `fun a b => !bytesLt b.bytes a.bytes` on digests, which is total,
transitive and antisymmetric because `bytesLt` is a strict total order on byte
lists (`Laws.Bytes`). -/

theorem amap_toList {α β : Type} (f : α → β) (xs : Array α) :
    (amap f xs).toList = xs.toList.map f := by
  unfold amap
  simp

/-- The colour comparator is total, transitive and antisymmetric, for any strict
order that is asymmetric, transitive and trichotomous. -/
theorem notLt_order {α : Type} (lt : α → α → Bool)
    (asymm : ∀ a b, lt a b = true → lt b a = false)
    (trans : ∀ a b c, lt a b = true → lt b c = true → lt a c = true)
    (trich : ∀ a b, lt a b = true ∨ lt b a = true ∨ a = b) :
    (∀ x y, (!lt y x) = true ∨ (!lt x y) = true) ∧
    (∀ x y z, (!lt y x) = true → (!lt z y) = true → (!lt z x) = true) ∧
    (∀ x y, (!lt y x) = true → (!lt x y) = true → x = y) := by
  refine ⟨?_, ?_, ?_⟩
  · intro x y
    cases h : lt y x
    · exact Or.inl rfl
    · have := asymm y x h
      rw [this]
      exact Or.inr rfl
  · intro x y z hyx hzy
    cases h : lt z x
    · rfl
    · exfalso
      cases hyx' : lt y x
      · cases hzy' : lt z y
        · rcases trich y z with hyz | hzy2 | hyz
          · have := trans y z x hyz h
            rw [hyx'] at this
            exact Bool.noConfusion this
          · rw [hzy'] at hzy2
            exact Bool.noConfusion hzy2
          · subst hyz
            rw [hyx'] at h
            exact Bool.noConfusion h
        · rw [hzy'] at hzy
          exact Bool.noConfusion hzy
      · rw [hyx'] at hyx
        exact Bool.noConfusion hyx
  · intro x y hyx hxy
    rcases trich x y with h | h | h
    · rw [h] at hxy
      exact Bool.noConfusion hxy
    · rw [h] at hyx
      exact Bool.noConfusion hyx
    · exact h

/-- The comparator `sortArray` uses on colours, as a strict order on digests. -/
def colorLt (a b : Digest) : Bool := bytesLt a.bytes b.bytes

theorem colorLt_asymm (a b : Digest) (h : colorLt a b = true) : colorLt b a = false := by
  unfold colorLt at *
  rw [bytesLt_eq_lexLt] at h ⊢
  exact lexLt_asymm _ _ h

theorem colorLt_trans (a b c : Digest) (h1 : colorLt a b = true) (h2 : colorLt b c = true) :
    colorLt a c = true := by
  unfold colorLt at *
  rw [bytesLt_eq_lexLt] at h1 h2 ⊢
  exact lexLt_trans _ _ _ h1 h2

theorem colorLt_trich (a b : Digest) :
    colorLt a b = true ∨ colorLt b a = true ∨ a = b := by
  unfold colorLt
  rw [bytesLt_eq_lexLt, bytesLt_eq_lexLt]
  rcases lexLt_trichotomy a.bytes.data.toList b.bytes.data.toList with h | h | h
  · exact Or.inl h
  · exact Or.inr (Or.inl h)
  · exact Or.inr (Or.inr (digest_ext h))

/-- LAW 5b (PROVED, as equality of results): permuting the members of a component
does not change `componentDigest`, whatever the policy, dimension, internal edges
and colour map. The result is the same `Hashing Digest`, so the result and the byte
strings hashed are the same. -/
theorem component_digest_eq
    (policy : HashPolicy) (dimension : Dimension)
    (members₁ members₂ : Array UInt32) (internal : Array Hash.InternalEdge)
    (color : Hash.ColorMap)
    (h : members₁.toList ~ members₂.toList) :
    Hash.componentDigest policy dimension members₁ internal color
      = Hash.componentDigest policy dimension members₂ internal color := by
  obtain ⟨total, trans, antisymm⟩ := notLt_order colorLt colorLt_asymm colorLt_trans colorLt_trich
  have hsize : members₁.size = members₂.size := by
    have := h.length_eq
    simpa only [Array.length_toList] using this
  have hcol : sortArray (fun a b => bytesLt a.bytes b.bytes) (amap (fun m => color.get m) members₁)
      = sortArray (fun a b => bytesLt a.bytes b.bytes) (amap (fun m => color.get m) members₂) := by
    unfold sortArray
    congr 1
    rw [amap_toList, amap_toList]
    exact isort_perm_invariant _ total trans antisymm (h.map _)
  unfold Hash.componentDigest
  rw [hcol, hsize]

/-- LAW 5b (PROVED): a component's digest does not depend on the order its
members are listed in, because the colours are sorted before they are hashed and
the member count is the same. Stated on the hex form of the digest. -/
theorem component_digest_order_free
    (policy : HashPolicy) (dimension : Dimension)
    (members₁ members₂ : Array UInt32) (internal : Array Hash.InternalEdge)
    (color : Hash.ColorMap)
    (h : members₁.toList ~ members₂.toList) :
    (Hash.componentDigest policy dimension members₁ internal color).map (·.toHex)
      = (Hash.componentDigest policy dimension members₂ internal color).map (·.toHex) := by
  rw [component_digest_eq policy dimension members₁ members₂ internal color h]

/-! ### The root of a set of digests does not depend on the order of the list

`setRoot` sorts its leaves with `sortArray` and the comparator
`fun a b => bytesLt a.bytes b.bytes`, then removes adjacent repeats and reduces
pairwise. Everything after the sort is a function of the sorted list, so a
permutation of the leaves, which `isort_perm_invariant` removes, cannot change
the root. (That adding a leaf that is already present changes nothing is not
proved here: it needs a fact about `dedupSorted` on sorted lists with a repeated
element.) -/

/-- PROVED: `setRoot` gives the same digest for any two orderings of its
leaves. -/
theorem setRoot_perm_invariant {xs ys : List Digest} (h : xs ~ ys) :
    setRoot xs = setRoot ys := by
  obtain ⟨total, trans, antisymm⟩ := notLt_order colorLt colorLt_asymm colorLt_trans colorLt_trich
  have hsort : sortArray (fun a b => bytesLt a.bytes b.bytes) xs.toArray
      = sortArray (fun a b => bytesLt a.bytes b.bytes) ys.toArray := by
    unfold sortArray
    congr 1
    exact isort_perm_invariant _ total trans antisymm h
  unfold setRoot
  rw [hsort]

/-! ##############################################################
    ## Law 6: the encoding, and the hash assumption
    ##############################################################

Every variable-length field in a record is written with its length first, every
value with a tag, and every record starts with a header naming the schema
version, recipe, bin, keys mode and record tag. So the bytes of a record can be
read back in one way only, and records of different kinds never share bytes.

Equal digests then mean equal records only if the hash does not collide on the
records in question. That is an assumption about a set of inputs. -/

/-- No two byte strings in `inputs` have the same digest. A statement that
needs collision freedom takes this as a hypothesis about the inputs it talks
about. Over all byte strings it is false for any hash of fixed size, so it is
never an axiom. -/
def CollisionFreeOn (inputs : ByteArray → Prop) : Prop :=
  ∀ a b : ByteArray, inputs a → inputs b →
    (Encode.digestBytes a).toHex = (Encode.digestBytes b).toHex → a.toList = b.toList

/-- Two keys modes with the same spelling bytes have the same spelling: the two
spellings, `bound` and `free`, are different byte strings. -/
theorem keys_asStr_of_bytes_eq {k k' : Keys}
    (h : k.asStr.toUTF8.data.toList = k'.asStr.toUTF8.data.toList) : k.asStr = k'.asStr := by
  cases k <;> cases k' <;> first | rfl | exact absurd h (by decide)

theorem keys_asStr_size (k : Keys) : k.asStr.utf8ByteSize < 2 ^ 64 := by
  cases k <;> decide

theorem magic_size : Encode.magic.utf8ByteSize < 2 ^ 64 := by decide

/-- LAW 6 (PROVED): the record header determines the schema version, recipe,
bin, keys mode and record tag. Two headers with the same bytes were written for
the same things.

The statement is about the UTF-8 bytes of the text fields. Every text field is
written as its byte length modulo 2^64 followed by its bytes, so a field of 2^64
bytes or more can have the same encoding as a shorter one; each field is
therefore required to be shorter than 2^64 bytes. Without the bound the
statement is false: two field lists whose lengths differ by exactly 2^64, with
the longer one reading as the shorter one followed by the next field's length,
write the same bytes. No such pair can be built without a string of 2^64 bytes,
so the bound is recorded here and not by an example.

The proof reads the header field by field (`recordBytesIn_toList`), cancelling
each length-prefixed field with `strBytes_cancel` and the four-byte schema
version with `leBytes_cancel`. -/
theorem header_separates
    (p p' : HashPolicy) (bin bin' tag tag' : String)
    (hr : p.recipe.asStr.utf8ByteSize < 2 ^ 64) (hr' : p'.recipe.asStr.utf8ByteSize < 2 ^ 64)
    (hb : bin.utf8ByteSize < 2 ^ 64) (hb' : bin'.utf8ByteSize < 2 ^ 64)
    (ht : tag.utf8ByteSize < 2 ^ 64) (ht' : tag'.utf8ByteSize < 2 ^ 64)
    (h : (Encode.recordBytesIn p bin tag id).data.toList
        = (Encode.recordBytesIn p' bin' tag' id).data.toList) :
    p.schemaVersion = p'.schemaVersion ∧ p.recipe.asStr.toUTF8 = p'.recipe.asStr.toUTF8 ∧
      bin.toUTF8 = bin'.toUTF8 ∧ p.keys.asStr = p'.keys.asStr ∧ tag.toUTF8 = tag'.toUTF8 := by
  rw [recordBytesIn_toList, recordBytesIn_toList] at h
  obtain ⟨_, h1⟩ := strBytes_cancel magic_size magic_size h
  have hv : p.schemaVersion.toNat < 256 ^ 4 := by
    have := UInt32.toNat_lt p.schemaVersion
    omega
  have hv' : p'.schemaVersion.toNat < 256 ^ 4 := by
    have := UInt32.toNat_lt p'.schemaVersion
    omega
  obtain ⟨e1, h2⟩ := leBytes_cancel hv hv' h1
  obtain ⟨e2, h3⟩ := strBytes_cancel hr hr' h2
  obtain ⟨e3, h4⟩ := strBytes_cancel hb hb' h3
  obtain ⟨e4, h5⟩ := strBytes_cancel (keys_asStr_size p.keys) (keys_asStr_size p'.keys) h4
  obtain ⟨e5, _⟩ := strBytes_cancel ht ht' (r := []) (r' := [])
    (by simpa only [List.append_nil] using h5)
  exact ⟨UInt32.toNat_inj.1 e1, toUTF8_eq_of_toList_eq e2, toUTF8_eq_of_toList_eq e3,
    keys_asStr_of_bytes_eq e4, toUTF8_eq_of_toList_eq e5⟩

/-- LAW 6, on strings: under the same bounds, the headers determine the recipe,
bin and tag as strings. `String.toUTF8` is injective (`String.toByteArray_inj`). -/
theorem header_separates_strings
    (p p' : HashPolicy) (bin bin' tag tag' : String)
    (hr : p.recipe.asStr.utf8ByteSize < 2 ^ 64) (hr' : p'.recipe.asStr.utf8ByteSize < 2 ^ 64)
    (hb : bin.utf8ByteSize < 2 ^ 64) (hb' : bin'.utf8ByteSize < 2 ^ 64)
    (ht : tag.utf8ByteSize < 2 ^ 64) (ht' : tag'.utf8ByteSize < 2 ^ 64)
    (h : (Encode.recordBytesIn p bin tag id).data.toList
        = (Encode.recordBytesIn p' bin' tag' id).data.toList) :
    p.schemaVersion = p'.schemaVersion ∧ p.recipe.asStr = p'.recipe.asStr ∧
      bin = bin' ∧ p.keys.asStr = p'.keys.asStr ∧ tag = tag' := by
  obtain ⟨a, b, c, d, e⟩ := header_separates p p' bin bin' tag tag' hr hr' hb hb' ht ht' h
  exact ⟨a, String.toByteArray_inj.1 b, String.toByteArray_inj.1 c, d,
    String.toByteArray_inj.1 e⟩

/-! ##############################################################
    ## Law 7: the exact address of an ordered forest
    ##############################################################

A wrong acceptance needs two different graphs with one exact address. This law
says that cannot happen for a graph whose nodes form an ordered forest, unless two different
byte strings that the two address computations hash have one digest. It is stated,
not proved.

An ordered forest is a graph that is a set of ordered trees: valid, with only
child edges, each node under at most one parent, siblings told apart by
`(label, ordinal)`, and no child cycle. For such graphs colour refinement is
expected to tell every two different graphs apart, so an exact address
identifies the graph at the facet, up to renaming of node keys.

"The same at the facet" is `SameAtFacet`: a renaming of node keys that is a
bijection between the nodes of the two graphs and that carries every node and
every child edge of the first graph onto the second, comparing only what the
facet's dimensions look at. Node keys are compared by canonical key bytes, as
the engine does (`NodeKey` has no equality of its own). -/

/-- Two node keys have the same canonical bytes. This is the only way the
engine compares keys. -/
def SameKey (a b : NodeKey) : Prop :=
  a.canonicalKeyBytes = b.canonicalKeyBytes

/-- The graph passes `Graph.validate`: no two nodes share a key, and every child
and edge endpoint is a node of the graph. -/
def ValidGraph (g : Graph) : Prop :=
  g.validate = Except.ok ()

/-- The graph has no edges besides child edges. Reference, dependency, call, data
and origin edges are excluded, and so are the graph and control roles, since the
digest reads those and `SameAtFacet` does not compare them. -/
def OnlyChildEdges (g : Graph) : Prop :=
  g.edges = []

/-- Every node is the child in at most one child edge, so it has at most one
parent and is placed under that parent once. Any two different entries of the
child edge list name different children. -/
def AtMostOneParent (g : Graph) : Prop :=
  g.children.Pairwise (fun c₁ c₂ => ¬ SameKey c₁.child c₂.child)

/-- The children of one parent are told apart by their `(label, ordinal)`: two
different child edges with the same parent differ in label or in ordinal. -/
def SiblingsDistinct (g : Graph) : Prop :=
  g.children.Pairwise (fun c₁ c₂ =>
    SameKey c₁.parent c₂.parent → ¬ (c₁.label = c₂.label ∧ c₁.ordinal = c₂.ordinal))

/-- One step down the tree: `a` is the parent and `b` the child of some child
edge, keys compared by canonical bytes. -/
def ChildStep (g : Graph) (a b : NodeKey) : Prop :=
  ∃ c ∈ g.children, SameKey c.parent a ∧ SameKey c.child b

/-- No node is below itself: there is no cycle of child edges. -/
def NoChildCycle (g : Graph) : Prop :=
  ∀ k : NodeKey, ¬ Relation.TransGen (ChildStep g) k k

/-- An ordered forest: a valid graph with only child edges, each node under at
most one parent, siblings told apart by `(label, ordinal)`, and no child
cycle. -/
def OrderedForest (g : Graph) : Prop :=
  ValidGraph g ∧ OnlyChildEdges g ∧ AtMostOneParent g ∧ SiblingsDistinct g ∧
    NoChildCycle g

/-- The renaming `ρ` is injective on the nodes of `g₁`: two nodes of `g₁` that
are sent to the same key already have the same key. -/
def KeyMapInjective (ρ : NodeKey → NodeKey) (g₁ : Graph) : Prop :=
  ∀ n ∈ g₁.nodes, ∀ n' ∈ g₁.nodes, SameKey (ρ n.key) (ρ n'.key) → SameKey n.key n'.key

/-- The renaming `ρ` is onto the nodes of `g₂`: every node of `g₂` is the image
of some node of `g₁`. -/
def KeyMapOnto (ρ : NodeKey → NodeKey) (g₁ g₂ : Graph) : Prop :=
  ∀ m ∈ g₂.nodes, ∃ n ∈ g₁.nodes, SameKey (ρ n.key) m.key

/-- The two nodes have the same kind, when the structure dimension is among
`dims`. The kind is a structural fact. -/
def KindAgreesAt (dims : List Dimension) (n m : Node) : Prop :=
  Dimension.structure_ ∈ dims → n.kind = m.kind

/-- The two nodes have the same fields in the dimensions of `dims`, as lists up
to permutation. The order of a node's fields is not a fact about it. -/
def FieldsAgreeAt (dims : List Dimension) (n m : Node) : Prop :=
  (n.fields.filter (fun f => dims.contains f.dimension)).Perm
    (m.fields.filter (fun f => dims.contains f.dimension))

/-- Every node of `g₁` is sent by `ρ` to a node of `g₂` that agrees with it at
`dims`: the same kind (when the structure dimension is in `dims`) and the same
fields of the dimensions in `dims`. -/
def NodesAgreeAt (dims : List Dimension) (ρ : NodeKey → NodeKey) (g₁ g₂ : Graph) :
    Prop :=
  ∀ n ∈ g₁.nodes, ∃ m ∈ g₂.nodes,
    SameKey (ρ n.key) m.key ∧ KindAgreesAt dims n m ∧ FieldsAgreeAt dims n m

/-- The child edges of the two graphs correspond under `ρ`: every child edge of
`g₁` has a child edge of `g₂` between the renamed parent and child with the same
label and ordinal, and every child edge of `g₂` arises this way. -/
def ChildEdgesCorrespond (ρ : NodeKey → NodeKey) (g₁ g₂ : Graph) : Prop :=
  (∀ c ∈ g₁.children, ∃ c' ∈ g₂.children,
    SameKey (ρ c.parent) c'.parent ∧ SameKey (ρ c.child) c'.child ∧
      c.label = c'.label ∧ c.ordinal = c'.ordinal) ∧
  (∀ c' ∈ g₂.children, ∃ c ∈ g₁.children,
    SameKey (ρ c.parent) c'.parent ∧ SameKey (ρ c.child) c'.child ∧
      c.label = c'.label ∧ c.ordinal = c'.ordinal)

/-- The two graphs are the same once only the facts of the dimensions in `dims`
are kept: some renaming `ρ` of node keys (1) is injective on the nodes of `g₁`
and onto the nodes of `g₂`, (2) sends every node of `g₁` to a node of `g₂` with
the same kind and `dims` fields, and (3) carries the child edges of one graph
onto those of the other with equal label and ordinal. The graph keys are not
compared.

The node of `g₂` that a node is sent to is given by an existential, so that a
graph with a repeated node key is still the same as itself (such a graph is not
valid, and no law here concerns it). -/
def SameAtFacet (dims : List Dimension) (g₁ g₂ : Graph) : Prop :=
  ∃ ρ : NodeKey → NodeKey,
    (KeyMapInjective ρ g₁ ∧ KeyMapOnto ρ g₁ g₂) ∧
    NodesAgreeAt dims ρ g₁ g₂ ∧
    ChildEdgesCorrespond ρ g₁ g₂

/-- A value the encoder writes without loss. Text and bytes are written with their
length as eight bytes (`pushLenBytes`, `pushValue`), so they must be shorter than
2^64; an `i64` is written reduced modulo 2^64 (`pushI64`), so it must be in the
range of `i64`. Booleans and `u64` are written whole. -/
def ValueFits : Value → Prop
  | .text s => s.utf8ByteSize < 2 ^ 64
  | .bool _ => True
  | .u64 _ => True
  | .i64 n => -(2 ^ 63) ≤ n ∧ n < 2 ^ 63
  | .bytes b => b.size < 2 ^ 64

/-- Every width the encoder writes for the graph is in range, so that equal bytes
mean equal content. Each clause guards one truncation:

  - `i64` values are in the range of `i64` and every text and bytes value is
    shorter than 2^64 bytes (`ValueFits`);
  - node kinds, child labels and edge labels are shorter than 2^64 bytes (written
    with an eight-byte length);
  - field names are shorter than 2^64 - 32 bytes: the joint pass writes a field
    name behind a `<dimension>/` prefix, at most 32 bytes long;
  - the canonical bytes of every node key are shorter than 2^64 bytes;
  - the number of nodes, the number of fields of every node, and the number of
    child and other edges together are below 2^32 (counts are written as `u32`,
    and node ids are `u32`).

The node key clause matters only with bound keys, and the edge label clause and
the edge count only for a graph with edges besides child edges. Law 7 has free
keys and no such edges; the clauses are kept so that the definition says the same
thing for every graph.

This mirrors the bound in `header_separates`. Without it `SameAtFacet` is not a
consequence of equal bytes: two fields holding `0` and `2^64` as `i64` are written
alike (`pushValue_i64_wraps`) and are not the same at a facet. No value held in
Rust can break the bounds. -/
def FitsWidths (g : Graph) : Prop :=
  g.nodes.length < 2 ^ 32 ∧
  g.children.length + g.edges.length < 2 ^ 32 ∧
  (∀ n ∈ g.nodes, n.kind.asStr.utf8ByteSize < 2 ^ 64 ∧
    n.key.canonicalKeyBytes.size < 2 ^ 64 ∧
    n.fields.length < 2 ^ 32 ∧
    ∀ f ∈ n.fields, f.name.asStr.utf8ByteSize + 32 < 2 ^ 64 ∧ ValueFits f.value) ∧
  (∀ c ∈ g.children, c.label.asStr.utf8ByteSize < 2 ^ 64) ∧
  (∀ e ∈ g.edges, e.label.asStr.utf8ByteSize < 2 ^ 64)

/-- Why `FitsWidths` asks for the range of `i64`: the values `0` and `2^64` are
written as the same eight bytes. -/
theorem pushValue_i64_wraps :
    (Encode.pushValue Encode.empty (.i64 0)).data
      = (Encode.pushValue Encode.empty (.i64 (2 ^ 64))).data := by
  have e : ((2 : Int) ^ 64) % Int.ofNat (2 ^ 64) = 0 := by decide
  simp only [Encode.pushValue, Encode.pushI64, e]
  rfl

/-- LAW 7 (stated, not proved): if two ordered forests whose widths fit are hashed
with free keys at one facet, the first with an exact address, and the two address
digests are equal, then the graphs are the same at the facet, or two different byte
strings among those hashed to compute the two addresses (`Hash.graphAddressHashed`
for each graph) have one digest.

A proof needs (i) that for an ordered forest the colouring of the bare shape is
discrete or its classes are exactly the isomorphism classes of ordered trees
(siblings are told apart by `(label, ordinal)`, so refinement separates them),
(ii) that the exact flag is set only then, (iii) that equal bytes hashed for the
two addresses give equal facets, per-dimension digests or joint digest, and
(iv) that unequal bytes with equal digests are a collision in the scope. The
general proof is deferred. -/
def OrderedForestAddressInjective : Prop :=
  ∀ (policy : HashPolicy) (facet : Facet) (g₁ g₂ : Graph) (a₁ a₂ : Address),
    policy.keys = Keys.free →
    OrderedForest g₁ → OrderedForest g₂ →
    FitsWidths g₁ → FitsWidths g₂ →
    Hash.graphAddressWithExactness policy g₁ facet = .ok a₁ →
    Hash.graphAddressWithExactness policy g₂ facet = .ok a₂ →
    a₁.exact = true →
    a₁.address.addressDigest.bytes = a₂.address.addressDigest.bytes →
    SameAtFacet facet.dimensions g₁ g₂ ∨
      CollisionOn (fun b =>
        b ∈ Hash.graphAddressHashed policy g₁ facet ∨
          b ∈ Hash.graphAddressHashed policy g₂ facet)

/-- Sanity: every graph is the same as itself at every facet, by the identity
renaming. -/
theorem sameAtFacet_refl (dims : List Dimension) (g : Graph) : SameAtFacet dims g g := by
  refine ⟨id, ⟨?_, ?_⟩, ?_, ?_⟩
  · intro n _ n' _ h
    exact h
  · intro m hm
    exact ⟨m, hm, rfl⟩
  · intro n hn
    exact ⟨n, hn, rfl, fun _ => rfl, List.Perm.refl _⟩
  · exact ⟨fun c hc => ⟨c, hc, rfl, rfl, rfl, rfl⟩, fun c hc => ⟨c, hc, rfl, rfl, rfl, rfl⟩⟩

/-- Sanity: `SameAtFacet` tells graphs apart. Two graphs with one node each, the
same key and kind, and one field in the constants dimension that holds `true` in
the first graph and `false` in the second, are not the same at a facet whose
dimensions are `[constants]`. -/
example : ∃ g₁ g₂ : Graph, ¬ SameAtFacet [Dimension.constants] g₁ g₂ := by
  let ek : EntityKey := ⟨⟨"k"⟩, ⟨"o"⟩, ⟨"l"⟩⟩
  let one (b : Bool) : Graph :=
    { graphKey := ⟨ek, ⟨"g"⟩⟩
      nodes := [⟨.entity ek, ⟨"n"⟩, [⟨Dimension.constants, ⟨"f"⟩, Value.bool b⟩]⟩]
      children := []
      edges := [] }
  refine ⟨one true, one false, ?_⟩
  rintro ⟨ρ, _, hnodes, _⟩
  obtain ⟨m, hm, _, _, hf⟩ := hnodes _ (List.mem_singleton_self _)
  have hm' : m = ⟨.entity ek, ⟨"n"⟩, [⟨Dimension.constants, ⟨"f"⟩, Value.bool false⟩]⟩ :=
    List.mem_singleton.mp hm
  subst hm'
  have hf2 : [(⟨Dimension.constants, ⟨"f"⟩, Value.bool true⟩ : Field)].Perm
      [(⟨Dimension.constants, ⟨"f"⟩, Value.bool false⟩ : Field)] := hf
  have hmem := hf2.mem_iff.mp (List.mem_singleton_self _)
  have heq := List.mem_singleton.mp hmem
  injection heq with _ _ hv
  injection hv with hb
  exact Bool.noConfusion hb

end Laws
end Riffcat
