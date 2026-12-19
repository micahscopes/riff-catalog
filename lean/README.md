# The hashing, written a second time in Lean

The Rust engine turns a graph into hashes. This directory does the same thing in Lean 4, independently. If the
two ever disagree on a test graph, the check fails.

## Run it

Needs [Lean](https://lean-lang.org/install/) (the version in `lean-toolchain`, currently 4.36.0, is fetched
automatically).

```sh
cd lean/check
lake exe check
```

`lean/` is the library `Riffcat` only. The check program is a separate Lake package in `lean/check/` that
depends on the library, so the library can be audited without it (see "Auditing the library" below).

The first run builds for a few minutes. A passing run ends with:

```
lockstep: 2798 checks PASS, 0 FAIL
claims: 17 checks PASS, 0 FAIL
support: 107 checks PASS, 0 FAIL
ALL GREEN: Lean spec matches the Rust corpus byte for byte.
```

## What it checks

- 15 test graphs (14 small ones and one of 45 nodes), each hashed with bound keys and with free keys. One of them has non-ASCII field names at a facet that needs the joint pass: the joint pass builds each field name from the dimension name, a slash and the original name through the Lean UTF-8 decoder, so a decoding error would change a hash and the comparison would fail.
- For each: the hash per dimension, the bare-shape hash, and the addresses of four facets.
- For each: whether an address is exact, meaning that equal addresses imply the same graph rather than only
  graphs that colour refinement cannot tell apart. That is the bits for the bare shape and for each dimension
  (whether every node ends with a colour of its own), the same bit for each stored joint pass, and the
  resulting `exact` bit of each of the four facet addresses.
- For each node: its own-facts digest, the digest of everything it reaches, its component's digests, and
  its component's position; for each component, its members and digests; and the edges between
  components.
- For each node: its address at the `full` facet and at the `names_types` facet, which is the digest of the
  fragment the node starts when only the facet's facts are kept (`nodeAddresses`, the joint pass taken per
  node).
- The Lean version of BLAKE3 against known values and against the Rust `blake3` crate, on inputs of 0 to
  16385 bytes (17 chunks).

All of it must match the Rust output byte for byte. The Rust output is the file `golden/vectors.json`.

## The ids of claims records

`Riffcat/Claims.lean` computes the ids of the records in `riff-catalog-claims` (claims schema 4): subjects, links,
attestations, checks and claims. The `claims:` line above compares 17 of them with the Rust ids in
`golden/claims-vectors.json`. Each vector is one record as Rust writes it to JSON, so the check also reads the
JSON form. The vectors cover every kind of subject (an address, bytes, a fragment) and both hash functions, every basis and verdict, records with
and without assumptions, and every kind of input set. One record holds the edge cases of the encoding: an address
that is a joint digest, a media name with non-ASCII characters, an empty witness payload, and a seed and a count
above 2^32. Only identity is ported: a note is not part of an id, and a
changed note leaves its check passing.

The file is written by an ignored Rust test, and an ordinary test checks that it is current:

```sh
cargo test -p riff-catalog-claims --test lean_vectors -- --ignored   # after changing an id layout
cargo test -p riff-catalog-claims --test lean_vectors                # the file is what the code produces
```

`scripts/regen-vectors.sh` regenerates all three golden files. It is evidence about those 17 records, not a proof
that the layouts agree for every record.

## The support rule and set roots

`Riffcat/Support.lean` is the rule that decides whether the records about a subject support a property
(`support` in `riff-catalog-claims`), with the reader's `Acceptance`, the `PredicateMatch` and the targets that
refuting checks point at. `Riffcat/SetRoot.lean` is `set_root`, the merkle root of a set of digests, which scopes
use for their assumptions and their listed inputs. `Support.and`, the conjunction that combines the legs
of a chain of links, is there too. The `support:` line compares all three with Rust, on the cases in
`golden/support-vectors.json`:

- 64 support cases. Each is a list of evidence records, a predicate match, an acceptance (all four fields,
  most of them not the default) and a list of checks, with the result Rust computes: supported, unsupported, or
  refuted by the record with the smallest id. They cover each reason a holding record is not counted (basis,
  domain, assumptions, and exactness for both proof bases, with and without `exact_bases`); a refuting record
  winning over a holding one whatever its basis, domain, assumptions or exactness; the smallest id among several
  refuting records; a refuting check removing a holding record, a refuting record, or one of two; a confirming
  check, and a check of another kind of record with the same id, changing nothing; and a predicate that differs
  by name or by definition.
