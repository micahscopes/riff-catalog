# riff-catalog

Content addresses for structured data, where you decide what counts as "the same".

You describe a thing as a graph. The library gives it an address (a hash). Two things get the same address
when they match on the parts you chose to compare. Variable names, constants or layout can be left out of the
comparison without hashing again.

It is a small set of Rust crates with no knowledge of any programming language, and a second implementation
in Lean that must agree with the Rust one byte for byte.

**Experimental.** Formats and addresses will still change.

## What you can do with it

| Question | Where to look |
|---|---|
| Are these two pieces of code the same apart from their names? | [`expressions`](crates/riff-catalog-core/examples/expressions.rs) |
| Is this package the same code as that one, dependencies included, whatever the manifest's formatting? | [`examples/source-tree`](examples/source-tree), [notes](docs/source-hashing.md) |
| What exactly changed between two versions, node by node? | [comparing](docs/comparing.md) |
| What do two compilers make of the same program, and where do they part? | [comparing](docs/comparing.md), [command line](docs/command-line.md) |
| Can other data point at one part of a program by a stable address, without changing the program's own representation? | `node_digests` and `scoped_digests` in `riff-catalog-core` |
| Who says these two things are equivalent, and on what evidence? | [claims](docs/claims.md) |
| Two routes from a source to its output: do the links along each hold, and does the diamond close? | [`examples/diamond`](examples/diamond), [claims](docs/claims.md#paths-and-diamonds) |

## Try it

Needs Rust.

```sh
cargo run -p riff-catalog-core --example hello
```

```
x + 1 and y + 1, everything compared: different
x + 1 and y + 1, names ignored:       same
```

```sh
cargo run -p source-tree-example -- examples/source-tree/sample/app
```

```
address:               72f3ac38e0e4fdd6c47b60b8235413470120ca9d1626256fecffc613aa78fa7d
ignoring names:        7db50f57a648f9a011863b1374e73a0f3fc38245734bc3f0646a958e4b599eae
```

## How it works

1. You turn your data into a graph: nodes with a kind and some fields, ordered or unordered children, and
   edges between nodes.
2. Every field is filed under one of five **dimensions**: structure, names, constants, types, trace events.
3. The graph is hashed once per dimension.
4. A **facet** is the set of dimensions a question compares, such as "everything except names". The address at
   a facet is put together from the per-dimension hashes.

What goes into the graph, and under which dimension, is up to you. That is where your own rules live: skip a
comment, ignore key order in a config file, treat line endings as equal.

## Use it from Rust

From [`hello`](crates/riff-catalog-core/examples/hello.rs):

```rust
/// The graph of `<variable> + 1`: a sum with two children.
fn plus_one(variable: &str) -> Result<Graph, CatalogError> {
    let owner = EntityKey::new("demo.expr", variable, "expr")?;
    let key = |part: &str| NodeKey::derived(owner.clone(), part);
    let (sum, lhs, rhs) = (key("sum")?, key("lhs")?, key("rhs")?);

    let mut graph = Graph::new(GraphKey::new(owner.clone(), "expr")?);
    graph.add_node(sum.clone(), "demo.add")?;
    graph.add_node(lhs.clone(), "demo.variable")?;
    graph.add_node(rhs.clone(), "demo.number")?;
    // Each fact is filed under a dimension, so a comparison can leave it out.
    graph.add_field(&lhs, Dimension::Names, "name", variable)?;
    graph.add_field(&rhs, Dimension::Constants, "value", 1u64)?;
    graph.add_child(&sum, "lhs", 0, &lhs)?;
    graph.add_child(&sum, "rhs", 0, &rhs)?;
    Ok(graph)
}

let policy = HashPolicy::new("demo/1", Keys::Free)?;
let names_ignored = Facet::names_blind(policy.policy_id());
let (x, y) = (plus_one("x")?, plus_one("y")?);
assert_eq!(graph_address(&policy, &x, &names_ignored)?, graph_address(&policy, &y, &names_ignored)?);
```

The hashing crates read no files and keep no state, so they can be called from inside a build system or an
incremental compiler.

| Crate | Use it for |
|---|---|
| `riff-catalog-schema` | the graph format and its JSON form; no hashing |
| `riff-catalog-core` | hashing, facets, addresses, digests of single nodes |
| `riff-catalog-align` | pairing the nodes of two graphs by content, and what differs between the pairs |
| `riff-catalog-exact` | exact comparison of small graphs |
| `riff-catalog-view` | saved graph transforms |
| `riff-catalog-claims` | recorded statements about addresses and about file contents |
| `riff-catalog-store` | keeping graphs in a directory: adding, grouping, comparing, derived copies, and a tool's own records (extension records) |
| `riff-catalog-tool` | the `riffcat-core` command-line program |

## Use it from another language

Write graphs as JSON, one per line, and use the [command-line tool](docs/command-line.md).
[`examples/outside-producer`](examples/outside-producer) does this from Python in about 100 lines.

## What an equal address means

- The two graphs are the same after dropping everything outside the facet.
- It is a statement about the graphs. It says nothing about behavior unless your graphs were built to make it so.
- A few very regular graphs can share an address although they differ. The library reports where that can
  happen, and `riff-catalog-exact` compares small graphs exactly. Details: [equal addresses](docs/equal-addresses.md).

## Checked twice

The hashing is written a second time in [Lean](lean/README.md). Both versions must produce the same bytes on a
set of test graphs, and the same ids for claims records. The Lean version does not yet cover the scoped
digests or the node pairing.

```sh
cargo test --workspace
(cd lean/check && lake exe check)
```

## Language support

Graph builders and tools for Solidity, Yul, EVM bytecode, Fe and others live in a separate repository,
riff-catalog-lab, which is not public yet.

Licence: Apache-2.0.
