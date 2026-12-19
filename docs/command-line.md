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
| `addresses` | prints each stored row's full 64-hex address at a facet and whether that address is exact, one line per row |
| `overlap` | lists the addresses two selections share |
| `diff` | compares two selections dimension by dimension, pairing units by their exact names; with `--nodes`, lists the nodes that differ, or with `--json` prints them as one object |
| `root` | one hash for everything stored, whatever the order it was added in |
| `recipes`, `declaration` | lists recipes; prints a declaration, or drafts one from example units |
| `view` | applies a saved graph transform and stores the results |
| `derive` | stores a copy of units in which chosen edge roles count as dependencies, beside the originals |
| `claim`, `attest` | records that two addresses are equivalent, or that one subject has a property, with the evidence; see [claims](claims.md) |
| `link add`, `link list` | records and lists directed links between subjects (stored rows, files, fragments), and can store a file as the right end; see [claims](claims.md#naming-a-subject-on-the-command-line) |
| `support` | what the attestations about one subject say about a property, which of them count and why the others do not |
| `path` | the chains of links that fit a pattern of relations from one subject, how well each is supported, and the diamonds they close; infers no link; see [claims](claims.md#paths-and-diamonds) |

`addresses --unit <unit> [--mode shape|identity] [--facet <facet>] [--name <name>]` prints one line per stored row of the
unit, sorted by name and then batch. The columns are `address` (the full 64-hex digest of the row's address at the facet,
where `bucket` prints the first 16 characters), `exact` (`yes` when equal addresses at this facet mean the same graph,
`no` when the row does not claim that), `artifact` (the batch the row was stored in) and `name`. `--mode` defaults to
`shape` and `--facet` to `all`; `--name` keeps only the rows with exactly that name. With `--json` the output is an array
of objects with the fields `address`, `exact` (a JSON boolean), `artifact` and `name`. Each row keeps its own address:
claims are not applied and no row is gated out.

Everything is stored as JSON-lines files in one directory (`--corpus`, default `./corpus`). `diff --nodes` also keeps
the digests it computes in `node-digests/` there, so that a repeated comparison hashes nothing; the directory can be
deleted at any time (see [comparing](comparing.md#the-digests-kept-in-the-corpus)).

A tool built on the library can keep records of its own in the same files, as extension records. An extension record
has a `kind`, a versioned name the tool chooses (for example `acme.timing/1`), an optional `artifact_id` that ties it to
a batch, and `data`, any JSON. The commands store and replace it with its batch and never read `data`; it is not part
of any digest, address or query result. A tool reads its records back with `Corpus::extensions(kind)`. A tool whose unit
names carry a part that differs between runs can pass `diff` a function that maps a name to the key it is paired by
(`run_with_pairing`); `riffcat-core` pairs by the exact name.

A corpus written by an older tool may hold `observation` lines, a record kind that no longer exists. Reading the corpus
in full stops with a message naming the file and line; ingest the corpus again with the tool that wrote it.

More: [comparing two units node by node](comparing.md), [claims and attestations](claims.md).
