/-
The pure-data interchange model, mirroring `crates/riff-catalog-schema`.

Mirrors: dimension.rs, value.rs, text.rs (the Name/Digest rules that matter),
key.rs (EntityKey/NodeKey/GraphKey + canonical_key joins), graph.rs
(Field, Node, ChildEdge, Edge, EdgeRole, Graph, validate).

Validation here is the same closed set of rules as Rust (non-empty Name, no
unit separator, no duplicate node, endpoints present). We model errors with a
`String` reason; the digest engine never reaches a digest on an invalid graph,
same as Rust.

These types carry no hashing; that lives in Encode/Hash, exactly as the Rust
crate boundary splits schema from core.
-/

namespace Riffcat

/-! ## text helpers

Text that is hashed or compared is handled as UTF-8 bytes. Canonical keys exist
only as bytes (`canonicalKeyBytes`), which are what the digests hash and what
keys are compared and sorted by; they have no `String` form here. A few
`String` values are still built by `strCat`, which joins strings through their
bytes and decodes the result into characters, and then calls `String.ofList`,
because `String.append` and the traversal functions of `String` depend on axioms
in this Lean version, while `String.ofList`, `toUTF8` and `Char.ofNat` do not.
`strCat` builds the text of error messages, `dimensionsKey` and the field names
of a joint graph (`jointGraph`). -/

/-- Lexicographic byte order (Rust `Vec<u8>` and `str` Ord): the first differing
byte decides; a proper prefix is smaller. `i` is the index being compared and
`fuel` is the number of indices left, so the recursion is structural. -/
def bytesLt.go (a b : ByteArray) : Nat → Nat → Bool
  | 0, _ => decide (a.size < b.size)
  | fuel + 1, i =>
    let x := a.get! i
    let y := b.get! i
    if x < y then true
    else if y < x then false
    else bytesLt.go a b fuel (i + 1)

/-- Lexicographic byte order (Rust `Vec<u8>` Ord): shorter is smaller when it is
a prefix. Text is compared as `toUTF8` bytes, which is Rust's `str` order. -/
def bytesLt (a b : ByteArray) : Bool :=
  bytesLt.go a b (min a.size b.size) 0

/-- Decode UTF-8 into characters, `fuel` steps from index `i`, collecting the
characters in reverse in `acc`. Every step consumes at least one byte, so the
size of the input is enough fuel. Input is always the encoding of a `String`,
which is valid UTF-8. -/
def utf8Chars.go (b : ByteArray) : Nat → Nat → List Char → List Char
  | 0, _, acc => acc
  | fuel + 1, i, acc =>
    if i < b.size then
      let b0 := (b.data.getD i 0).toNat
      let b1 := (b.data.getD (i + 1) 0).toNat % 64
      let b2 := (b.data.getD (i + 2) 0).toNat % 64
      let b3 := (b.data.getD (i + 3) 0).toNat % 64
      if b0 < 0x80 then
        utf8Chars.go b fuel (i + 1) (Char.ofNat b0 :: acc)
      else if b0 < 0xE0 then
        utf8Chars.go b fuel (i + 2) (Char.ofNat ((b0 % 32) * 64 + b1) :: acc)
      else if b0 < 0xF0 then
        utf8Chars.go b fuel (i + 3)
          (Char.ofNat ((b0 % 16) * 4096 + b1 * 64 + b2) :: acc)
      else
        utf8Chars.go b fuel (i + 4)
          (Char.ofNat ((b0 % 8) * 262144 + b1 * 4096 + b2 * 64 + b3) :: acc)
    else acc

/-- The characters encoded by a UTF-8 byte array. -/
def utf8Chars (b : ByteArray) : List Char :=
  (utf8Chars.go b b.size 0 []).reverse

/-- The `String` whose UTF-8 encoding is `b` (for `b` that is valid UTF-8). -/
def utf8ToString (b : ByteArray) : String :=
  String.ofList (utf8Chars b)

