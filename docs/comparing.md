# Comparing two units node by node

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
with its counterpart. Content is compared through each node's digest over the compared dimensions taken together in one
graph, so two nodes that agree in each dimension but pair the facts differently are not taken for one another. The
library function `node_addresses` returns these digests for a facet of several dimensions (see
`docs/equal-addresses.md`). The stored graphs are hashed again under bound keys, and the result is checked against the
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

## Following calls, references and data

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
