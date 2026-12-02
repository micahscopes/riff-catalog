# riff-catalog

Finds graphs that are the same once you ignore the parts you choose to ignore.

Two functions that differ only in their variable names get the same address when names are ignored. That is
enough to find renamed or repeated code, or to compare what two compilers make of one program.

This repository is the engine and a command-line tool. It knows no programming language.

**Experimental.** Formats and addresses change without notice.

## Try it

Needs Rust and Python 3.

```sh
cargo install --locked --path crates/riff-catalog-tool
examples/outside-producer/run.sh
```

The script writes six small arithmetic expressions as graphs, then asks three questions: which are identical,
which are identical apart from variable names, and which have the same structure.

## How it works

1. You describe your data as graphs: nodes with a kind and some fields, children, and edges.
2. Every field goes into one of five bins: structure, names, constants, types, trace events.
3. Each graph is hashed once per bin.
4. A question picks bins, for example "everything except names". The answer is put together from the stored
   hashes. Nothing is hashed again.

## Words

| Word | Meaning |
|---|---|
| recipe | a named, versioned way to turn something into graphs, such as `calc/1` |
| declaration | a JSON file listing what a recipe's graphs may contain; every graph is checked against it |
| unit | one graph, with its recipe, what kind of thing it is, and a display name |
| world | where a batch of units came from: a compiler and commit, a model, a run |
| facet | the bins a question keeps; `names-blind` keeps all but names |
| bound or free keys | whether node identities must match too (bound), or only the shape they form (free) |

## What an equal address tells you

- The two graphs are the same after dropping everything outside the facet.
- It is about the graphs. It says nothing about behavior unless the recipe was built to make it so.
- A few very regular graphs can get equal addresses although they differ. A cycle is not needed: two parents with two
  ordered children each can collide, when one graph gives each parent one child twice and the other gives each parent
  both children. `riff-catalog-exact` compares small graphs exactly when that matters.
- The hashing result reports where this can happen for the digests of single nodes. Each strongly connected component
  lists the dimensions at which two of its members cannot be told apart (`residual`) and the dimensions at which it
  is residual or reaches a component that is (`tainted`). Where a node's component is not tainted, equal digests of
  two nodes mean the same structure below them, as unfolded along child and dependency links; a child shared by two
  parents is not told from two copies. `is_exact(node, dimension)` answers this for one node, and
  `residual_components()` lists the components. The report is conservative: a ring of identical nodes is listed
  although its digest is exact. It does not cover the addresses of whole graphs, which refine colours over shared
  nodes and flat edges as well. Nothing in it is hashed.
- The hashing result reports separately where the address of a whole graph is exact. `shape_discrete` says that the
  colouring of the bare shape gives every node a colour of its own: no two nodes can be exchanged by a symmetry, and
  every address of the graph is then exact. `graph_discrete` lists the dimensions at which the final colouring of
  that dimension does. `facet_exact(facet)` answers for one facet: true means equal addresses mean the same graph
  after dropping everything outside the facet (isomorphic with free keys, equal with bound keys), and false means
  only that colour refinement cannot tell the graphs apart. With bound keys every address is exact. A facet whose
  address needs the joint pass is exact when the colouring of the joint graph is discrete (`joint_passes`). A stored
  digest row keeps the bits as `exactness`, and a row stored without them claims nothing. Nothing in it is hashed.
- Hash collisions are assumed not to happen (BLAKE3).

## Use it with your own data

Write units as JSON, one per line, and a declaration as a JSON file. Any language will do;
[`examples/outside-producer/producer.py`](examples/outside-producer/producer.py) is about 100 lines.

```sh
riffcat-core check --declaration calc-1.json left.jsonl right.jsonl    # do the files fit the declaration?
riffcat-core add --declaration calc-1.json --world left left.jsonl     # store them
riffcat-core add --world right right.jsonl
riffcat-core bucket --unit calc-expr --facet names-blind               # group what is the same
```

| Command | What it does |
|---|---|
| `check` | checks unit files against their declaration; stores nothing |
| `add` | stores unit files under a world; adding a file again replaces what it stored before |
| `bucket` | groups units that have the same address at a facet |
| `overlap` | lists the addresses two selections share |
| `diff` | compares two selections bin by bin; with `--nodes`, lists the nodes that differ |
| `root` | one hash for everything stored, whatever the order it was added in |
| `recipes`, `declaration` | lists recipes; prints a declaration, or drafts one from example units |
| `view` | applies a saved graph transform and stores the results |
| `derive` | stores a copy of units in which chosen edge roles count as dependencies, beside the originals |
| `claim`, `attest` | records that two addresses are equivalent, or that one subject has a property, with the evidence; see below for links and checks |

