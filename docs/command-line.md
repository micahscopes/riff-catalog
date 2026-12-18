# The command-line tool

For data produced outside Rust, or for looking at stored graphs by hand.

## Words

| Word | Meaning |
|---|---|
| recipe | a named, versioned way to turn something into graphs, such as `calc/1` |
| declaration | a JSON file listing what a recipe's graphs may contain; every graph is checked against it |
| unit | one graph, with its recipe, what kind of thing it is, and a display name |
| world | where a batch of units came from: a compiler and commit, a model, a run |
| dimension | one of five groups a fact is filed under: structure, names, constants, types, trace events |
| facet | the dimensions a question compares; `names-blind` compares all but names |
| bound or free keys | whether node identities must match too (bound), or only the shape they form (free) |

## Commands

```sh
cargo install --locked --path crates/riff-catalog-tool
```

Write units as JSON, one per line, and a declaration as a JSON file. Any language will do;
[`examples/outside-producer/producer.py`](../examples/outside-producer/producer.py) is about 100 lines.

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
| `diff` | compares two selections dimension by dimension; with `--nodes`, lists the nodes that differ, or with `--json` prints them as one object |
| `root` | one hash for everything stored, whatever the order it was added in |
| `recipes`, `declaration` | lists recipes; prints a declaration, or drafts one from example units |
| `view` | applies a saved graph transform and stores the results |
| `derive` | stores a copy of units in which chosen edge roles count as dependencies, beside the originals |
| `claim`, `attest` | records that two addresses are equivalent, or that one subject has a property, with the evidence; see [claims](claims.md) |
| `link add`, `link list` | records and lists directed links between subjects (stored rows, files, fragments), and can store a file as the right end; see [claims](claims.md#naming-a-subject-on-the-command-line) |
| `support` | what the attestations about one subject say about a property, which of them count and why the others do not |
| `path` | the chains of links that fit a pattern of relations from one subject, how well each is supported, and the diamonds they close; infers no link; see [claims](claims.md#paths-and-diamonds) |

Everything is stored as JSON-lines files in one directory (`--corpus`, default `./corpus`). `diff --nodes` also keeps
the digests it computes in `node-digests/` there, so that a repeated comparison hashes nothing; the directory can be
deleted at any time (see [comparing](comparing.md#the-digests-kept-in-the-corpus)).

More: [comparing two units node by node](comparing.md), [claims and attestations](claims.md).
