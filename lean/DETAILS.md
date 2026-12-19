# Lean check: details

Reference for [README.md](README.md): what both implementations compute, what the check compares, the laws, the
modules and the limits. Words such as recipe, facet and keys are defined in the top-level
[command-line page](../docs/command-line.md#words). A digest is a 32-byte BLAKE3 hash.

## What is computed

Rust: `crates/riff-catalog-core/src/hash/`. Lean: `Riffcat/Hash.lean` and `Riffcat/Hash/`. Both take
a graph, a policy (a recipe name and a keys mode) and a set of dimensions, and compute:

1. **Local digests**, per node and dimension: the node's fields in that dimension (sorted), the node
   kind (structure dimension only) and, with bound keys only, the node key. With free keys no key
   bytes enter any digest.
2. **One fold for every graph.** Strongly connected components of the child and `dependency` edges
   are processed, reached components first. Inside a component, colour refinement runs (defined
   below). A node's edges to other components enter its starting colour; edges from other
   components into it do not. The result is one digest per node and dimension.
3. **`graph.full`**, one digest per dimension. Nodes start from their digest from step 2. Colour
   refinement runs over the whole skeleton: child edges (with label and ordinal) and every edge
   except `origin` (with role and label), in both directions. The digest hashes the sorted final
   colours and the sorted edge records written with final colours. The **bare-shape digest** is the
   same computation with no facts and no node kinds.
4. **`mixed_pairs`**, a 32-bit mask with one bit per pair of distinct dimensions (ten pairs for five
   dimensions). Nodes with the same final colour in the bare shape form a group. A pair is flagged
   when, inside one group, both dimensions give different colours to different nodes. A facet that
   contains a flagged pair cannot be answered by combining per-dimension digests: two graphs can
   agree in each dimension and still pair the facts differently.
5. **A joint digest** for a set of dimensions: the graph is rebuilt with the facts of those
   dimensions moved into one dimension (each fact name prefixed by its dimension; node kinds kept
   only if the set contains structure), and `graph.full` of that dimension is taken. One is stored
   for every set of two or more computed dimensions that contains a flagged pair, under a key such
   as `names+types`.
6. **A facet address.** A facet is a policy id and a set of dimensions. Its address is combined
   from the per-dimension `graph.full` digests or, where `mixed_pairs` flags the facet, built from
   the joint digest. The two kinds are hashed under different tags.
7. **Exactness**, never hashed. An address is exact when equal addresses imply the same graph at
   that facet (up to hash collisions), not only graphs that colour refinement cannot tell apart.
   A colouring is *discrete* when every node ends with a colour of its own, read from the final
   colours after refinement has stopped. The bits are: the bare shape is discrete (`shape_discrete`);
   the final colouring of each dimension is discrete (`graph_discrete`); and the colouring of each
   joint graph is discrete (the `discrete` field of a joint pass). `facet_is_exact` decides from
   them: a discrete shape makes every facet exact; a facet that needs the joint pass is exact when
   its joint pass is discrete; a facet that combines is exact when it has one dimension and that
   dimension is discrete. `Address` pairs a facet address with the result.

Colour refinement: every node has a colour, which is a digest. A round replaces each node's colour
by a digest of its own colour, the sorted records of its outgoing edges and the sorted records of
its incoming edges. A record holds the edge's role, label and ordinal and the colour at the other
end. Rounds stop when the number of distinct colours stops growing, or after as many rounds as
there are nodes (inside a component, members). Graphs that colour refinement cannot tell apart get
equal digests. `Riffcat/Hash/Wl.lean` is named after Weisfeiler-Leman, the usual name for this
method.

Each digest is the hash of a record that begins with the string `riffcat`, the schema version, the
recipe, the dimension name (or `shape`), the keys mode and a record tag. `SCHEMA_VERSION` is 3 in
`crates/riff-catalog-core/src/lib.rs` and in `Riffcat/Policy.lean`. Policy ids, facet ids and facet
addresses begin with `riffcat`, the schema version and a tag.

## Running the check

```sh
cd lean
lake build       # builds the library: every module under Riffcat/, including the laws
cd check
lake exe check   # runs the comparison
```

`lean/` is the library package `riffcat` (the audited part). The check program, `check/Main.lean`, is a second Lake
package in `lean/check/` that requires the library from `..`. Run `lake exe check` from `lean/check/`: it reads
`../golden/vectors.json`, `../golden/claims-vectors.json` and `../golden/support-vectors.json` relative to the current
directory. Both packages pin
the toolchain in their own `lean-toolchain` file (currently Lean 4.36.0).
It prints the failing comparisons and exits with status 1 if any fails. A passing run ends with:

```
BLAKE3 self-KATs: PASS (all baked vectors)

lockstep: 2798 checks PASS, 0 FAIL
claims: 17 checks PASS, 0 FAIL
support: 107 checks PASS, 0 FAIL
ALL GREEN: Lean spec matches the Rust corpus byte for byte.
```

2798 is the count on this tree. It changes when the test graphs or the comparisons change. The claims and support
lines have their own counts, so they do not move the lockstep one.

## What the check covers

The test graphs are the 15 vectors in `golden/vectors.json`. Each is hashed under two policies
(recipe `test/1`; keys `bound` and keys `free`), which gives 30 results.

| Compared | Checks |
| --- | --- |
| BLAKE3 against the 15 values baked into `Hash/Blake3Test.lean` (one check for all 15) | 1 |
| BLAKE3 against the Rust `blake3` crate, 15 input lengths | 15 |
| policy ids | 2 |
| `graph.full` digest, 5 dimensions x 30 results | 150 |
| bare-shape digest | 30 |
| `mixed_pairs` mask | 30 |
| number of stored joint digests | 30 |
| each stored joint digest | 64 |
| facets, 4 per result (120), 4 checks each | 480 |
| number of nodes, 30 results | 30 |
| per node: own-facts digests, reached-content digests, component digests (164 nodes x 3) | 492 |
| per node: position of its component (164 nodes) | 164 |
| number of nodes with an address, 2 facets x 30 results | 60 |
| per node: its address at the `full` and `names_types` facets (164 nodes x 2) | 328 |
| number of components, 30 results | 30 |
| per component: members, digests (144 components x 2) | 288 |
| edges between components: the whole list, in order, 30 results | 30 |
| every such edge goes to a lower component index, 30 results | 30 |
| bare shape is discrete (`shape_discrete`), 30 results | 30 |
| number of dimensions with a recorded discreteness, 30 results | 30 |
| the final colouring of a dimension is discrete (`graph_discrete`), 5 dimensions x 30 results | 150 |
| each stored joint pass is discrete (`discrete`) | 64 |
| facets: the `exact` bit together with the address, 120 facets | 120 |
| facets: `facet_exact` from the hashes alone, 120 facets | 120 |
| the one-call `graph_address_with_exactness`, `full` facet, 30 results | 30 |
| total | 2798 |

The facets are `full` (all five dimensions), `names_blind` (all but names), `structure_only` and
`names_types`. Each gets four checks: its id; Lean's choice between combined and joint equals the
recorded one; the function that builds a combined address refuses exactly when a joint digest is
needed; the address digest. Two more checks follow for each facet. First, the `exact` bit of the address
returned by `facetAddressWithExactness` equals the recorded bit, and its address equals the recorded address.
Second, `facetExact`, which has only the hashes and no joint pass, equals the recorded bit for a facet that
combines and is false for a facet that needs the joint pass (the case `facet_exact` cannot answer, and the
reason for `facetAddressWithExactness`). For the `full` facet, `graphAddressWithExactness` (which hashes the
graph itself) is also checked against the recorded address and bit.

The node addresses (`nodeAddresses`) are recorded for two facets only, `full` and `names_types`; both take
the joint pass, which hashes one graph holding all the facet's facts. Each node's address is
checked against the Rust `node_addresses`. The exactness bit that Rust returns with each node address is not
recorded, because the Lean port keeps no per-component `residual` or `tainted` sets.

The test graphs: `empty`; `single_node`; `golden_fixture` (parent, child, `reference` edge);
`dup_children_1_2` and `dup_children_2_1` (a parent with two children under the same label and
ordinal, constants 1, 2 versus 2, 1); `dep_cycle` and `symmetric_scc_with_tail` (2-cycles of
`dependency` edges, the second with an edge leaving the cycle); `two_cycles_chained` (two
2-cycles joined by three `dependency` edges, one of them repeated, under a root with a child in
each); `mixed_values` (text, negative
`i64` and bytes values, an `origin` edge, which `graph.full` leaves out, and a `call` edge);
`joint_pairs_a`, `joint_pairs_b` and `joint_three_way` (children that the bare shape cannot tell
apart, differing in names and types, or in kind, names and a constant); `joint_twins` (three such
children, two of which agree in names and types and differ in a constant, so that the joint pass at
names and types is flagged but not discrete); `joint_unicode_names` (two children as in `joint_pairs_a`,
with non-ASCII field names of 2, 3 and 4 UTF-8 bytes per character, and one name mixing them with ASCII);
`large_mixed`, below.
`u64` and `bool` values occur in `single_node`.

The corpus includes non-ASCII field names at a facet that needs the joint pass (`joint_unicode_names`, free keys).
This matters for the Lean port because the joint pass builds each field name as the dimension name, a slash and the
original name with `strCat`, which goes through UTF-8 bytes and the hand-written decoder `utf8Chars`/`utf8ToString`,
so a decoding error would change a hash. Before this graph the only non-ASCII text in the corpus was a field value,
in a graph whose mask is zero.

`large_mixed` has 45 nodes, 38 child edges and 25 other edges, built by `large_mixed_ops()` in the Rust test. It
holds a chain of 12 nodes, each the only child of the one before; a `call` node with 10 children under distinct
ordinals; fields in all five dimensions, including the structure dimension; a node with a 3300-byte `bytes` field
and an 1100-character text field, whose records are about 3.4 KB (the largest record of the graph, a whole-graph
colour record, is about 7.4 KB); two cycles of `dependency` edges (3 and 5 nodes, the second with a chord), with
edges from the chain, the fan and the first cycle into the others (one repeated), which gives 39 components and
43 edges between them; two cycles of `reference` edges (3 and 4 nodes), which components ignore; one `call`, one
`data` and one `origin` edge; and structurally identical sibling subtrees (three under distinct ordinals, two
under one label and ordinal). Its mask is 0 under both keys modes.

Under free keys `joint_pairs_a`, `joint_pairs_b` and `joint_three_way` have masks 32, 32 and 19, and
`joint_twins` has mask 176. The `full` and `names_types`
facets (first two) and the `full` and `names_blind` facets (third) are answered by the joint digest.
Under bound keys the keys tell the children apart, and every mask is 0, as it is for all other
results.

The per-node digests (`local`, `tree`, and the digests of the node's component) and the components
(members, in any order, and digests) are compared one by one, so a difference is reported at the node and
dimension where it arises. Before they were recorded, they were checked only through `graph.full`.

The condensation is compared as well: each node's component position, and the edges between components
(the child and `dependency` edges whose ends lie in different components), as one list in the order
Rust keeps them in: by source component, target component, source and target key, role, label, ordinal.
A repeated edge is listed twice. Component positions are compared exactly, which relies on `Scc.lean`
reproducing the Rust emission order.

Not compared: the final colour of each component member, which Rust reports for debugging and Lean does not
keep. Also not compared, and with no Lean counterpart: units and JSON reading and writing, recipe
declarations, indexes, and `ArtifactRef` URIs. Of the claims crate the ids and the support rule are ported, see
below.

### The `support:` line

`golden/support-vectors.json` holds 107 cases, one check each, compared on a line of their own after `claims:`.
The check reads each case, recomputes it and compares the Lean result with the one Rust wrote.

| Compared | Checks |
| --- | --- |
| `support` over a list of evidence records, a predicate match, an acceptance and a list of checks | 64 |
| `set_root` over a list of leaves | 18 |
| `Support.and` over a pair of supports | 25 |
| total | 107 |

A support case holds the records as `kind`, `id`, `predicate`, `scope`, `verdict`, `basis` and `subject_exact`; the
predicate match as a name and an optional definition digest; the acceptance as its four sets
(`assumed_roots`, `domains`, `bases`, `exact_bases`); the checks as the records Rust writes to JSON; and the result
as `supported`, `unsupported` or `refuted` with the id Rust reports. The behaviours are listed in the README. The
set-root cases hold 0, 1, 2, 3, 4, 5, 6, 7, 8, 9 and 17 leaves (so that levels with an odd count at several
heights occur), a list with repeated leaves, one set of five leaves in three orders, and leaves that differ only in
the first or only in the last byte (so the sort has to read the whole digest). The leaves are 32-byte digests whose
first bytes are not in ascending order. A conjunction case holds two supports and the result Rust
computes, over every pair of five supports.

The support cases are written by `support_cases()` in
`crates/riff-catalog-claims/tests/lean_support_vectors.rs`, and the ids and records in them are made up for the
case, not taken from a corpus. The file begins with `format` (1) and `claims_schema_version` (4); the check refuses
a file written for another claims schema version.

## Laws

`Riffcat/Laws.lean` and the files under `Riffcat/Laws/` (`Sorting`, `Bytes`, `Encoding`, `Hashing`, `Support`) contain `theorem`s,
which Lean has checked, and named propositions (`def ... : Prop`), which say what is expected to hold and are not
proved. A proposition asserts nothing; the files contain no `axiom`. `lake exe check` does not use these
files; `lake build` compiles them. The law numbers are the section headings in `Laws.lean`.

| Law | Status | What it is about |
| --- | --- | --- |
| 1 Order independence (`isort_perm_invariant`, `determinism_*`) | proved | sorting gives one result for every permutation of a list |
| 2 Facets refine (`facet_refinement`) | proved | per-dimension digest maps, not addresses; equal on a set of dimensions implies equal on a subset |
| 2 Facets refine, for addresses (`facet_address_refines`, `FacetAddressRefines`) | proved | two graphs whose combined addresses at a facet have equal digests have equal per-dimension graph digests on the facet's dimensions, or the two byte strings hashed for the two address digests are different and have one digest (`CollisionOn` those two) |
| 3 Transport (`transport_factors`, `transport_respects`) | proved | per-dimension digest maps and `Quot`, not addresses or the hasher; the universal property of a quotient |
| 4 Free keys (`FreeKeysRenameInvariant`) | stated | renaming node keys by a renaming that is faithful on canonical key bytes (`KeyFaithful`) leaves every per-dimension graph digest unchanged, for graphs with fewer than 2^32 nodes |
| 4 sanity (`keyFaithful_id`, `keyFaithful_comp`) | proved | the identity and composites of faithful renamings are faithful |
| 5a Refinement stops (`RefinementStabilizes`) | stated | colour refinement stops splitting within as many rounds as there are members |
| 5b Member order (`component_digest_order_free`) | proved | `componentDigest` returns the same result for every ordering of the member list |
| 6 Header (`header_separates`) | proved | the record header bytes determine schema version, recipe, bin, keys mode and tag, for text fields shorter than 2^64 bytes |
| 7 Ordered forests (`OrderedForestAddressInjective`) | stated | with free keys, two ordered forests whose widths fit (`FitsWidths`) and whose address digests are equal, the first address being exact, are the same at the facet (`SameAtFacet`), or two different byte strings among those hashed to compute the two addresses have one digest (`CollisionOn` that set) |
| 7 sanity (`sameAtFacet_refl`, and an `example` that two one-node graphs with different constants fields are not `SameAtFacet`) | proved | `SameAtFacet` holds of a graph and itself, and does tell graphs apart |
| set roots (`setRoot_perm_invariant`) | proved | `setRoot` returns the same digest for any two orderings of its leaves |
| `collisionOn_mono`, `collisionOn_pair_iff`, `not_collisionOn_pair_self`, `pushValue_i64_wraps` | proved | non-vacuity of the collision scope: for two byte strings the disjunct says exactly that they differ and collide, for one byte string it is false, and two `i64` values that differ by 2^64 are written alike (the reason for `FitsWidths`) |
| `CollisionFreeOn`, `CollisionOn` | definitions | the hash assumption: of a set of inputs, and as "two different byte strings in this set have one digest" in the laws |

### Proved

`#print axioms` for every theorem in these files lists only `propext` and `Quot.sound`, or
nothing. None of them depends on `sorryAx`.

- `isort_perm_invariant` (Law 1, `Sorting.lean`): insertion sort (`isort`) with a total, transitive,
  antisymmetric comparator returns the same list for any two permutations of an input. Helper
  lemmas in the same file: `ins_perm`, `isort_perm`, `sorted_singleton`, `mem_ins`, `Sorted_ins`,
  `Sorted_isort`, `le_refl_of_total`, `sorted_head_bound`, `sorted_tail`, `sorted_perm_eq`.
- `determinism_records`, `determinism_fields`, `determinism_nodes` (Law 1): the same statement for
  lists of byte arrays, of `Field` and of `Node`.
- `facet_refinement` (Law 2): if two per-dimension digest maps agree on every dimension of a list,
  they agree on every dimension of any sublist.
- `facet_refinement_projection` (Law 2): then the lists of (dimension, digest) pairs over the
  sublist are equal.
- `facet_address_refines` (Law 2, for addresses; `FacetAddressRefines` is the same statement in `∀` form, proved as
  `facetAddressRefines`): for two graphs hashed with every dimension under one policy, and combined addresses
  `a₁`, `a₂` at one facet (`GraphHashes.facetAddress`, which refuses a facet that needs the joint pass), if the two
  address digests are equal then the per-dimension graph digests agree on every dimension of the facet (`EqAtFacet`),
  or `CollisionOn` the two byte strings `a₁.addressBytes` and `a₂.addressBytes`. `FacetAddress.addressBytes` is the
  byte string `addressDigest` hashes (`addressDigest_eq`). The facet id's bytes are not in the scope: both addresses
  are at one facet, so the facet id is one value on both sides, and the proof uses no injectivity of the hash for it.
  The proof (`Laws/Hashing.lean`) has six steps. `Blake3.hash_size`: every digest has 32 bytes. `Hashing.Post` and
  `digestGraph_widths`: every digest in the per-dimension map of a successful `digestGraph` has 32 bytes, read off
  the definitions with a postcondition on hashing computations (rules for `pure`, `bind`, `hashLogged` and the list
  fold). `facetAddress_spec`: a combined address is the facet with the list of its dimensions, in order, each with
  the digest the graph hashes hold. `addressBytes_combined`: the bytes of a combined address are a prefix that depends
  on the facet alone, then each dimension's name (length first) and its 32-byte digest. `entries_cancel`: equal bytes
  then give equal entries, with no bound on the names because they are the same on both sides. Last, a case split
  on whether the two byte strings are equal, which is decidable: equal gives `EqAtFacet`, unequal with equal digests
  is the collision.
- `collisionOn_mono`, `collisionOn_pair_iff`, `not_collisionOn_pair_self`: a collision in a smaller scope is a
  collision in a larger one; for a scope of two byte strings `p` and `q`, `CollisionOn` holds exactly when `p` and
  `q` differ and have one digest; for a scope of one byte string it is false. These are the check that the scope
  is not vacuous: over all byte strings `CollisionOn` is true by counting, and over these scopes it is not.
- `pushValue_i64_wraps`: `Value.i64 0` and `Value.i64 (2^64)` are written as the same bytes (`pushI64` reduces
  modulo 2^64).
- The join law of the support rule (`Laws/Support.lean`), stated for the Lean `support`, not for a model of it:

  ```lean
  theorem support_append (xs ys : List Evidence) (w : PredicateMatch) (a : Acceptance) (r : RefutedTargets) :
      support (xs ++ ys) w a r = Support.join (support xs w a r) (support ys w a r)
  ```

  `Support.join` is the larger of two results in the order unsupported, supported, refuted, and of two refuted
  results the one with the smaller id (Rust `Ord::min` on the digest). `Support.join_assoc`, `join_comm`,
  `join_idem`, `join_unsupported_left` and `join_unsupported_right` say that it is associative, commutative and
  idempotent with unsupported as identity. The proof goes through `Tally.foldl_eq` (a fold from any state equals
  that state combined with the fold from the empty state) and `Digest.min_assoc`, `min_comm` and `min_idem`. Those
  need the byte order to be a strict total order, which is proved for all byte arrays and not only for 32-byte
  digests: `bytesLt_eq_lexLt` (the executed `bytesLt` is the lexicographic order on the byte lists), then
  `lexLt_asymm`, `lexLt_trans` and `lexLt_trichotomy`. Nothing is assumed about the order.
- `component_digest_order_free` (Law 5b, `Laws.lean`): for two member lists that are permutations of each other,
  `componentDigest` returns the same result (`component_digest_eq` states it as equality of the `Hashing` computations,
  `component_digest_order_free` on the hex form). `componentDigest` uses `members` only through the member count
  and the colour list, which it sorts with `sortArray`. A permutation keeps the count and permutes the list, and
  `isort_perm_invariant` removes the order. The comparator is total, transitive and antisymmetric because `bytesLt`
  is a strict total order (`Laws/Bytes.lean`, where `bytesLt_eq_lexLt` and the `lexLt` lemmas live). Helper:
  `amap_toList`, `notLt_order`.
- `header_separates` (Law 6, `Laws.lean`): if two record headers (`recordBytesIn` with an empty payload) have the
  same bytes, they have the same schema version, the same recipe, bin and record tag as UTF-8 bytes, and the same
  keys mode. The recipe, bin and tag must each be shorter than 2^64 bytes: `pushStr` writes the length modulo 2^64,
  so without the bound two field lists whose lengths differ by 2^64 can write the same bytes (no such pair is
  built, since it needs a string of 2^64 bytes). `header_separates_strings` states the same with string equality
  (`String.toUTF8` is injective). The proof goes through `Laws/Encoding.lean`: `pushLe_toList` and
  `pushLenBytes_toList` (what the pushers append, on `ByteArray.data.toList`, with `leBytes` the list of the low
  bytes of a number), `leBytes_inj`, `lenBytes_cancel` and `strBytes_cancel` (a length prefix, its bytes and the rest
  read back in one way), and `recordBytesIn_toList` (the header field by field: magic, schema version, recipe, bin,
  keys mode, tag).
- `transport_factors` (Law 3): a function on digest maps that gives equal results for maps that
  agree on the dimensions of a facet factors through the quotient by "agree on those dimensions"
  (`Quot.lift`). The proof is `rfl`.
- `transport_respects` (Law 3): conversely, a function that factors through that quotient gives
  equal results for maps that agree on those dimensions.

- `setRoot_perm_invariant` (`Laws.lean`): `setRoot` sorts its leaves with `sortArray` and then works from the sorted
  list alone, so two permutations of a list of digests have the same root. That adding a leaf that is already present
  changes nothing is not proved (it needs a fact about `dedupSorted` on a sorted list with a repeated element).
- `keyFaithful_id`, `keyFaithful_comp` (Law 4): the identity renaming of node keys is faithful, and so is a composite
  of faithful renamings.
- `sameAtFacet_refl` (Law 7): every graph is `SameAtFacet` with itself at every facet, by the identity renaming. An
  `example` next to it shows that two graphs with one node each, the same key and kind and one constants field that
  holds `true` in one and `false` in the other, are not `SameAtFacet` at the facet `[constants]`.

Laws 1 and 3 mention neither `digestGraph` nor the encoding functions, and Law 3 and the digest-map form of Law 2
(`facet_refinement`) are about digest maps, not about addresses. They are about `isort` with an arbitrary
comparator, lists of per-dimension digests and `Quot`. The address form of Law 2 (`facet_address_refines`) is about
`digestGraph`, `GraphHashes.facetAddress` and `FacetAddress.addressBytes` themselves. The engine sorts with
`sortArray` (`Riffcat/Sort.lean`), which runs `isort` with the comparator `fun a b => !lt b a`, so the
sort that is proved is the sort that runs. Laws 5b and 6 are about the Lean functions `componentDigest` and
`recordBytesIn` themselves. For Laws 1 to 3 (the digest-map forms), the connection to the engine is described in comments
in `Laws.lean`; no proof establishes it.

### Stated, not proved

- `FreeKeysRenameInvariant` (Law 4): with free keys, renaming a graph's node keys by a faithful function leaves every
  per-dimension graph digest unchanged, for a graph with fewer than 2^32 nodes. A renaming is faithful (`KeyFaithful`) when two renamed keys have equal
  canonical key bytes exactly when the original keys had. Plain injectivity is not enough: `Name` has an ordinary
  constructor, so a `NodeKey` can hold a name with the unit separator byte, and two different `NodeKey` values can
  then have the same canonical bytes (an `example` in `Laws.lean` builds a pair). The engine compares keys by
  canonical bytes only, so a renaming that sends such a pair to different canonical bytes can turn a graph that
  validates into one that does not. The alternative that was not taken is to make `Name` carry its validity, which
  would remove the pair at the type level.
- `OrderedForestAddressInjective` (Law 7): with `keys = free`, if two graphs are ordered forests (`OrderedForest`),
  both addresses at one facet are computed by `graphAddressWithExactness`, the widths of both graphs fit
  (`FitsWidths`), the first address is exact, and the two address digests are equal, then the graphs are the same at
  the facet (`SameAtFacet`), or `CollisionOn` the byte strings hashed to compute the two addresses
  (`Hash.graphAddressHashed` of each graph: the log of `graphAddressWithExactnessH`, then the facet id's bytes, then
  the address's bytes). `FitsWidths` says every width the encoder writes is in range: `i64` values in the range of
  `i64`; texts, node kinds, child and edge labels and the canonical bytes of node keys, and bytes values, shorter
  than 2^64 bytes; field names shorter than 2^64 - 32 bytes (the joint pass writes them behind a `<dimension>/`
  prefix); fewer than 2^32 nodes, fields per node, and child and other edges together (counts are written as `u32`).
  Without it the statement is false in Lean (`pushValue_i64_wraps`), though no value held in Rust can break it. An ordered forest is a valid graph with no edges besides child edges, in which every node is the
  child in at most one child edge, the children of one parent have different `(label, ordinal)`, and no node is below
  itself. `SameAtFacet dims g₁ g₂` says some renaming of node keys is injective on the nodes of `g₁` and onto those
  of `g₂`, sends each node of `g₁` to a node of `g₂` with the same kind (if the structure dimension is in `dims`)
  and the same fields of the dimensions in `dims` up to permutation, and carries child edges onto child edges with
  equal label and ordinal in both directions. The graph key is not compared. A proof needs the colouring of an
  ordered forest to separate everything the facet commits, the exact flag to be set only then, and a reading of the
  hashed bytes; the general proof is deferred. The statement is in the "conclusion or a collision" form because a
  collision-freeness hypothesis over all byte strings is false, and the collision is in a named finite set: over all
  byte strings a collision exists by counting, so the disjunct would be true and the law empty.
- `RefinementStabilizes` (Law 5a): a recolouring step that only ever splits colour classes leaves
  the classes unchanged at some round no later than the number of members.

Law 5b says nothing about which graphs colour refinement can tell apart; there are different graphs it gives the
same colours.

- `CollisionFreeOn inputs`: no two byte strings in `inputs` have the same digest. This is the hash
  assumption, to be taken as a hypothesis about a stated set of inputs. Over all byte strings it is
  false for any hash of fixed size.
- `CollisionOn inputs`: two different byte strings in `inputs` have the same `digestBytes`. The laws about
  addresses conclude "the statement holds, or `CollisionOn` the byte strings the computation hashed". The set is
  not described separately from the code: the hashing functions run in the state monad `Hashing`, which records
  each byte string at the one place the pipeline calls BLAKE3 (`Encode.hashLogged`), and the plain functions the
  check and the laws use (`digestGraph`, `jointPasses`, `Hash.facetAddress`, `Hash.facetAddressWithExactness`,
  `Hash.graphAddressWithExactness`, `nodeAddresses`) are the monadic ones (`digestGraphH` and the like) with the log
  dropped, by definition (`Hashing.result`). So the set cannot drift from the pipeline, and nothing needs to be proved
  about the log. The law 4 statement (`FreeKeysRenameInvariant`) needs no `CollisionOn`: it
  concludes equal digests from equal bytes, which holds because hashing is a function. The one width it depends on is
  the node count, because node ids are `u32` (`View.build`), so the statement requires `g.nodes.length < 2^32`.

Earlier versions of the file gave these as axioms. Two were false as written (the refinement law
had a counterexample, so the axioms were inconsistent together; the key-renaming law lacked a
hypothesis), and the encoding law followed from the hash axiom without saying anything about the
encoding. The statements above replace them.

## Regenerating the vectors

```sh
lean/scripts/regen-vectors.sh
```

The script runs, from the repository root,
`cargo test -p riff-catalog-core --test lean_vectors -- --ignored --nocapture`, which rewrites
`lean/golden/vectors.json`. The test graphs are defined in `corpus()` in
`crates/riff-catalog-core/tests/lean_vectors.rs`. Each graph is written to the file as a list of
build operations (`node`, `field`, `child`, `edge`), which `check/Main.lean` replays to rebuild the graph.
For each policy the file also holds the digests listed in the table above, and it holds the BLAKE3
values computed by the `blake3` crate.

The test is marked `#[ignore]`, so `cargo test --workspace` neither regenerates nor reads the file.
After a change to the Rust digest code, regenerate the file and run the check. A change in the
digests means the encoding changed; `crates/riff-catalog-core/tests/golden.rs` states that this
requires a `SCHEMA_VERSION` bump, which `Riffcat/Policy.lean` must follow.

The script also runs `cargo test -p riff-catalog-claims --test lean_support_vectors -- --ignored`, which rewrites
`lean/golden/support-vectors.json` (see "The `support:` line"), and an ordinary test,
`committed_support_vectors_are_current`, fails when that file is stale. It also runs
`cargo test -p riff-catalog-claims --test lean_vectors -- --ignored`, which rewrites
`lean/golden/claims-vectors.json`: 17 records of the claims crate, each as Rust writes it to JSON, with the id
Rust computes (see `vectors()` in `crates/riff-catalog-claims/tests/lean_vectors.rs`). `check/Main.lean` decodes each
record, recomputes its id with `Riffcat/Claims.lean` and compares. The records are 5 subjects (two of them fragments), 7 links,
3 attestations, 1 check and 1 claim; one link (`link_encoding_edge_cases`) holds what the others do not reach: a
joint address, a media name of 2-byte and 3-byte characters, an empty witness payload, and a seed and a count above
2^32; the claim vector also carries the id of the same claim without assumptions,
and both are compared in its one check. A note is not part of any id; the `note` field in the vectors is read by
nobody. An ordinary test, `committed_claims_vectors_are_current`, fails when the committed file differs from what
the code produces. After a change to an id layout, regenerate the file, run the check, and bump
`CLAIMS_SCHEMA_VERSION` in both `crates/riff-catalog-claims/src/lib.rs` and `Riffcat/Claims.lean`. A change to
the core `SCHEMA_VERSION` changes every claims id too, because each starts with the core header.

## Modules

Rust paths are relative to `crates/riff-catalog-core/src/` unless they start with `crates/`.

| Lean module | Mirrors |
| --- | --- |
| `Riffcat/Core.lean`, `Riffcat/Sort.lean` | none (array helpers; the one sort) |
| `Riffcat/Schema.lean` | `crates/riff-catalog-schema/src/{dimension,value,text,key,graph}.rs` |
| `Riffcat/Policy.lean` | `policy.rs`; `SCHEMA_VERSION` from `lib.rs` |
| `Riffcat/Encode.lean` | `encode.rs`; `HashPolicy::policy_id` from `policy.rs`; the `Hashing` monad (no Rust counterpart) records the byte strings handed to BLAKE3 |
| `Riffcat/Hash.lean` | `hash/mod.rs` (`digest_graph`, `facet_is_exact`, `joint_graph`, `joint_pass`, `joint_passes`, `node_addresses`) |
| `Riffcat/Hash/Types.lean` | `DimensionDigests` in `hash/mod.rs` |
| `Riffcat/Hash/View.lean` | `hash/view.rs` |
| `Riffcat/Hash/Local.lean` | `hash/local.rs` (step 1) |
| `Riffcat/Hash/Scc.lean` | `hash/scc.rs` |
| `Riffcat/Hash/Wl.lean` | `hash/wl.rs` |
| `Riffcat/Hash/Condensed.lean` | `hash/condensed.rs` (step 2) |
| `Riffcat/Hash/GraphDigest.lean` | `hash/graph_digest.rs` (step 3; `isDiscrete` is `is_discrete`) |
| `Riffcat/Reference.lean` | `reference.rs` (including `Address`); parts of `hash/mod.rs` (`needs_joint`, `facet_address`, `facet_exact`, `facet_address_with_exactness`, `graph_address_with_exactness`) |
| `Riffcat/Claims.lean` | `crates/riff-catalog-claims/src/{subject,scope,link,check,attest,claim}.rs`: the id functions only |
| `Riffcat/Support.lean` | `crates/riff-catalog-claims/src/support.rs` (`support`, `Support`, `PredicateMatch`, `RefutedTargets`, `Evidence`) and `Acceptance` (with `default` and `accepts`) and `DomainKind` from `scope.rs`; `Digest::min` from `Ord` on `Digest` |
| `Riffcat/SetRoot.lean` | `root.rs` (`set_root`) |
| `Riffcat/Hash/Blake3.lean` | none; `encode.rs` calls the `blake3` crate |
| `Riffcat/Hash/Blake3Test.lean` | none |
| `Riffcat/Laws.lean`, `Riffcat/Laws/{Sorting,Bytes,Encoding,Hashing,Support}.lean` | none |
| `check/Main.lean` | counterpart of `crates/riff-catalog-core/tests/lean_vectors.rs`, `crates/riff-catalog-claims/tests/lean_vectors.rs` and `crates/riff-catalog-claims/tests/lean_support_vectors.rs` |
| `Riffcat.lean` | none |

Not mirrored: in `crates/riff-catalog-schema/src/`, `recipe.rs`, `record.rs`, `unit.rs`, `error.rs`,
`serde_pairs.rs`; in `hash/mod.rs`, `DigestRequest`, `check_acyclic` and `check_recipe`; in
`reference.rs`, `ArtifactRef`; and `index.rs` and `meta.rs`. The Lean `Facet`,
`FacetAddress`, `AddressValue` and `Address` are in `Reference.lean`, together with the `needs_joint`,
`facet_address`, `facet_exact` and `*_with_exactness` functions that `hash/mod.rs` defines. The plain
`graph_address` (which returns only the digest) has no Lean counterpart; `graphAddressWithExactness` is the
one-call function.

- `Scc.lean` is the iterative Tarjan of the Rust code. The fold relies on its emission order:
  every component a component reaches is emitted before it. The edges between components expose this:
  each goes to a lower component index.
- `Hash/Blake3.lean` is unkeyed 32-byte BLAKE3 only. `Hash/Blake3Test.lean` holds the 15 baked
  values (input lengths 0, 1, 64, 1023, 1024, 1025, 2048, 2049, 3072, 3073, 4096, 4097, 5121, 8193, 16385).
- `check/Main.lean` is the check program and contains its own small JSON reader. It lives in its own package so
  that the library alone can be audited.
- `Claims.lean` ports the identity of a record, not the record's other behavior: the gate, the closure, the
  loaders and the JSON form are not ported, and the display-only fields are left out. `Support.lean` adds the
  support rule, which is the one place the gate and the status of links read their records; the sets of
  `Acceptance` and `RefutedTargets` are lists, and `AttestationSet::support_for` and `gate` (which choose the
  records of one subject) are not ported.
- `SetRoot.lean` sorts with `sortArray` and removes repeats from the sorted list, where Rust collects the leaves
  into a `BTreeSet`; the loop `while level.len() > 1` runs on a fuel of the number of leaves, which is enough
  because every round of two or more nodes at least halves it, rounded up.
- The check uses `check/Main.lean`, `Core`, `Sort`, `Schema`, `Policy`, `Encode`, `Hash` (with `View`, `Types`, `Local`,
  `Condensed`, `Scc`, `Wl`, `GraphDigest`), `Reference`, `Claims`, `Support`, `SetRoot`, `Hash/Blake3` and
  `Hash/Blake3Test`.
- The Rust cycle check (`hash/acyclic.rs`) has no Lean counterpart.
- `Laws.lean` and the files under `Laws/` are imported by `Riffcat.lean`, not by the check.

## Auditing the library

`scripts/check_axioms.lean` audits the compiled library (`lake build` first, then, from `lean/`:
`lake env lean --run scripts/check_axioms.lean [ROOT]`; `ROOT` defaults to `Riffcat`). It imports every `.olean`
under `.lake/build/lib/lean` and checks, for every constant stored in those modules:

- the workspace contains only `Riffcat` modules, every source file has a compiled module, and the only other
  imports are the toolchain's own `Init` modules;
- no declaration is an `axiom`, `opaque` (which is how `partial def` is stored), `unsafe`, `partial`,
  `noncomputable`, `@[implemented_by]`, `@[extern]` or `@[csimp]`;
- a proposition depends on no axiom beyond `propext` and `Quot.sound`, and any other declaration, proofs inside
  it included, depends on no axiom at all;
- no declaration refers to `Lean.Loop` or its `ForIn` instance. A `while` or `repeat` loop elaborates to
  `Lean.Loop.forIn`, whose inner loop is an opaque `Init` function that carries no axiom, so the other checks do
  not see it. Such a declaration is reported under the tag `[LOOP]`.

Each finding is one `FAIL: [TAG] module: declaration ...` line on standard error, and the exit status is 1 if there
is any. The library passes: a passing run prints a `check_axioms: PASS` line and exits with status 0. To pass, the
code avoids `partial def`, `while` and `for` loops, `Array.map` and the other `Array` and `String` operations whose
`Init` definitions depend on axioms, `==` on `UInt` and `String` values, and `qsort`. Loops are folds or recursion on
a fuel argument, text is compared and joined as UTF-8 bytes, and the one sort is `sortArray`.

## Limits

- Byte equality on the test graphs is evidence about those graphs only. The claims ids are checked on 12
  records, which reach every branch of the layouts (including the conditional claim, through the extra id) but
  are not a proof for all records. A basis or verdict string that no vector uses would go unchecked; the
  vectors use all four bases and both verdicts. The check vector points at a link, so the spellings `claim` and
  `attestation` of a check target are not exercised in Lean.
- The support, set-root and conjunction cases are 107 chosen inputs, with ids and records made up for each case. They show that
  Lean and Rust agree on those inputs and on each branch of the rule they were written for; the join law is the
  statement about all inputs. `set_root` is checked up to 17 leaves.
- The check compares Lean with the committed `vectors.json`, not with a running Rust engine. It
  does not read the file's `schema_version` or `magic` entries. The other half is a Rust test,
  `the_committed_lean_vectors_are_what_the_engine_produces` in
  `crates/riff-catalog-core/tests/lean_vectors.rs`: `cargo test` fails when the engine's digests on
  these graphs no longer match the committed file, and the file is brought up to date only by
  regenerating it and running `lake exe check`.
- Fourteen of the 15 test graphs are small: at most 5 nodes, and cycles only of length 2. Only
  `large_mixed` (45 nodes, cycles of 3 and 5 nodes, a field in the structure dimension) is larger. The graphs
  use one recipe name, node keys of the `entity` kind only (not `derived`), edge roles `reference`,
  `dependency`, `call`, `data` and `origin` only (not `graph`, `control`), and always request all five dimensions.
- The BLAKE3 known-answer inputs end at 16385 bytes (17 chunks). Nothing longer is compared.
- The Lean code uses lists and linear scans: `refineAndDigest` in `Riffcat/Hash/GraphDigest.lean`
  filters the whole edge list for each node in each round. Only the test graphs above, the largest of 45 nodes, are run.
- Nothing proves that the Lean functions have the properties in the laws file (see Laws).