Everything is stored as JSON-lines files in one directory (`--corpus`, default `./corpus`).

### Where two units differ

```sh
riffcat-core diff left right --unit calc-expr --nodes [--facet names-blind] [--name scale]
```

```
name    node                              change           dimensions  cycle  partner  matched by
------  --------------------------------  ---------------  ----------  -----  -------  ----------
offset  entity:calc.node offset root      reached content  constants
offset  entity:calc.node offset root/rhs  own facts        constants
```

Units with the same name are paired. Within a pair, nodes with the same key are paired first and the remaining nodes
by content (`riff-catalog-align`), so a node that was renamed, or that moved or was inserted before, is still paired
with its counterpart. The stored graphs are hashed again under bound keys, and the result is checked against the
stored whole-graph digests. A node is listed as:

- `own facts`: its own facts differ in a compared dimension;
- `own links`: its children or dependency targets, taken through the pairing, differ (a child added, removed,
  replaced or put in another order);
- `reached content`: neither of those, but something below it differs;
- `reparented`: it is under another parent or group than its counterpart;
- `reordered`: it has the same parent but is outside the longest run of siblings that kept their order. An index
  that only shifted because of an insertion or removal is not a move;
- `key differs`: its key is not its counterpart's and nothing else differs.

For a node paired with a node of another key, `partner` gives the key in the second unit and `matched by` says why
the two were paired (for example `identical subtree` or `container overlap`). Both columns are empty for nodes with
equal keys. A node with no counterpart is listed as `node only in A` or `node only in B`.

Limits:

- A node listed for its own change may also have changed below it; the report cannot say.
- The `cycle` column gives the size of the cycle group a node is in. A member's own facts are compared with its
  counterpart's, so the member that changed is listed for `own facts` and the others for `reached content`. A cycle
  group that changed cannot be paired by content as a whole, so members with other keys may be listed as only in A or
  only in B.
- Edges outside the recursive fold (call, reference, data, control) are compared as counts between paired nodes and
  listed as `edge only in A`, `edge only in B` or `edge count`. Edges at a node with no counterpart belong to that
  node's listing and are not listed again.
- Equal keys pair first, so the comparison means something only when the recipe's keys do not depend on the world
  a unit came from. Where a key is a position, an insertion shifts every later key, and nodes that are not
  counterparts can be paired and listed as changed.
- Pairing by content is a heuristic. A very long group of repeated siblings can exceed what it solves exactly, and the
  tool says so below the table.
- Each graph is copied and hashed twice, once under bound keys to check the stored digests and once to pair the
  nodes. Hashing under bound keys takes about 40 to 80 microseconds per node (five dimensions, one thread, synthetic
  graphs): about 7 seconds for a graph of 100,000 nodes, and 14 to 28 times longer than reading the stored graph. The
  pairing was not timed through the tool. Units in the corpora tried so far have at most about 150 nodes.

### Following calls, references and data

A node's digest covers its children and its `dependency` edges. Call, reference, data and control edges are left
out, so a function does not change when something it calls does. `derive` stores a copy of units in which the roles
you choose count as dependencies:

```sh
riffcat-core derive dependency-structure/1 app --level app/1 --role call
riffcat-core diff left right --unit 'derive:dependency-structure/1[call]' --nodes
```

In `examples/derive`, `main` calls `parse`, which calls `limit`, and the two versions differ in one constant in
`limit`. Compared as stored, only `limit` and the unit above it are listed. Compared after `derive`:

```
name  node                       change           dimensions  cycle  partner  matched by
----  -------------------------  ---------------  ----------  -----  -------  ----------
app   entity:app.node app app    reached content  constants
app   entity:app.node app limit  own facts        constants
app   entity:app.node app main   reached content  constants
app   entity:app.node app parse  reached content  constants
```

`examples/derive/run.sh` runs both comparisons.

- The copy is stored under the recipe `dependency-structure/1(<input recipe>)` and the unit name
  `derive:dependency-structure/1[<roles>]`, so it has its own digests, facets and comparisons, and different role
  choices sit side by side. The originals are not changed.
- The recipe's declaration is made from the input's: everything the input allows, with each allowed call, reference,
  data, control or graph edge also allowed as a dependency, and cycles allowed.