/-- Concatenate strings, through their UTF-8 bytes. -/
def strCat (parts : List String) : String :=
  utf8ToString (parts.foldl (fun acc s => acc ++ s.toUTF8) ByteArray.empty)

/-! ## text.rs: the unit separator, Name, Digest -/

/-- Separator used when joining key parts (U+001F). Excluded from every
validated text so canonical joins are unambiguous. -/
def unitSep : Char := Char.ofNat 0x1f

/-- The UTF-8 encoding of `unitSep`. -/
def unitSepBytes : ByteArray := ByteArray.empty.push 0x1f

/-- A validated non-empty string with no unit separator. We keep the raw string
plus a proof-free wrapper; construction goes through `Name.new`. -/
structure Name where
  raw : String
deriving DecidableEq, Inhabited

/-- The unit separator is U+001F, one byte below 0x80, and no other character
encodes to a byte below 0x80, so scanning the bytes finds exactly the same
strings as scanning the characters. -/
def Name.new (value : String) (field : String) : Except String Name :=
  if value.isEmpty then
    .error (strCat [field, " must not be empty"])
  else if value.toUTF8.data.foldl (fun found b => found || decide (b = 0x1f)) false then
    .error (strCat [field, " must not contain the unit separator"])
  else
    .ok ⟨value⟩

def Name.asStr (n : Name) : String := n.raw

/-- A 32-byte digest, stored as a `ByteArray`. Rendered as 64 lowercase hex. -/
structure Digest where
  bytes : ByteArray
deriving Inhabited

def hexDigits : Array Char :=
  #['0','1','2','3','4','5','6','7','8','9','a','b','c','d','e','f']

/-- Lowercase hex of a byte array, two digits per byte. -/
def hexOfBytes (b : ByteArray) : String :=
  String.ofList
    ((List.range b.size).foldl
      (fun (acc : List Char) i =>
        let byte := (b.get! i).toNat
        hexDigits[byte % 16]! :: hexDigits[byte / 16]! :: acc) []).reverse

def Digest.toHex (d : Digest) : String := hexOfBytes d.bytes

/-- Two digests are equal when their hex renderings are equal, which is when
their bytes are equal (the rendering is injective). -/
instance : BEq Digest where
  beq a b := a.bytes == b.bytes

/-! ## dimension.rs -/

inductive Dimension where
  | structure_
  | names
  | constants
  | types
  | traceEvents
deriving DecidableEq, Repr, Inhabited

namespace Dimension

/-- The closed set, in declaration order. This order is also the `BTreeMap`
iteration / sort order Rust uses, because `Dimension`'s `Ord` derives from the
variant order. Verified against Rust via the golden vectors. -/
def all : List Dimension :=
  [.structure_, .names, .constants, .types, .traceEvents]

def asStr : Dimension → String
  | .structure_   => "structure"
  | .names        => "names"
  | .constants    => "constants"
  | .types        => "types"
  | .traceEvents  => "trace_events"

def parse (s : String) : Option Dimension :=
  all.find? (fun d => decide (d.asStr = s))

/-- Ordinal in the closed set, matching the derived `Ord` (declaration order). -/
def ord : Dimension → Nat
  | .structure_   => 0
  | .names        => 1
  | .constants    => 2
  | .types        => 3
  | .traceEvents  => 4

def lt (a b : Dimension) : Bool := a.ord < b.ord

end Dimension

/-! ## value.rs -/

inductive Value where
  | text (s : String)
  | bool (b : Bool)
  | u64 (n : UInt64)
  | i64 (n : Int)
  | bytes (b : ByteArray)
deriving Inhabited

