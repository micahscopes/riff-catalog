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
address is exact, a `scoped` one when its digest is not residual. The commands `link` and `support` (below) read and
print fragment subjects; the attestations about them are written through the library.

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
`structure`); a query matches it at the same facet. Links are written by `link add` (below) or by programs through the
library, for example `corpus.append("links", &[Record::Link { .. }])`; checks are written through the library. Ids are computed in
`riff-catalog-claims` with the same encoding as the other records, and the Lean port checks them
([`lean/`](../lean/README.md)). The Lean port also recomputes the support rule above and `set_root` on recorded cases, and
proves that the support of two lists of evidence put together is the join of their supports. It also proves the laws of the conjunction used by `path` (below).

## Naming a subject on the command line

`link` and `support` take a subject as text. A leading keyword says which kind, so no form can be mistaken for another:

| Text | Subject |
|---|---|
| `row:SELECTOR` | the address, at `--facet` (default `structure`), of the one stored row of `--unit` that the selector names. The selector is the one `attest add --subject` takes: a substring of owner, name or artifact id, `owner::name`, or `owner::=exactname`. Two matches, or none, is an error |
| `content:ALGORITHM:MEDIA:HEX` | the exact bytes with this digest: `ALGORITHM` is `blake3` or `sha256`, `MEDIA` a media name such as `evm-runtime/1`, `HEX` 64 lowercase hex digits |
| `reached:FACET:HEX` | the fragment whose node address is `HEX`, at `FACET` |
| `scoped:DIMENSION:HEX` | the fragment whose scoped digest is `HEX`, at the one dimension `DIMENSION`; a facet of several dimensions is refused |

`FACET` is spelled as `--facet` is everywhere else: dimensions joined by `+` (`structure+types`), or `all`, or
`names-blind`; the shorthands mean the dimensions the unit's recipe fills. A fragment's facet also needs a hash policy,
and takes the one the stored digest rows of `--unit` were made under (`--mode`, default `shape`; `identity` is the
bound-key policy). If the unit holds rows of more than one recipe, `--recipe NAME` picks the rows. A fragment subject
therefore needs `--unit`, like a `row:` subject; a `content:` subject needs neither. `attest add` and `claim add` keep
their bare selector.

```sh
riffcat-core link add --unit calc-expr --left 'row:left::=area' --right 'row:right::=area' \
  --relation refines --definition <64 hex digits> --basis test --witness suite=differential
riffcat-core link add --unit calc-expr --left reached:structure:<64 hex digits> \
  --right-blob residue.bin --media evm-runtime/1 --relation lowers --definition <64 hex digits> --basis run
riffcat-core link list --from reached:structure:<64 hex digits> --unit calc-expr
riffcat-core support --subject content:blake3:evm-runtime/1:<64 hex digits> --require total --basis proof,test
```

`link add` takes the left subject (`--left`), the right subject (`--right`, or `--right-blob FILE --media NAME`), the
relation (`--relation NAME`, `--definition HEX`), and `--basis`. `--verdict` is `holds` (default) or `refuted`. The scope is
unconditional and about every input unless `--assumptions ROOT`, `--listed ROOT:COUNT` or `--generated
GENERATOR:SEED:COUNT` say otherwise. `--witness-kind` and `--witness key=value` set the witness, `--note` a display
note. With `--right-blob` the file is stored in the corpus under `blobs/blake3/<hex>` and the right subject is the
content subject of its bytes, under the media name given. The command prints one line ending in the full link id.

`link list` prints the stored links in link id order. `--from SUBJECT` and `--to SUBJECT` keep the links with that left
or right subject; `--relation NAME` (with `--definition HEX`) keeps one relation. Filters combine. With `--json` it
prints one array; each entry has `link_id`, `left_subject_id`, `right_subject_id`, the display names `left` and `right`,
and `link`, the stored record.

`support --subject SUBJECT --require PROPERTY` applies the support rule to the attestations about one subject and the
checks. It takes `--definition`, `--assume ROOT`, `--domains` and `--basis` as `bucket` does, and
`--allow-inexact-proof`. Only a content subject is exact by default; `--exact` is the caller's statement that the
address or fragment named has been checked and is exact. The text output is one line, for example
``f (w): `total` supported; 1 counted, 2 left out (1 assumptions_not_assumed, 1 domain_not_accepted)``. With `--json` it
prints one object:

```json
{"subject_id":"<hex>","property":"total","support":"supported","counted":["<attestation id>"],
 "left_out":[{"id":"<attestation id>","reason":"basis_not_accepted"}]}
```