- `origin` and `dependency` edges cannot be chosen. A chosen edge that repeats a dependency edge between the same
  nodes under the same label is dropped.
- A derived unit is a snapshot. Adding the input's world again does not update it. Run `derive` again to replace
  it, or add `--check` to see which units are out of date without changing anything:

  ```
  check derive:dependency-structure/1[call] over app/1
  left:left.jsonl app: fresh
  right:right.jsonl app: stale
  1 of 2 derived units are up to date
  ```

  A unit is `fresh` when `derive` would store the same graph now, `stale` when it would store a different one,
  `not derived` when nothing is stored for the input, and `input gone` when the input is no longer stored. The
  command fails unless every unit is fresh.
- The declaration allows the cycles that dependencies can form, which the input may have promised not to have. The
  digests cover a whole cycle.
- `dependency-structure/1` is the only rule.

## Claims, attestations, links and checks

A corpus can also hold statements about things it has hashed, or about files it has not. Each statement is a record
with a witness (who or what backs it). The tool never reads a witness; it only keeps the record and its id. None of
these records enters a digest, an address or the corpus root: adding or deleting one changes no digest row.

| Record | Says | Effect on queries |
|---|---|---|
| claim | two addresses are equivalent at one facet | `--claims` merges their classes |
| attestation | one subject has a property | `--require PROPERTY` keeps only attested rows |
| link | the left subject is related to the right one by a named relation (directed) | none: it is kept to navigate by and never merges or filters |
| check | an earlier claim, attestation or link was checked again, and held or did not | none: it points at the earlier record by id, which stays unchanged |

A subject is either a graph address at a facet, or the exact bytes of a file: a digest, the hash function it was made
with (`sha256` or `blake3`) and a versioned media name such as `evm-runtime/1`. The same digest under another
function or media is another subject.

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

`--assume ROOT` names a set of assumptions the reader accepts. It applies to `--claims`, where a claim conditional on
that root then merges, and to `--require`, where an attestation conditional on it then counts; it does not switch
either on, and a query with `--assume` and neither is refused. `--basis`, `--domains` and `--definition` need
`--require`.

A refutation outweighs support:

- A subject with a refuted attestation of the same property is excluded, however many records hold, and whatever the
  scope and basis of the refuting record. The output counts the rows excluded for this reason. This is deliberately
  conservative: a refutation at one listed set of inputs does not contradict a record that holds at another listed
  set, but the query leaves the row out and says why.
- A `refuted` check that points at an attestation removes that attestation from the evidence, whether it held or
  refuted. The row is counted if another attestation still holds. A confirming check changes nothing, and a later
  confirming check does not undo a refuting one; a corrected statement is a new record.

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
([`lean/`](lean/README.md)).

Every record carries `schema_version` 3. A corpus that holds a claim, attestation, link or check of another version
still answers digest queries, but the commands that read those records stop with the file and line and the advice to
re-assert them from the evidence: an older record has no scope, so it is not read as unconditional. A record with a
field its type does not have is refused in the same way, instead of being read without that field.

## Use it from Rust

Depend on `riff-catalog-store` for storage: declare your recipes to a `Corpus` and store units with `admit_units`.
Depend on `riff-catalog-tool` to add the commands above to your own tool with `#[command(flatten)]`.

| Crate | Contents |
|---|---|
| `riff-catalog-schema` | graphs, units, declarations and their JSON form |
| `riff-catalog-core` | hashing, facets, addresses |
| `riff-catalog-exact` | exact comparison of small graphs |
| `riff-catalog-claims` | claims, attestations, links and checks over graph addresses and file contents |
| `riff-catalog-view` | saved graph transforms |
| `riff-catalog-align` | pairing the nodes of two graphs by content, and what differs between the pairs |
| `riff-catalog-store` | storage of units in a corpus directory, admission, grouping, comparison, derived units |
| `riff-catalog-tool` | the commands, the `riffcat-core` program |

## Checked twice

The hashing is written a second time in Lean, and both versions must produce the same bytes on a set of test
graphs. The ids of the claims records are checked the same way, on 13 records. See [`lean/`](lean/README.md).

```sh
cargo test --workspace
(cd lean && lake exe check)
```

## Where the language support is

Recipes and tools for Solidity, Yul, EVM bytecode, Fe and others live in a separate repository,
riff-catalog-lab, which is not public yet.