- 18 set-root cases: 0, 1, 2, 3, 4, 5, 6, 7, 8, 9 and 17 leaves, repeated leaves, one set given in three orders,
  and leaves that differ only in the first or only in the last byte.
- 25 conjunction cases: `Support.and` on every pair of five supports (supported, unsupported and three
  refutations whose ids differ in the last byte or in the first), with the result Rust computes.

The file is written by an ignored Rust test, and an ordinary test checks that it is current:

```sh
cargo test -p riff-catalog-claims --test lean_support_vectors -- --ignored   # after changing the rule or set_root
cargo test -p riff-catalog-claims --test lean_support_vectors                # the file is what the code produces
```

## What it does not show

- It is evidence about those 15 graphs, and the 17 claims records, only. Fourteen are small (at most five nodes);
  one has 45 nodes.
- It compares against the saved file, not a running Rust engine. A Rust test (`cargo test`) checks that the
  engine still produces the saved file. After a change to the hashing in Rust, that test fails until the file is
  regenerated, and then this check says whether Lean agrees with the new values:

  ```sh
  lean/scripts/regen-vectors.sh
  (cd lean/check && lake exe check)
  ```

## Laws

`Riffcat/Laws.lean` holds statements about the hashing.

**Proved:**

- Sorting gives the same result whatever order the input was in. (The hashing sorts before it hashes.)
- If two tables of per-dimension hashes agree in every dimension of a facet, they agree in every dimension of a
  smaller facet. This is about the tables, not about addresses.
- Equal combined addresses at a facet mean equal per-dimension hashes at that facet, or the two byte strings that
  were hashed to make the two address digests are different and have one digest. The collision is stated about
  those two byte strings only. (Over all byte strings a collision exists by counting, so a statement of that form
  would say nothing.) The proof cancels the part of the address bytes that depends only on the facet and reads the rest back into the 32-byte digests it holds.
- A fact can be read off a class of such tables exactly when it agrees on tables the facet treats as the same.
  This is the general property of a quotient and says nothing about the hash function.
- A group's hash does not depend on the order its members are listed in.
- The header of every hashed record pins down the schema version, recipe, bin, keys mode and record tag, when
  each length-prefixed field is shorter than 2^64 bytes. Without that bound the statement is false.
- The set root depends only on the leaves, not on their order.
- The join law of the support rule (`Riffcat/Laws/Support.lean`): the support of two lists of evidence put
  together is the join of their supports, for every predicate, acceptance and set of refuted targets. The join
  is the larger of two results in the order unsupported, supported, refuted, and of two refutations the one with
  the smaller id. It is associative, commutative and idempotent, with unsupported as identity. So the order of the
  records, and how a list is cut into batches, cannot change the answer. The proof includes that the byte order
  on digests is a strict total order.
- The conjunction of supports (`Support.and`, in the same file), which combines the legs of a chain of links:
  the smaller of two results in the order refuted, unsupported, supported, and of two refutations the one with
  the smaller id. It is associative, commutative and idempotent, with supported as identity, and a refuted part
  makes the whole refuted. So the order the legs of a chain are combined in cannot change its support.

**Stated, not proved yet:**

- With free keys, renaming a graph's nodes changes no hash, for a renaming that keeps canonical keys apart exactly
  when they were apart. An example in the file shows why the weaker condition used before was not enough.
- The colouring step inside the hash stops splitting groups within as many rounds as there are nodes.
- For two forests with ordered children under free keys, whose sizes and widths fit what the encoder writes, an
  exact address equal to the other's address means the two are the same graph at the facet, or two different byte
  strings among those hashed to compute the two addresses have one hash. The hashing functions record the byte
  strings they hash (they run in a small state monad), so that set is exactly what the code hashes.
  `lean/DETAILS.md` gives the definitions.

The unproved ones are written as plain propositions. They assert nothing, so they cannot make anything else
wrong.

## Auditing the library

`scripts/check_axioms.lean` reads the compiled `.olean` files of the library and reports every declaration that
is an `axiom`, `partial`, `opaque`, `unsafe`, `implemented_by` or `extern`, that depends on an axiom beyond
`propext` and `Quot.sound` (propositions) or on any axiom (data), or that contains a `while` or `repeat` loop.
Build the library first:

```sh
cd lean
lake build
lake env lean --run scripts/check_axioms.lean
```

It prints one `FAIL:` line per finding and exits with status 1 if there is any. The library passes, and the run
prints a `check_axioms: PASS` line. An optional argument names a different root module; the default is
`Riffcat`.

## More

[DETAILS.md](DETAILS.md) has the full account: each step of the computation, the table of comparisons, the
theorem names, the module-by-module map to the Rust code, and the limits.