`support` is `"supported"`, `"unsupported"` or `{"refuted":"<id of the refuting record>"}`. `counted` lists the holding
attestations the reader counted. `left_out` lists every other attestation about the subject under this property, with
the first condition it fails: `removed_by_check` (a refuting check points at it), `refutes` (the record is itself a
refutation, which blocks support), `basis_not_accepted`, `needs_exact_subject`, `assumptions_not_assumed` or
`domain_not_accepted`. Attestations of other properties, or of another definition when `--definition` is given, are not
listed. The verdict is computed by `riff_catalog_claims::support`; the reasons by `riff_catalog_claims::left_out`,
which asks `Acceptance::rejection`, the same function `Acceptance::accepts` is defined by.

## Paths and diamonds

Links are never closed under composition: two links that share a subject do not make a third. `path` reads the stored
links along a pattern the reader declares, infers nothing and stores nothing. A pattern is a list of steps, each a
relation (and optionally one definition of it) followed from a link's left subject to its right one, or backwards.

```sh
riffcat-core path --from content:sha256:source/1:<64 hex digits> \
  --step compiles-to --step lowers-to --assume <root>
riffcat-core path --from content:sha256:evm-runtime/1:<64 hex digits> \
  --step lowers-to:back --step compiles-to:back --json
```

`--from` is a subject written as `link add --left` is, and shares its `--unit`, `--mode`, `--facet` and `--recipe`.
`--step RELATION[@DEFINITION][:back]` is repeated once for each step, in order; `@DEFINITION` (64 lowercase hex digits)
pins one definition of the relation, and `:back` follows the links from their right subject to their left one. A
relation name that contains `@` or ends in `:back` cannot be written this way. `--assume`, `--domains`, `--basis` and
`--allow-inexact-proof` are those of `support`.

Each path is a chain of legs, one for each step. A leg groups every link between one pair of subjects that matches its
step, and its support is the support rule over those links (so a refuting link, or a link a refuting check points at,
is read as it is for `support`). A proof-basis link counts only when both its ends are exact. A content subject is
exact. An address or fragment is exact only when the caller says so with `--exact SUBJECT` (repeatable, written as
`--from` is), because the tool has no node-level rows to look the bit up in.

The support of a path is the conjunction of its legs: refuted if any leg is refuted (the link with the smallest id is
named), otherwise unsupported if any leg is unsupported, otherwise supported. This is the minimum in the order
refuted, unsupported, supported, where the join of evidence for one statement is the maximum in the order unsupported,
supported, refuted: records about one subject accumulate and a refutation outweighs support, while the parts of one
chain must all hold. A path also lists the assumption roots of the links that counted along it, so a path that holds
only under `--assume ROOT` says which root it relies on.

Paths are ordered by end subject id, then by the link ids of their legs, and are listed whatever their support. At
most `--limit` paths (default 1000) are found: more than that is an error, never a shorter list. Two paths from one
start close a diamond when they end at the same subject, or when a link joins their two ends; its support is the
conjunction of the supports of its parts. The command reports the first kind: a line `diamond at END` for each end that more than one path
reaches, with the conjunction of those paths (`--json` has the same in `diamonds`). The second kind is the library's
`riff_catalog_claims::diamond`, given a leg that `closing_leg` reads from a step. A diamond with unequal ends and no
joining link is unsupported, and no such link is inferred. See [`examples/diamond`](../examples/diamond).

With `--json`, `path` prints one object: `start` (the start's subject id) and `start_label`; `paths`, each with `end`,
`end_label`, `support` (`"supported"`, `"unsupported"` or `{"refuted":"<link id>"}`), `assumptions` (roots) and `legs`;
and `diamonds`, each with `end`, `end_label`, `paths` (how many reach it) and `support`. A leg has `relation`,
`direction` (`forward` or `backward`), `from` and `to` (subject ids in the direction of travel), `support` and `links`
(every link between the two that matches the step).

```json
{"start":"<hex>","start_label":"sha256 source/1 98f004db3f9322eb","paths":[{"end":"<hex>","end_label":"sha256 evm-runtime/1 1b2b45c5f4de31f8",
 "support":"supported","assumptions":[],"legs":[{"relation":"compiles-to","direction":"forward","from":"<hex>","to":"<hex>",
 "support":"supported","links":["<link id>"]}]}],"diamonds":[]}
```

Every record carries `schema_version` 4 (4 added fragment subjects; every id changed with it). A corpus that holds a claim, attestation, link or check of another version
still answers digest queries, but the commands that read those records stop with the file and line and the advice to
re-assert them from the evidence: an older record has no scope, so it is not read as unconditional. A record with a
field its type does not have is refused in the same way, instead of being read without that field.
