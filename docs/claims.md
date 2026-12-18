# Claims, attestations, links and checks

A corpus can also hold statements about things it has hashed, or about files it has not. Each statement is a record
with a witness (who or what backs it). The tool never reads a witness; it only keeps the record and its id. None of
these records enters a digest, an address or the corpus root: adding or deleting one changes no digest row.

| Record | Says | Effect on queries |
|---|---|---|
| claim | two addresses are equivalent at one facet | `--claims` merges their classes |
| attestation | one subject has a property | `--require PROPERTY` keeps only attested rows |
| link | the left subject is related to the right one by a named relation (directed) | none: it is kept to navigate by and never merges or filters |
| check | an earlier claim, attestation or link was checked again, and held or did not | a `refuted` check removes the claim or attestation it points at from the query; the earlier record itself stays unchanged |

A subject is a graph address at a facet, the exact bytes of a file, or a fragment:

- an address names a whole graph at a facet;
- a file is a digest, the hash function it was made with (`sha256` or `blake3`) and a versioned media name such as
  `evm-runtime/1`. The same digest under another function or media is another subject;
- a fragment names one node of some graph at a facet, up to the equivalence its digest decides. It is either
  `reached`, the node address (the node, its subtree and its dependencies, with the facet's facts), or `scoped`, the
  scoped digest of the open fragment under the node, which exists per dimension and so needs a facet of exactly one
  dimension. A `scoped` fragment at any other facet is refused when it is built and when a record is read.

The three kinds, and the two kinds of fragment, are domain-separated: one digest named in each way is a different
subject each time. A node digest covers the node's children and dependencies, not the nodes that call it. Under bound
keys the node's own key is part of the digest, so a fragment then names an occurrence of the node; under free keys it
names content. A fragment is exact only when the caller says so, as an address is: a `reached` fragment when its node
address is exact, a `scoped` one when its digest is not residual. The commands in this tool do not yet read or print
fragment subjects; records about them are written through the library.

Attestations and links also say how far they reach:

- the predicate: a name and the digest of its definition. A changed definition makes different records, not an update
  of the old ones: `--require NAME` takes every definition of the name, and `--definition DIGEST` takes only the
  records under that one, for support and for refutation alike;
- the scope: an optional root of the assumptions the statement depends on, and the inputs it covers (every input, a
  listed set with its root and size, or inputs drawn by a generator with its seed and count; a set of no inputs is
  refused when the record is read);
- the basis: `proof`, `proof_with_evaluation` (a proof that relies on compiled evaluation), `test` or `run`;
- the verdict: `holds` or `refuted`.

A query counts an attestation only when it is `holds`, its basis is accepted, its assumptions are unconditional or
listed with `--assume ROOT`, and the kind of its inputs is accepted. `--basis proof,test` narrows the accepted
bases (default: all). `--domains all,listed,generated` chooses the kinds of input set to count, in the same way
(default: `all`, so a record about a listed set or a generated sample does not count unless asked for). The kinds
named are exactly the ones counted: `--domains listed` alone leaves out records about every input.

A record with a `proof` or `proof_with_evaluation` basis counts only for an exact subject. An attestation about an
address speaks for every graph with that address, and a prover looked at one graph; the step is valid only when equal
addresses mean the same graph at the query's facet (see [what an equal address tells you](equal-addresses.md)). A
content subject is always exact, and an address is exact when every stored digest row the query considers at that
address says so; a row stored without exactness bits claims nothing, and one such row makes the address inexact for the
query. A `test` or `run` record names the inputs it covers and counts for any subject.
`--allow-inexact-proof` counts proof-basis records about addresses that are not exact as well. The summary says how
many rows were left out only for this reason, for example `; 1 of them have only proof-basis records about an inexact
address`.

`--assume ROOT` names a set of assumptions the reader accepts. It applies to `--claims`, where a claim conditional on
that root then merges, and to `--require`, where an attestation conditional on it then counts; it does not switch
either on, and a query with `--assume` and neither is refused. `--basis`, `--domains`, `--definition` and
`--allow-inexact-proof` need `--require`.

A refutation outweighs support:

- A subject with a refuted attestation of the same property is excluded, however many records hold, and whatever the
  scope and basis of the refuting record. The output counts the rows excluded for this reason. This is deliberately
  conservative: a refutation at one listed set of inputs does not contradict a record that holds at another listed
  set, but the query leaves the row out and says why. Exactness does not affect this: a refuting record blocks its
  subject whether or not the address is exact, and `--allow-inexact-proof` does not change it.
- A `refuted` check that points at an attestation removes that attestation from the evidence, whether it held or
  refuted. The row is counted if another attestation still holds. A confirming check changes nothing, and a later
  confirming check does not undo a refuting one; a corrected statement is a new record.
- A `refuted` check that points at a claim stops that claim from merging under `--claims`. Other claims that join the
  same addresses still merge them. The output counts the claims left out for this reason, for example
  `; 1 claim left out (refuted by a check)`. A confirming check changes nothing.

The rule is one function, `riff_catalog_claims::support`, so that a program reporting on links applies it to the same
records in the same way.

```sh
riffcat-core attest add --unit calc-expr --subject 'left::=area' --property total \
  --definition <64 hex digits> --basis proof --witness theorem=area_total
riffcat-core bucket --unit calc-expr --facet structure --require total --basis proof
riffcat-core bucket --unit calc-expr --facet structure --require total --basis test --domains all,generated
riffcat-core bucket --unit calc-expr --facet structure --require total --definition <64 hex digits>
riffcat-core attest list        # claims, attestations, links and checks
```

`attest add` writes an unconditional attestation about every input that holds, about the address at `--facet` (default
`structure`); a query matches it at the same facet. Links and checks are written by
programs through the library, for example `corpus.append("links", &[Record::Link { .. }])`. Ids are computed in
`riff-catalog-claims` with the same encoding as the other records, and the Lean port checks them
([`lean/`](../lean/README.md)). The Lean port also recomputes the support rule above and `set_root` on recorded cases, and
proves that the support of two lists of evidence put together is the join of their supports.

Every record carries `schema_version` 4 (4 added fragment subjects; every id changed with it). A corpus that holds a claim, attestation, link or check of another version
still answers digest queries, but the commands that read those records stop with the file and line and the advice to
re-assert them from the evidence: an older record has no scope, so it is not read as unconditional. A record with a
field its type does not have is refused in the same way, instead of being read without that field.
