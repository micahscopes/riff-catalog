# What an equal address tells you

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
- `node_addresses(policy, graph, facet)` gives the address of every node at a facet, as a `NodeAddress`: a digest and an
  `exact` bit. The digest covers the node, what it reaches along child links and dependency edges, and only the
  facet's facts. For a facet of several dimensions it is taken from the graph that holds all the facet's facts at once
  (`joint_graph`), because the per-dimension digests of a node cannot tell apart two nodes that carry the same facts
  but pair them differently: two parents whose children have the names a, b and the types X, Y, paired as (a, X), (b, Y)
  under one parent and as (a, Y), (b, X) under the other, have equal digests at `names` and at `types` and different
  addresses at both together. A facet of one dimension has no pairing to get wrong, and its address is the node's
  digest at that dimension. When `exact` is true, a node of any graph with an equal address starts the same fragment
  once only the facet's facts are kept (isomorphic with free keys, equal with bound keys); when it is false, equal
  addresses mean only that colour refinement cannot tell the fragments apart. The bit is the one `is_exact` gives for
  the node's component, read in the graph that holds the facet's facts. The node's parents and its edges of other roles
  are not part of the fragment.
- The hashing result reports separately where the address of a whole graph is exact. `shape_discrete` says that the
  colouring of the bare shape gives every node a colour of its own: no two nodes can be exchanged by a symmetry, and
  every address of the graph is then exact. `graph_discrete` lists the dimensions at which the final colouring of
  that dimension does. `facet_exact(facet)` answers for one facet: true means equal addresses mean the same graph
  after dropping everything outside the facet (isomorphic with free keys, equal with bound keys), and false means
  only that colour refinement cannot tell the graphs apart. With bound keys every address is exact. A facet whose
  address needs the joint pass is exact when the colouring of the joint graph is discrete (`joint_passes`); `facet_exact`
  on the hashes alone does not know that and answers false for it, and `Address.exact` below is the whole answer. A stored
  digest row keeps the bits as `exactness`, and a row stored without them claims nothing. Nothing in it is hashed.
- `graph_address_with_exactness(policy, graph, facet)` returns an `Address`: the facet address and its `exact` bit,
  decided in one place from the bits above, with the joint pass taken from the same graph where the facet needs it.
  `facet_address_with_exactness` does the same from `GraphHashes` already computed, so that several facets of one
  graph hash it once. `graph_address` gives the digest of the same address and drops the bit. An `exact` address
  is injective: equal addresses mean the same graph, up to hash collisions. The attestation gate relies on this: a
  `proof` record about an address counts for `--require` only when the address is exact (see
  [claims](claims.md)). An address that is not `exact` is
  still invariant: graphs that are the same have equal addresses.
- Hash collisions are assumed not to happen (BLAKE3).