/-- Structural equality of values, matching Rust's derived `PartialEq`. -/
def Value.beq : Value → Value → Bool
  | .text a, v =>
    match v with
    | .text b  => decide (a = b)
    | .bool _  => false
    | .u64 _   => false
    | .i64 _   => false
    | .bytes _ => false
  | .bool a, v =>
    match v with
    | .text _  => false
    | .bool b  => decide (a = b)
    | .u64 _   => false
    | .i64 _   => false
    | .bytes _ => false
  | .u64 a, v =>
    match v with
    | .text _  => false
    | .bool _  => false
    | .u64 b   => decide (a = b)
    | .i64 _   => false
    | .bytes _ => false
  | .i64 a, v =>
    match v with
    | .text _  => false
    | .bool _  => false
    | .u64 _   => false
    | .i64 b   => decide (a = b)
    | .bytes _ => false
  | .bytes a, v =>
    match v with
    | .text _  => false
    | .bool _  => false
    | .u64 _   => false
    | .i64 _   => false
    | .bytes b => a == b

instance : BEq Value := ⟨Value.beq⟩

/-- Total order on values matching Rust's derived `Ord`: first by the variant
order (Text < Bool < U64 < I64 < Bytes, the declaration order), then within a
variant by the inner value's order. This is the ordering `local_node_digests`
relies on to sort fields by `(name, value)`. -/
def Value.variantOrd : Value → Nat
  | .text _  => 0
  | .bool _  => 1
  | .u64 _   => 2
  | .i64 _   => 3
  | .bytes _ => 4

/-- `lt a b` is true iff `a < b` under the derived `Ord`. Text is compared by
its UTF-8 bytes, as Rust compares `str`. -/
def Value.lt (a b : Value) : Bool :=
  let va := a.variantOrd
  let vb := b.variantOrd
  if va != vb then decide (va < vb)
  else
    match a with
    | .text x =>
      match b with
      | .text y  => bytesLt x.toUTF8 y.toUTF8
      | .bool _  => false
      | .u64 _   => false
      | .i64 _   => false
      | .bytes _ => false
    | .bool x =>
      match b with
      | .text _  => false
      | .bool y  => !x && y
      | .u64 _   => false
      | .i64 _   => false
      | .bytes _ => false
    | .u64 x =>
      match b with
      | .text _  => false
      | .bool _  => false
      | .u64 y   => decide (x < y)
      | .i64 _   => false
      | .bytes _ => false
    | .i64 x =>
      match b with
      | .text _  => false
      | .bool _  => false
      | .u64 _   => false
      | .i64 y   => decide (x < y)
      | .bytes _ => false
    | .bytes x =>
      match b with
      | .text _  => false
      | .bool _  => false
      | .u64 _   => false
      | .i64 _   => false
      | .bytes y => bytesLt x y

/-! ## key.rs -/

structure EntityKey where
  kind : Name
  owner : Name
  localName : Name
deriving Inhabited

def EntityKey.new (kind owner localName : String) : Except String EntityKey := do
  let kind ← Name.new kind "entity key kind"
  let owner ← Name.new owner "entity key owner"
  let localName ← Name.new localName "entity key local"
  return ⟨kind, owner, localName⟩

/-- The canonical key as UTF-8 bytes. -/
def EntityKey.canonicalKeyBytes (k : EntityKey) : ByteArray :=
  k.kind.raw.toUTF8 ++ unitSepBytes ++ k.owner.raw.toUTF8 ++ unitSepBytes
    ++ k.localName.raw.toUTF8

inductive NodeKey where
  | entity (key : EntityKey)
  | derived (owner : EntityKey) (localName : Name)
deriving Inhabited

/-- The canonical key as UTF-8 bytes. -/
def NodeKey.canonicalKeyBytes : NodeKey → ByteArray
  | .entity key => "entity:".toUTF8 ++ key.canonicalKeyBytes
  | .derived owner localName =>
      "derived:".toUTF8 ++ owner.canonicalKeyBytes ++ unitSepBytes ++ localName.raw.toUTF8

/-- Node keys compare by their canonical key string, matching how `build`
sorts nodes and how `BTreeMap<NodeKey, _>` is iterated for the digest. Equal
strings have equal UTF-8 bytes and conversely. -/
instance : BEq NodeKey where
  beq a b := a.canonicalKeyBytes == b.canonicalKeyBytes

