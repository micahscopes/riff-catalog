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

Units with the same name are paired, by the exact name (`step_1` and `step_2` are two units). Within a pair, nodes with the same key are paired first and the remaining nodes
by content (`riff-catalog-align`), so a node that was renamed, or that moved or was inserted before, is still paired
with its counterpart. Content is compared through each node's digest over the compared dimensions taken together in one
graph, so two nodes that agree in each dimension but pair the facts differently are not taken for one another. The
library function `node_addresses` returns these digests for a facet of several dimensions (see
`docs/equal-addresses.md`). Each stored graph is also hashed under bound keys, and the result is checked against the
stored whole-graph digests on every run. A node is listed as:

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
- Each graph is hashed twice the first time it is compared, once under bound keys to check the stored digests and once
  to pair the nodes. Hashing under bound keys takes about 40 to 80 microseconds per node (five dimensions, one thread,
  synthetic graphs): about 7 seconds for a graph of 100,000 nodes, and 14 to 28 times longer than reading the stored
  graph. The pairing was not timed through the tool. Units in the corpora tried so far have at most about 150 nodes.
  Repeating the comparison does not hash again (see below).

## The digests kept in the corpus

The two hashes of a graph are kept in the corpus directory, one file each under `node-digests/`. A file is named for
what its content is a function of: the hash policy, the stored graph's content, the dimensions hashed and which of the
two hashes it is. A graph that changes is a different key, so only its own hashes are made again; comparing it with a
graph already compared reuses the other graph's. The check against the stored digests still runs every time, against
the kept hash.

The directory can be deleted at any time; the next comparison makes it again. A file that cannot be read, does not
agree with its name, or does not match its own checksum is ignored and written over. A corpus whose directory cannot
be written still compares, without keeping anything.

## JSON output

`--json` prints one JSON object. Numbers are numbers, and a node is named by its key as the corpus stores it, never
by a position. `left` is the first selection (A in the table) and `right` the second.

```sh
riffcat-core --json diff left right --unit app --nodes
```

```json
{
  "compared": 1,
  "identical": 0,
  "units": [
    {
      "name": "app",
      "level": "app/1",
      "state": "compared",
      "graph": ["constants"],
      "differences": {
        "nodes": [
          {
            "node": {"entity": {"kind": "app.node", "owner": "app", "local": "limit"}},
            "change": {"matched": {
              "partner": {"entity": {"kind": "app.node", "owner": "app", "local": "limit"}},
              "by": "key",
              "diff": {"moved": null, "own": ["constants"], "links": false, "below": []}
            }}
          }
        ],
        "edges": [],
        "summary": {
          "only_left": 0, "only_left_blocks": 0, "only_right": 0, "only_right_blocks": 0, "moved": 0,
          "own": 1, "links": 0, "below": 1, "edges": 0, "gave_up_gaps": 0
        }
      }
    }
  ]
}
```

The entries for the nodes `app`, `main` and `parse` are left out of this example; the real output has one entry for
every node, because a node that did not change is a statement too.

- `units` has one object per unit name and level. `state` is `only_left`, `only_right` or `compared`. Only a
  `compared` unit has `graph`, the dimensions in which the whole-graph digests differ, and `differences`.
- `differences.nodes` has one entry for each pair and each node with no partner, in key order. `node` is the key on the
  left, or the key of a node that is only on the right. `change` is `"only_left"`, `"only_right"` or `matched`, which
  gives the `partner` key on the right, why the two were paired (`by`, as in the `matched by` column, with underscores),
  and `diff`. `cycle`, the size of the largest cycle group the node is in, is present only when it is not 0.
- In `diff`, `moved` is `null`, `"reparented"` or `"reordered"`; `own` lists the dimensions in which the node's own
  facts differ; `links` says whether its children or dependencies differ through the pairing; `below` lists the
  dimensions in which something below it differs, and is empty when `own` is not or `links` is true. A node is the
  same when it is `matched`, `partner` is its own key, and `moved` is `null`, `own` and `below` are empty and `links`
  is false. The table lists the rest.
- `differences.edges` has the edges outside the recursive fold whose count differs: `source` and `target` keys in the
  left graph, `role`, `label`, and the count on each side.
- `differences.summary` counts the pairs once. `gave_up_gaps` is the number printed below the table.
- `compared` is the number of units on both sides, and `identical` the number of those with no difference.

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
