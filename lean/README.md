# The hashing, written a second time in Lean

The Rust engine turns a graph into hashes. This directory does the same thing in Lean 4, independently. If the
two ever disagree on a test graph, the check fails.

## Run it

Needs [Lean](https://lean-lang.org/install/) (the version in `lean-toolchain` is fetched automatically).

```sh
cd lean
lake exe check
```

The first run builds for a few minutes. A passing run ends with:

```
lockstep: 1059 checks PASS, 0 FAIL
claims: 13 checks PASS, 0 FAIL
ALL GREEN: Lean spec matches the Rust corpus byte for byte.
```

## What it checks

- 12 small test graphs, each hashed with bound keys and with free keys.
- For each: the hash per dimension, the bare-shape hash, and the addresses of four facets.
- For each node: its own-facts digest, the digest of everything it reaches, its component's digests, and
  its component's position; for each component, its members and digests; and the edges between
  components.
- The Lean version of BLAKE3 against known values and against the Rust `blake3` crate.

All of it must match the Rust output byte for byte. The Rust output is the file `golden/vectors.json`.

## The ids of claims records

`Riffcat/Claims.lean` computes the ids of the records in `riff-catalog-claims` (claims schema 3): subjects, links,
attestations, checks and claims. The `claims:` line above compares 13 of them with the Rust ids in
`golden/claims-vectors.json`. Each vector is one record as Rust writes it to JSON, so the check also reads the
JSON form. The vectors cover both kinds of subject and both hash functions, every basis and verdict, records with
and without assumptions, and every kind of input set. One record holds the edge cases of the encoding: an address
that is a joint digest, a media name with non-ASCII characters, an empty witness payload, and a seed and a count
above 2^32. Only identity is ported: a note is not part of an id, and a
changed note leaves its check passing.

The file is written by an ignored Rust test, and an ordinary test checks that it is current:

```sh
cargo test -p riff-catalog-claims --test lean_vectors -- --ignored   # after changing an id layout
cargo test -p riff-catalog-claims --test lean_vectors                # the file is what the code produces
```

`scripts/regen-vectors.sh` regenerates both golden files. It is evidence about those 13 records, not a proof that
the layouts agree for every record.

## What it does not show

- It is evidence about those 12 graphs, and the 13 claims records, only. They are small: at most five nodes.
- It compares against the saved file, not a running Rust engine. A Rust test (`cargo test`) checks that the
  engine still produces the saved file. After a change to the hashing in Rust, that test fails until the file is
  regenerated, and then this check says whether Lean agrees with the new values:

  ```sh
  lean/scripts/regen-vectors.sh
  (cd lean && lake exe check)
  ```

## Laws

`Riffcat/Laws.lean` holds statements about the hashing.

**Proved:**

- Sorting gives the same result whatever order the input was in. (The hashing sorts before it hashes.)
- If two graphs agree in every dimension of a facet, they agree in every dimension of a smaller facet.
- A fact can be read off a facet address exactly when it agrees on graphs the facet treats as the same.

**Stated, not proved yet:**

- With free keys, renaming a graph's nodes changes no hash.
- The colouring step inside the hash stops splitting groups within as many rounds as there are nodes.
- A group's hash does not depend on the order its members are listed in.
- The header of every hashed record pins down the recipe, dimension and keys mode.

The unproved ones are written as plain propositions. They assert nothing, so they cannot make anything else
wrong.

## More

[DETAILS.md](DETAILS.md) has the full account: each step of the computation, the table of comparisons, the
theorem names, the module-by-module map to the Rust code, and the limits.