structure GraphKey where
  owner : EntityKey
  localName : Name
deriving Inhabited

def GraphKey.new (owner : EntityKey) (localName : String) : Except String GraphKey := do
  let localName ← Name.new localName "graph key local"
  return ⟨owner, localName⟩

/-- The canonical key as UTF-8 bytes. -/
def GraphKey.canonicalKeyBytes (k : GraphKey) : ByteArray :=
  k.owner.canonicalKeyBytes ++ unitSepBytes ++ k.localName.raw.toUTF8

instance : BEq GraphKey where
  beq a b := a.canonicalKeyBytes == b.canonicalKeyBytes

/-! ## graph.rs -/

structure Field where
  dimension : Dimension
  name : Name
  value : Value
deriving Inhabited

structure Node where
  key : NodeKey
  kind : Name
  fields : List Field
deriving Inhabited

structure ChildEdge where
  parent : NodeKey
  label : Name
  ordinal : UInt32
  child : NodeKey
deriving Inhabited

inductive EdgeRole where
  | graph
  | control
  | data
  | reference
  | call
  | dependency
  | origin
deriving DecidableEq, Repr, Inhabited

namespace EdgeRole

def asStr : EdgeRole → String
  | .graph      => "graph"
  | .control    => "control"
  | .data       => "data"
  | .reference  => "reference"
  | .call       => "call"
  | .dependency => "dependency"
  | .origin     => "origin"

def parse (s : String) : Option EdgeRole :=
  [EdgeRole.graph, .control, .data, .reference, .call, .dependency, .origin].find?
    (fun r => decide (r.asStr = s))

/-- Only `Dependency` participates in cycle checks and SCC condensation. -/
def isRecursive : EdgeRole → Bool
  | .graph      => false
  | .control    => false
  | .data       => false
  | .reference  => false
  | .call       => false
  | .dependency => true
  | .origin     => false

end EdgeRole

structure Edge where
  source : NodeKey
  label : Name
  target : NodeKey
  role : EdgeRole
deriving Inhabited

/-- The canonical interchange form of one lowered unit.

Rust stores `nodes` as a `BTreeMap<NodeKey, Node>`; we keep an explicit list and
canonicalize (sort + dedup-check) where the engine relies on it, mirroring how
`IndexedGraph::build` re-sorts by canonical key anyway. -/
structure Graph where
  graphKey : GraphKey
  nodes : List Node
  children : List ChildEdge
  edges : List Edge
deriving Inhabited

namespace Graph

/-- Does a node with this key exist? -/
def hasNode (g : Graph) (key : NodeKey) : Bool :=
  g.nodes.any (fun n => n.key == key)

/-- Does any key occur twice? -/
def hasDuplicateKey : List ByteArray → Bool
  | [] => false
  | k :: ks => ks.any (fun k' => k' == k) || hasDuplicateKey ks

/-- `validate`, mirroring graph.rs: every map key equals its node's own key
(trivially true here since we store the node directly), the node set has no
duplicate canonical keys, and every child/edge endpoint is present. -/
def validate (g : Graph) : Except String Unit := do
  -- duplicate node keys
  if hasDuplicateKey (g.nodes.map (fun n => n.key.canonicalKeyBytes)) then
    .error "duplicate node key"
  g.children.foldlM (fun _ c => do
    unless g.hasNode c.parent do
      .error (strCat ["missing node key ", hexOfBytes c.parent.canonicalKeyBytes])
    unless g.hasNode c.child do
      .error (strCat ["missing node key ", hexOfBytes c.child.canonicalKeyBytes])) ()
  g.edges.foldlM (fun _ e => do
    unless g.hasNode e.source do
      .error (strCat ["missing node key ", hexOfBytes e.source.canonicalKeyBytes])
    unless g.hasNode e.target do
      .error (strCat ["missing node key ", hexOfBytes e.target.canonicalKeyBytes])) ()
  return ()

end Graph

end Riffcat
