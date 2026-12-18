/-
The lockstep comparator: `lake exe check`.

Reads `lean/golden/vectors.json` (produced by the Rust dumper
`crates/riff-catalog-core/tests/lean_vectors.rs`), reconstructs each input
graph, recomputes every digest with the Lean spec, and compares byte for byte
against the Rust-produced expectations: per-dimension graph digests, the bare
shape digest, the mixed-pairs mask, the stored joint digests, and every facet
address (combined or joint, as recorded; Lean's own needs-joint decision must
agree with the recorded one). The exactness bits are compared too: whether the
bare shape and each dimension have a discrete colouring, whether each stored
joint pass does, and whether each facet address is exact (through the facet
function, the one-call function and the hashes-only `facetExact`). The address of
every node at the `full` facet and at the `names_types` facet (`nodeAddresses`) is
compared too. Also verifies the pure-Lean BLAKE3 against:
  - the official known-answer vectors baked into the spec, and
  - the `blake3_kats` section of vectors.json (the SAME `blake3` crate riffcat
    ships), so the two BLAKE3s are pinned to each other.

A tiny self-contained JSON parser is used (no external dependency). The corpus
is emitted in a regular shape, but the parser is a real JSON value parser so the
file stays human-readable and serde-compatible.

Then reads `lean/golden/claims-vectors.json` (written by
`crates/riff-catalog-claims/tests/lean_vectors.rs`), decodes each claims record
as the Rust code writes it to JSON, recomputes its id with `Riffcat.Claims`, and
compares. That is reported on a line of its own, `claims: N checks PASS, M FAIL`,
so the lockstep count above is unchanged.

Then reads `lean/golden/support-vectors.json` (written by
`crates/riff-catalog-claims/tests/lean_support_vectors.rs`): support cases (a list of
evidence records, a predicate match, an acceptance and a list of checks, with the
result of the Rust `support`), set-root cases (a list of leaves with the Rust
`set_root`) and conjunction cases (two supports with the Rust `Support::and`). Each case
is recomputed with `Riffcat.Claims.support`, `Riffcat.setRoot` or `Riffcat.Claims.Support.and`
and compared. That is reported on a third line, `support: N checks PASS, M FAIL`.

Exit code is nonzero on any mismatch, so this doubles as a CI gate.
-/

import Riffcat.Schema
import Riffcat.Policy
import Riffcat.Encode
import Riffcat.Hash
import Riffcat.Reference
import Riffcat.Claims
import Riffcat.Support
import Riffcat.SetRoot
import Riffcat.Hash.Blake3
import Riffcat.Hash.Blake3Test

open Riffcat

/-! ## A minimal JSON parser (objects, arrays, strings, numbers, bools, null) -/

namespace Json

inductive Value where
  | str (s : String)
  | num (n : Int)
  | bool (b : Bool)
  | null
  | arr (xs : Array Value)
  | obj (kvs : Array (String × Value))
deriving Inhabited

/-- We parse over an `Array Char` with a `Nat` index, sidestepping the
`String.Pos` API (which is version-sensitive). -/
structure Parser where
  s : Array Char
  pos : Nat
deriving Inhabited

namespace Parser

def peek? (p : Parser) : Option Char :=
  if p.pos < p.s.size then some p.s[p.pos]! else none

def advance (p : Parser) : Parser := { p with pos := p.pos + 1 }

partial def skipWs (p : Parser) : Parser :=
  match p.peek? with
  | some c => if c == ' ' || c == '\n' || c == '\t' || c == '\r' then (p.advance).skipWs else p
  | none => p

/-- Parse a JSON string body (assumes the opening quote already consumed). -/
partial def parseStringBody (p : Parser) (acc : String) : Except String (String × Parser) :=
  match p.peek? with
  | none => .error "unterminated string"
  | some '"' => .ok (acc, p.advance)
  | some '\\' =>
    let p := p.advance
    match p.peek? with
    | none => .error "bad escape"
    | some c =>
      let p := p.advance
      match c with
      | '"' => parseStringBody p (acc.push '"')
      | '\\' => parseStringBody p (acc.push '\\')
      | '/' => parseStringBody p (acc.push '/')
      | 'n' => parseStringBody p (acc.push '\n')
      | 'r' => parseStringBody p (acc.push '\r')
      | 't' => parseStringBody p (acc.push '\t')
      | 'u' =>
        -- read 4 hex digits
        let hex := p
        let h0 := hex.peek?.getD '0'
        let hex := hex.advance
        let h1 := hex.peek?.getD '0'
        let hex := hex.advance
        let h2 := hex.peek?.getD '0'
        let hex := hex.advance
        let h3 := hex.peek?.getD '0'
        let hex := hex.advance
        let val := (hexv h0) * 4096 + (hexv h1) * 256 + (hexv h2) * 16 + (hexv h3)
        parseStringBody hex (acc.push (Char.ofNat val))
      | _ => parseStringBody p (acc.push c)
  | some c => parseStringBody p.advance (acc.push c)
where
  hexv (c : Char) : Nat :=
    let n := c.toNat
    if n >= 48 && n <= 57 then n - 48
    else if n >= 97 && n <= 102 then n - 97 + 10
    else if n >= 65 && n <= 70 then n - 65 + 10
    else 0

/-- Parse an integer (the corpus only ever emits integers as numbers). -/
partial def parseNumber (p : Parser) : Except String (Int × Parser) := do
  let mut p := p
  let mut neg := false
  if p.peek? == some '-' then
    neg := true
    p := p.advance
  let mut digits := ""
  let mut go := true
  while go do
    match p.peek? with
    | some c =>
      if c.isDigit then
        digits := digits.push c
        p := p.advance
      else
        go := false
    | none => go := false
  if digits.isEmpty then .error "expected number"
  else
    let n : Int := Int.ofNat digits.toNat!
    .ok (if neg then -n else n, p)

/-- Advance `n` characters. -/
def advanceN (p : Parser) (n : Nat) : Parser :=
  match n with | 0 => p | n + 1 => advanceN p.advance n

mutual

partial def parseValue (p0 : Parser) : Except String (Value × Parser) :=
  let p := p0.skipWs
  match p.peek? with
  | none => .error "unexpected end"
  | some '"' =>
    match parseStringBody p.advance "" with
    | .error e => .error e
    | .ok (s, p') => .ok (.str s, p')
  | some '{' => parseMembers p.advance #[]
  | some '[' => parseElements p.advance #[]
  | some 't' => .ok (.bool true, advanceN p 4)
  | some 'f' => .ok (.bool false, advanceN p 5)
  | some 'n' => .ok (.null, advanceN p 4)
  | some c =>
    if c == '-' || c.isDigit then
      match parseNumber p with
      | .error e => .error e
      | .ok (n, p') => .ok (.num n, p')
    else .error s!"unexpected char {c}"

/-- Parse array elements (opening `[` already consumed). -/
partial def parseElements (p0 : Parser) (acc : Array Value) : Except String (Value × Parser) :=
  let p1 := p0.skipWs
  if p1.peek? == some ']' then .ok (.arr acc, p1.advance)
  else
    match parseValue p1 with
    | .error e => .error e
    | .ok (v, p2) =>
      let p3 := p2.skipWs
      match p3.peek? with
      | some ',' => parseElements p3.advance (acc.push v)
      | some ']' => .ok (.arr (acc.push v), p3.advance)
      | _ => .error "expected , or ] in array"

/-- Parse object members (opening `{` already consumed). -/
partial def parseMembers (p0 : Parser) (acc : Array (String × Value))
    : Except String (Value × Parser) :=
  let p1 := p0.skipWs
  if p1.peek? == some '}' then .ok (.obj acc, p1.advance)
  else if p1.peek? != some '"' then .error "expected key string"
  else
    match parseStringBody p1.advance "" with
    | .error e => .error e
    | .ok (key, p2) =>
      let p3 := p2.skipWs
      if p3.peek? != some ':' then .error "expected :"
      else
        match parseValue p3.advance with
        | .error e => .error e
        | .ok (val, p4) =>
          let p5 := p4.skipWs
          match p5.peek? with
          | some ',' => parseMembers p5.advance (acc.push (key, val))
          | some '}' => .ok (.obj (acc.push (key, val)), p5.advance)
          | _ => .error "expected , or } in object"

end

end Parser

def parse (s : String) : Except String Value := do
  let (v, _) ← Parser.parseValue { s := s.toList.toArray, pos := 0 }
  .ok v

/-! ## Accessors -/

def Value.getObj? (v : Value) (key : String) : Option Value :=
  match v with
  | .obj kvs => (kvs.find? (fun (k, _) => k == key)).map (·.2)
  | _ => none

def Value.asStr! : Value → String
  | .str s => s
  | _ => ""

def Value.asInt! : Value → Int
  | .num n => n
  | _ => 0

def Value.asBool! : Value → Bool
  | .bool b => b
  | _ => false

def Value.asArr! : Value → Array Value
  | .arr xs => xs
  | _ => #[]

def Value.field (v : Value) (key : String) : Value :=
  (v.getObj? key).getD .null

end Json

/-! ## Reconstructing graphs from the op list -/

open Json

/-- A canonical key's bytes as printable text. The library keeps keys as bytes
only; the check program, which is not audited, reads them as UTF-8 for display
and to compare with the vectors' text. -/
private def keyText (b : ByteArray) : String := String.fromUTF8! b

/-- Build an entity NodeKey (kind is uniformly "n" for ops other than node,
which carry their own kind). -/
private def mkEntity (kind owner loc : String) : NodeKey :=
  match EntityKey.new kind owner loc with
  | .ok ek => .entity ek
  | .error _ => .entity ⟨⟨"x"⟩, ⟨"x"⟩, ⟨"x"⟩⟩

private def dimOfStr (s : String) : Dimension :=
  (Dimension.parse s).getD .structure_

private def valueOfOp (vkind value : String) : Riffcat.Value :=
  match vkind with
  | "u64" => .u64 (UInt64.ofNat value.toNat!)
  | "i64" => .i64 (parseSignedInt value)
  | "text" => .text value
  | "bool" => .bool (value == "1")
  | "bytes" => .bytes (hexToBytes value)
  | _ => .text value
where
  parseSignedInt (s : String) : Int :=
    if s.startsWith "-" then -(Int.ofNat (s.drop 1).toNat!) else Int.ofNat s.toNat!
  hexToBytes (s : String) : ByteArray :=
    Id.run do
      let chars := s.toList.toArray
      let mut out := ByteArray.empty
      let mut i := 0
      while i + 1 < chars.size + 1 && i + 1 <= chars.size do
        if i + 1 < chars.size then
          let hi := hexv chars[i]!
          let lo := hexv chars[i+1]!
          out := out.push (UInt8.ofNat (hi * 16 + lo))
          i := i + 2
        else
          i := i + 2
      return out
  hexv (c : Char) : Nat :=
    let n := c.toNat
    if n >= 48 && n <= 57 then n - 48
    else if n >= 97 && n <= 102 then n - 97 + 10
    else 0

/-- Replay the op list into a `Graph` with the given graph key. -/
def buildGraphFromOps (gk : GraphKey) (ops : Array Json.Value) : Graph := Id.run do
  let mut nodes : List Node := []
  let mut children : List ChildEdge := []
  let mut edges : List Edge := []
  for op in ops do
    let opName := (op.field "op").asStr!
    match opName with
    | "node" =>
      let key := mkEntity (op.field "kind").asStr! (op.field "owner").asStr! (op.field "local").asStr!
      let kind : Name := ⟨(op.field "node_kind").asStr!⟩
      nodes := nodes ++ [{ key := key, kind := kind, fields := [] }]
    | "field" =>
      let owner := (op.field "owner").asStr!
      let loc := (op.field "local").asStr!
      let dim := dimOfStr (op.field "dim").asStr!
      let fname : Name := ⟨(op.field "name").asStr!⟩
      let val := valueOfOp (op.field "vkind").asStr! (op.field "value").asStr!
      let key := mkEntity "n" owner loc
      -- append the field to the matching node
      nodes := nodes.map (fun nd =>
        if nd.key.canonicalKeyBytes == key.canonicalKeyBytes then
          { nd with fields := nd.fields ++ [{ dimension := dim, name := fname, value := val }] }
        else nd)
    | "child" =>
      let p := mkEntity "n" (op.field "p_owner").asStr! (op.field "p_local").asStr!
      let c := mkEntity "n" (op.field "c_owner").asStr! (op.field "c_local").asStr!
      let label : Name := ⟨(op.field "label").asStr!⟩
      let ordinal := UInt32.ofNat (op.field "ordinal").asInt!.toNat
      children := children ++ [{ parent := p, label := label, ordinal := ordinal, child := c }]
    | "edge" =>
      let s := mkEntity "n" (op.field "s_owner").asStr! (op.field "s_local").asStr!
      let t := mkEntity "n" (op.field "t_owner").asStr! (op.field "t_local").asStr!
      let label : Name := ⟨(op.field "label").asStr!⟩
      let role := (EdgeRole.parse (op.field "role").asStr!).getD .reference
      edges := edges ++ [{ source := s, label := label, target := t, role := role }]
    | _ => pure ()
  return { graphKey := gk, nodes := nodes, children := children, edges := edges }

/-! ## The comparator -/

structure Counters where
  pass : Nat := 0
  fail : Nat := 0

/-- Count one comparison, printing why it failed when it did. -/
def check (c : Counters) (what : String) (mismatch : Option String) : IO Counters :=
  match mismatch with
  | none => pure { c with pass := c.pass + 1 }
  | some why => do
    IO.println s!"{what}: FAIL {why}"
    pure { c with fail := c.fail + 1 }

/-- Compare a per-dimension digest map with the recorded `[{dim, digest}]`
array. `none` when they agree, else the first difference. -/
def dimDigestsMismatch (expected : Array Json.Value) (got : Hash.DimDigests) : Option String :=
  if expected.size != got.length then
    some s!"expected {expected.size} dimensions, got {got.length}"
  else
    expected.findSome? fun e =>
      let dim := dimOfStr (e.field "dim").asStr!
      let want := (e.field "digest").asStr!
      let gotHex := (got.get dim).map (·.toHex) |>.getD "<none>"
      if gotHex == want then none else some s!"{dim.asStr}: expected {want} got {gotHex}"

def policyOfLabel (label : String) : Except String HashPolicy :=
  match label with
  | "bound" => HashPolicy.new "test/1" .bound
  | "free" => HashPolicy.new "test/1" .free
  | _ => .error s!"unknown policy label {label}"

/-- Build a facet by name under a policy. -/
def facetOfName (name : String) (policyId : Digest) : Facet :=
  match name with
  | "full" => Facet.full policyId
  | "names_blind" => Facet.namesBlind policyId
  | "structure_only" => Facet.structureOnly policyId
  | "names_types" => { policyId := policyId, dimensions := [Dimension.names, Dimension.types] }
  | _ => Facet.full policyId

/-! ## Claims records: `golden/claims-vectors.json` -/

open Riffcat.Claims

private def decodeFacetAddress (v : Json.Value) : Except String FacetAddress := do
  let f := v.field "facet"
  let policyId ← digestOfHex (f.field "policy_id").asStr!
  let facet ← Facet.new policyId ((f.field "dimensions").asArr!.map (fun d => dimOfStr d.asStr!)).toList
  let value := v.field "value"
  match value.getObj? "combined", value.getObj? "joint" with
  | some (.obj kvs), _ =>
    -- the JSON keys are sorted as text; the address digest walks the dimensions in order
    let mut digests : List (Dimension × Digest) := []
    for d in Dimension.all do
      match kvs.find? (fun (k, _) => k == d.asStr) with
      | some (_, x) => digests := digests ++ [(d, ← digestOfHex x.asStr!)]
      | none => pure ()
    FacetAddress.new facet digests
  | _, some j => return FacetAddress.joint facet (← digestOfHex j.asStr!)
  | _, _ => throw "an address is neither combined nor joint"

private def decodeSubject (v : Json.Value) : Except String Subject :=
  match v.getObj? "address", v.getObj? "content", v.getObj? "fragment" with
  | some a, _, _ => do return .address (← decodeFacetAddress a)
  | _, some c, _ => do
    let some algorithm := ContentAlgorithm.parse (c.field "algorithm").asStr!
      | throw "unknown content algorithm"
    return .content algorithm (c.field "media").asStr! (← digestOfHex (c.field "digest").asStr!)
  | _, _, some g => do
    let f := g.field "facet"
    let facet ← Facet.new (← digestOfHex (f.field "policy_id").asStr!)
      ((f.field "dimensions").asArr!.map (fun d => dimOfStr d.asStr!)).toList
    let some kind := FragmentKind.parse (g.field "kind").asStr!
      | throw "unknown fragment kind"
    -- as the Rust reader does: a scoped digest exists per dimension
    if decide (kind = .scoped) && facet.dimensions.length != 1 then
      throw "a scoped fragment needs a facet of exactly one dimension"
    return .fragment facet kind (← digestOfHex (g.field "digest").asStr!)
  | _, _, _ => throw "a subject is neither an address, content nor a fragment"

private def decodePredicate (v : Json.Value) : Except String Predicate := do
  return { name := (v.field "name").asStr!, definition := ← digestOfHex (v.field "definition").asStr! }

private def decodeScope (v : Json.Value) : Except String Scope := do
  let assumptions ← match v.field "assumptions" with
    | .null => pure none
    | x => some <$> digestOfHex x.asStr!
  let d := v.field "domain"
  let domain ← match d, d.getObj? "listed", d.getObj? "generated" with
    | .str "all", _, _ => pure Domain.all
    | _, some l, _ => do
      pure (Domain.listed (← digestOfHex (l.field "root").asStr!) (UInt64.ofNat (l.field "count").asInt!.toNat))
    | _, _, some g => do
      pure (Domain.generated (← digestOfHex (g.field "generator").asStr!)
        (UInt64.ofNat (g.field "seed").asInt!.toNat) (UInt64.ofNat (g.field "count").asInt!.toNat))
    | _, _, _ => throw "unknown domain"
  return { assumptions := assumptions, domain := domain }

private def decodeWitness (v : Json.Value) : Witness :=
  { kind := (v.field "kind").asStr!
    payload := ((v.field "payload").asArr!.map (fun p => (p.asArr![0]!.asStr!, p.asArr![1]!.asStr!))).toList }

private def decodeBasis (v : Json.Value) : Except String Basis :=
  match Basis.parse v.asStr! with
  | some b => .ok b
  | none => .error s!"unknown basis {v.asStr!}"

private def decodeVerdict (v : Json.Value) : Except String Verdict :=
  match Verdict.parse v.asStr! with
  | some x => .ok x
  | none => .error s!"unknown verdict {v.asStr!}"

private def versionOf (v : Json.Value) : UInt32 :=
  UInt32.ofNat (v.field "schema_version").asInt!.toNat

private def decodeLink (v : Json.Value) : Except String Link := do
  return { version := versionOf v
           relation := ← decodePredicate (v.field "relation")
           left := ← decodeSubject (v.field "left")
           right := ← decodeSubject (v.field "right")
           scope := ← decodeScope (v.field "scope")
           verdict := ← decodeVerdict (v.field "verdict")
           basis := ← decodeBasis (v.field "basis")
           witness := decodeWitness (v.field "witness") }

private def decodeAttestation (v : Json.Value) : Except String Attestation := do
  return { version := versionOf v
           subject := ← decodeSubject (v.field "subject")
           property := ← decodePredicate (v.field "property")
           scope := ← decodeScope (v.field "scope")
           verdict := ← decodeVerdict (v.field "verdict")
           basis := ← decodeBasis (v.field "basis")
           witness := decodeWitness (v.field "witness") }

private def decodeCheck (v : Json.Value) : Except String Check := do
  let some targetKind := CheckTarget.parse (v.field "target_kind").asStr!
    | throw "unknown check target"
  return { version := versionOf v
           targetKind := targetKind
           target := ← digestOfHex (v.field "target").asStr!
           checker := (v.field "checker").asStr!
           verdict := ← decodeVerdict (v.field "verdict")
           witness := decodeWitness (v.field "witness") }

private def decodeClaim (v : Json.Value) : Except String Claim := do
  let f := v.field "facet"
  let facet ← Facet.new (← digestOfHex (f.field "policy_id").asStr!)
    ((f.field "dimensions").asArr!.map (fun d => dimOfStr d.asStr!)).toList
  let assumptions ← match v.field "assumptions" with
    | .null => pure none
    | x => some <$> digestOfHex x.asStr!
  return { version := versionOf v
           facet := facet
           left := ← decodeFacetAddress (v.field "left")
           right := ← decodeFacetAddress (v.field "right")
           witness := decodeWitness (v.field "witness")
           assumptions := assumptions }

/-- The ids a vector expects, paired with the ids Lean computes. A claim
vector also carries the id of the same claim without assumptions. -/
private def claimsVectorIds (vec : Json.Value) : Except String (List (String × String)) := do
  let record := vec.field "record"
  let expected := (vec.field "id").asStr!
  match (vec.field "kind").asStr! with
  | "subject" => return [((← decodeSubject record).subjectId.toHex, expected)]
  | "link" => return [((← decodeLink record).linkId.toHex, expected)]
  | "attestation" => return [((← decodeAttestation record).attestationId.toHex, expected)]
  | "check" => return [((← decodeCheck record).checkId.toHex, expected)]
  | "claim" =>
    let claim ← decodeClaim record
    return [(claim.claimId.toHex, expected),
            (({ claim with assumptions := none }).claimId.toHex, (vec.field "unconditional_id").asStr!)]
  | kind => throw s!"unknown vector kind {kind}"

/-- One check per vector: every id Lean computes equals the Rust id. -/
def claimsChecks (json : Json.Value) : IO Counters := do
  let mut c : Counters := {}
  let fileVersion := (json.field "claims_schema_version").asInt!
  if fileVersion != (CLAIMS_SCHEMA_VERSION.toNat : Int) then
    c ← check c "claims schema version"
      (some s!"the vectors are for version {fileVersion}, Lean mirrors {CLAIMS_SCHEMA_VERSION}")
  for vec in (json.field "vectors").asArr! do
    let name := (vec.field "name").asStr!
    let mismatch :=
      match claimsVectorIds vec with
      | .error e => some s!"ERROR {e}"
      | .ok ids =>
        (ids.find? (fun (got, expected) => got != expected)).map
          (fun (got, expected) => s!"expected {expected} got {got}")
    c ← check c s!"claims vector {name}" mismatch
  return c

/-! ## Support and set roots: `golden/support-vectors.json` -/

private def decodeEvidence (v : Json.Value) : Except String Evidence := do
  let some kind := CheckTarget.parse (v.field "kind").asStr!
    | throw s!"unknown record kind {(v.field "kind").asStr!}"
  return { kind := kind
           id := ← digestOfHex (v.field "id").asStr!
           predicate := ← decodePredicate (v.field "predicate")
           scope := ← decodeScope (v.field "scope")
           verdict := ← decodeVerdict (v.field "verdict")
           basis := ← decodeBasis (v.field "basis")
           subjectExact := (v.field "subject_exact").asBool! }

private def decodeWanted (v : Json.Value) : Except String PredicateMatch := do
  let definition ← match v.field "definition" with
    | .null => pure none
    | x => some <$> digestOfHex x.asStr!
  return { name := (v.field "name").asStr!, definition := definition }

private def decodeAcceptance (v : Json.Value) : Except String Acceptance := do
  let bases (key : String) : Except String (List Basis) :=
    (v.field key).asArr!.toList.mapM decodeBasis
  let domains ← (v.field "domains").asArr!.toList.mapM fun d =>
    match DomainKind.parse d.asStr! with
    | some kind => pure kind
    | none => throw s!"unknown domain kind {d.asStr!}"
  return { assumedRoots := ← (v.field "assumed_roots").asArr!.toList.mapM fun r => digestOfHex r.asStr!
           domains := domains
           bases := ← bases "bases"
           exactBases := ← bases "exact_bases" }

/-- What a support case expects, in the form `Support.render` prints. -/
private def expectedSupport (v : Json.Value) : String :=
  match (v.field "support").asStr! with
  | "refuted" => s!"refuted {(v.field "id").asStr!}"
  | other => other

/-- One check per support case: Lean's `support` over the decoded inputs equals
the Rust result. -/
private def supportCase (case : Json.Value) : Option String :=
  match (do
    let records ← (case.field "records").asArr!.toList.mapM decodeEvidence
    let wanted ← decodeWanted (case.field "wanted")
    let accept ← decodeAcceptance (case.field "acceptance")
    let checks ← (case.field "checks").asArr!.toList.mapM decodeCheck
    return support records wanted accept (RefutedTargets.fromChecks checks) : Except String Support) with
  | .error e => some s!"ERROR {e}"
  | .ok got =>
    let want := expectedSupport (case.field "expected")
    if got.render == want then none else some s!"expected {want} got {got.render}"

/-- One check per set-root case: Lean's `setRoot` equals the Rust root. -/
private def setRootCase (case : Json.Value) : Option String :=
  match (case.field "leaves").asArr!.toList.mapM (fun l => digestOfHex l.asStr!) with
  | .error e => some s!"ERROR {e}"
  | .ok leaves =>
    let got := (setRoot leaves).toHex
    let want := (case.field "root").asStr!
    if got == want then none else some s!"expected {want} got {got}"

/-- A support as the vectors write it: `{"support": "refuted", "id": hex}` or the bare name. -/
private def decodeSupport (v : Json.Value) : Except String Support :=
  match (v.field "support").asStr! with
  | "supported" => pure .supported
  | "unsupported" => pure .unsupported
  | "refuted" => do return .refuted (← digestOfHex (v.field "id").asStr!)
  | other => throw s!"unknown support {other}"

/-- One check per conjunction case: Lean's `Support.and` of the two decoded supports
equals the Rust result. -/
private def andCase (case : Json.Value) : Option String :=
  match (do
    let left ← decodeSupport (case.field "left")
    let right ← decodeSupport (case.field "right")
    return Support.and left right : Except String Support) with
  | .error e => some s!"ERROR {e}"
  | .ok got =>
    let want := expectedSupport (case.field "expected")
    if got.render == want then none else some s!"expected {want} got {got.render}"

def supportChecks (json : Json.Value) : IO Counters := do
  let mut c : Counters := {}
  let fileVersion := (json.field "claims_schema_version").asInt!
  if fileVersion != (CLAIMS_SCHEMA_VERSION.toNat : Int) then
    c ← check c "support schema version"
      (some s!"the vectors are for version {fileVersion}, Lean mirrors {CLAIMS_SCHEMA_VERSION}")
  for case in (json.field "support_cases").asArr! do
    c ← check c s!"support case {(case.field "name").asStr!}" (supportCase case)
  for case in (json.field "set_root_cases").asArr! do
    c ← check c s!"set_root case {(case.field "name").asStr!}" (setRootCase case)
  for case in (json.field "and_cases").asArr! do
    c ← check c s!"and case {(case.field "name").asStr!}" (andCase case)
  return c

partial def main : IO UInt32 := do
  let path := "../golden/vectors.json"
  let text ← IO.FS.readFile path
  let json ← match Json.parse text with
    | .ok v => pure v
    | .error e => do IO.eprintln s!"JSON parse error: {e}"; return 1
  let mut c : Counters := {}

  -- 1. BLAKE3 self-KATs
  let katFails := Riffcat.Blake3.runKats
  if katFails.isEmpty then
    IO.println "BLAKE3 self-KATs: PASS (all baked vectors)"
    c := { c with pass := c.pass + 1 }
  else
    IO.println s!"BLAKE3 self-KATs: FAIL ({katFails.length} mismatches)"
    c := { c with fail := c.fail + 1 }

  -- 2. BLAKE3 cross-check against the Rust blake3 crate (vectors.json)
  for kat in (json.field "blake3_kats").asArr! do
    let n := (kat.field "len").asInt!.toNat
    let expected := (kat.field "hash").asStr!
    let input := Id.run do
      let mut b := ByteArray.empty
      for i in [0:n] do b := b.push (UInt8.ofNat (i % 251))
      return b
    let got := Riffcat.Blake3.hashHex input
    if got == expected then
      c := { c with pass := c.pass + 1 }
    else
      IO.println s!"BLAKE3 crate KAT len={n}: FAIL expected {expected} got {got}"
      c := { c with fail := c.fail + 1 }

  -- 3. policy ids
  for pol in (json.field "policies").asArr! do
    let label := (pol.field "label").asStr!
    let expected := (pol.field "policy_id").asStr!
    match policyOfLabel label with
    | .error e => do IO.println s!"policy {label}: ERROR {e}"; c := { c with fail := c.fail + 1 }
    | .ok p =>
      let got := p.policyId.toHex
      if got == expected then c := { c with pass := c.pass + 1 }
      else
        IO.println s!"policy_id {label}: FAIL expected {expected} got {got}"
        c := { c with fail := c.fail + 1 }

  -- 4. vectors: graph digests, bare shape + mixed-pairs mask, joint digests,
  --    facet ids/addresses (combined or joint, as recorded)
  for vec in (json.field "vectors").asArr! do
    let name := (vec.field "name").asStr!
    let gkObj := vec.field "graph_key"
    let gk : GraphKey :=
      let owner := mkEntity (gkObj.field "kind").asStr! (gkObj.field "owner").asStr! (gkObj.field "local").asStr!
      match owner with
      | .entity ek => { owner := ek, localName := ⟨(gkObj.field "gk_local").asStr!⟩ }
      | _ => { owner := ⟨⟨"x"⟩, ⟨"x"⟩, ⟨"x"⟩⟩, localName := ⟨"x"⟩ }
    let g := buildGraphFromOps gk (vec.field "ops").asArr!
    for res in (vec.field "results").asArr! do
      let label := (res.field "policy").asStr!
      match policyOfLabel label with
      | .error _ => c := { c with fail := c.fail + 1 }
      | .ok p =>
        match Hash.digestGraph p gk g Dimension.all with
        | .error e => do
          IO.println s!"vector {name}/{label}: ERROR {e}"
          c := { c with fail := c.fail + 1 }
        | .ok gh =>
          -- graph digests per dimension
          for de in (res.field "graph").asArr! do
            let dim := dimOfStr (de.field "dim").asStr!
            let expected := (de.field "digest").asStr!
            let got := (gh.graph.get dim).map (·.toHex) |>.getD "<none>"
            if got == expected then c := { c with pass := c.pass + 1 }
            else
              IO.println s!"vector {name}/{label} dim={dim.asStr}: FAIL expected {expected} got {got}"
              c := { c with fail := c.fail + 1 }
          -- bare shape digest
          let expectedShape := (res.field "shape").asStr!
          if gh.shape.toHex == expectedShape then c := { c with pass := c.pass + 1 }
          else
            IO.println s!"vector {name}/{label} shape: FAIL expected {expectedShape} got {gh.shape.toHex}"
            c := { c with fail := c.fail + 1 }
          -- mixed-pairs mask
          let expectedMask := (res.field "mixed_pairs").asInt!
          if (gh.mixedPairs.toNat : Int) == expectedMask then c := { c with pass := c.pass + 1 }
          else
            IO.println s!"vector {name}/{label} mixed_pairs: FAIL expected {expectedMask} got {gh.mixedPairs.toNat}"
            c := { c with fail := c.fail + 1 }
          -- whether the colouring of the bare shape, and of each dimension, names
          -- every node
          c ← check c s!"vector {name}/{label} shape discrete"
            (let want := (res.field "shape_discrete").asBool!
             if gh.shapeDiscrete == want then none
             else some s!"expected {want} got {gh.shapeDiscrete}")
          let expectedDiscrete := (res.field "graph_discrete").asArr!
          c ← check c s!"vector {name}/{label} discrete dimension count"
            (if expectedDiscrete.size == gh.graph.length then none
             else some s!"expected {expectedDiscrete.size} dimensions, got {gh.graph.length}")
          for de in expectedDiscrete do
            let dim := dimOfStr (de.field "dim").asStr!
            let want := (de.field "discrete").asBool!
            let got := gh.graphDiscrete.contains dim
            c ← check c s!"vector {name}/{label} dim={dim.asStr} discrete"
              (if got == want then none else some s!"expected {want} got {got}")
          -- stored joint digests of the flagged dimension sets, with whether the
          -- colouring of each joint graph is discrete
          let expectedJoint := (res.field "joint_digests").asArr!
          match Hash.jointPasses p g gh with
          | .error e => do
            IO.println s!"vector {name}/{label} joint_digests: ERROR {e}"
            c := { c with fail := c.fail + 1 }
          | .ok gotPasses =>
            let gotJoint := gotPasses.map (fun (k, pass) => (k, pass.digest))
            if gotJoint.length == expectedJoint.size then c := { c with pass := c.pass + 1 }
            else
              IO.println s!"vector {name}/{label} joint_digests: FAIL expected {expectedJoint.size} entries got {gotJoint.length}"
              c := { c with fail := c.fail + 1 }
            for je in expectedJoint do
              let key := (je.field "key").asStr!
              let expected := (je.field "digest").asStr!
              let got := (gotJoint.find? (fun (k, _) => k == key)).map (·.2.toHex) |>.getD "<none>"
              if got == expected then c := { c with pass := c.pass + 1 }
              else
                IO.println s!"vector {name}/{label} joint digest {key}: FAIL expected {expected} got {got}"
                c := { c with fail := c.fail + 1 }
              let wantDiscrete := (je.field "discrete").asBool!
              let gotDiscrete := (gotPasses.find? (fun (k, _) => k == key)).map (·.2.discrete)
              c ← check c s!"vector {name}/{label} joint pass {key} discrete"
                (if gotDiscrete == some wantDiscrete then none
                 else some s!"expected {wantDiscrete} got {gotDiscrete}")
          -- facet ids + address digests
          for fe in (res.field "facets").asArr! do
            let fname := (fe.field "name").asStr!
            let facet := facetOfName fname p.policyId
            let expectedFid := (fe.field "facet_id").asStr!
            let gotFid := facet.facetId.toHex
            if gotFid == expectedFid then c := { c with pass := c.pass + 1 }
            else
              IO.println s!"vector {name}/{label} facet {fname} id: FAIL expected {expectedFid} got {gotFid}"
              c := { c with fail := c.fail + 1 }
            -- Lean's own needs-joint decision agrees with the recorded mode,
            -- and the combined projection refuses exactly the flagged facets
            let mode := (fe.field "mode").asStr!
            if gh.needsJoint facet == (mode == "joint") then c := { c with pass := c.pass + 1 }
            else
              IO.println s!"vector {name}/{label} facet {fname} mode: FAIL recorded {mode}, needs_joint {gh.needsJoint facet}"
              c := { c with fail := c.fail + 1 }
            let refusal := match gh.facetAddress facet with
              | .error e => e == Hash.facetNeedsJointPass
              | .ok _ => false
            if refusal == gh.needsJoint facet then c := { c with pass := c.pass + 1 }
            else
              IO.println s!"vector {name}/{label} facet {fname}: FAIL combined facet_address refusal does not match needs_joint"
              c := { c with fail := c.fail + 1 }
            let expectedAddr := (fe.field "address_digest").asStr!
            match Hash.facetAddress p g gh facet with
            | .error e => do
              IO.println s!"vector {name}/{label} facet {fname} address: ERROR {e}"
              c := { c with fail := c.fail + 1 }
            | .ok addr =>
              let gotAddr := addr.addressDigest.toHex
              if gotAddr == expectedAddr then c := { c with pass := c.pass + 1 }
              else
                IO.println s!"vector {name}/{label} facet {fname} address: FAIL expected {expectedAddr} got {gotAddr}"
                c := { c with fail := c.fail + 1 }
            -- the address with its exactness bit: the same address, and the bit
            -- Rust records
            let wantExact := (fe.field "exact").asBool!
            c ← check c s!"vector {name}/{label} facet {fname} exact"
              (match Hash.facetAddressWithExactness p g gh facet with
               | .error e => some s!"ERROR {e}"
               | .ok a =>
                 if a.address.addressDigest.toHex != expectedAddr then
                   some s!"address {a.address.addressDigest.toHex}, expected {expectedAddr}"
                 else if a.exact != wantExact then some s!"expected {wantExact} got {a.exact}"
                 else none)
            -- from the hashes alone the bit is true only where the address
            -- combines: a facet that needs the joint pass is never claimed
            c ← check c s!"vector {name}/{label} facet {fname} exact from the hashes alone"
              (let want := wantExact && mode == "combined"
               if gh.facetExact facet == want then none
               else some s!"expected {want} got {gh.facetExact facet}")
            if fname == "full" then
              c ← check c s!"vector {name}/{label} graph address with exactness"
                (match Hash.graphAddressWithExactness p g facet with
                 | .error e => some s!"ERROR {e}"
                 | .ok a =>
                   if a.address.addressDigest.toHex == expectedAddr && a.exact == wantExact then none
                   else some s!"expected {expectedAddr} {wantExact}, got {a.address.addressDigest.toHex} {a.exact}")
          -- the address of every node at a facet: the digest of the fragment the
          -- node starts, with only the facet's facts (the joint pass, per node)
          for ae in (res.field "node_addresses").asArr! do
            let fname := (ae.field "facet").asStr!
            let facet := facetOfName fname p.policyId
            let expectedAddrs := (ae.field "nodes").asArr!
            match Hash.nodeAddresses p g facet.dimensions with
            | .error e => do
              IO.println s!"vector {name}/{label} node addresses {fname}: ERROR {e}"
              c := { c with fail := c.fail + 1 }
            | .ok got =>
              c ← check c s!"vector {name}/{label} node addresses {fname} count"
                (if got.length == expectedAddrs.size then none
                 else some s!"expected {expectedAddrs.size} nodes, got {got.length}")
              for ne in expectedAddrs do
                let key := (ne.field "key").asStr!
                let want := (ne.field "digest").asStr!
                c ← check c s!"vector {name}/{label} node addresses {fname} {key.replace unitSep.toString " "}"
                  (match got.find? (fun (k, _) => k.canonicalKeyBytes == key.toUTF8) with
                   | none => some "missing"
                   | some (_, d) =>
                     if d.toHex == want then none else some s!"expected {want} got {d.toHex}")
          -- per-node digests: own facts, everything the node reaches, and the
          -- digests of its component
          let expectedNodes := (res.field "nodes").asArr!
          c ← check c s!"vector {name}/{label} node count"
            (if gh.nodes.length == expectedNodes.size then none
             else some s!"expected {expectedNodes.size} nodes, got {gh.nodes.length}")
          for ne in expectedNodes do
            let key := (ne.field "key").asStr!
            let where_ := s!"vector {name}/{label} node {key.replace unitSep.toString " "}"
            match gh.nodes.find? (fun (k, _) => k.canonicalKeyBytes == key.toUTF8) with
            | none => c ← check c s!"{where_}" (some "missing")
            | some (_, nh) =>
              c ← check c s!"{where_} local" (dimDigestsMismatch (ne.field "local").asArr! nh.localD)
              c ← check c s!"{where_} tree" (dimDigestsMismatch (ne.field "tree").asArr! nh.tree)
              let componentMismatch :=
                match ne.field "component", nh.component with
                | .null, none => none
                | .arr xs, some d => dimDigestsMismatch xs d
                | .null, some _ => some "expected no component digests"
                | _, none => some "expected component digests, got none"
                | _, _ => some "malformed component entry"
              c ← check c s!"{where_} component" componentMismatch
              let expectedIndex := (ne.field "component_index").asInt!.toNat
              c ← check c s!"{where_} component index"
                (if nh.componentIndex == expectedIndex then none
                 else some s!"expected component {expectedIndex}, got {nh.componentIndex}")
          -- components: their members and digests
          let expectedComps := (res.field "components").asArr!
          c ← check c s!"vector {name}/{label} component count"
            (if gh.components.size == expectedComps.size then none
             else some s!"expected {expectedComps.size} components, got {gh.components.size}")
          for ce in expectedComps do
            let idx := (ce.field "index").asInt!.toNat
            let where_ := s!"vector {name}/{label} component {idx}"
            match gh.components.find? (fun cc => cc.componentIndex.toNat == idx) with
            | none => c ← check c where_ (some "missing")
            | some cc =>
              let want := ((ce.field "members").asArr!.map (·.asStr!)).qsort (fun a b => a < b)
              let got := (cc.members.map (fun m => keyText m.canonicalKeyBytes)).qsort (fun a b => a < b)
              c ← check c s!"{where_} members"
                (if want == got then none else some s!"expected {want} got {got}")
              c ← check c s!"{where_} digests" (dimDigestsMismatch (ce.field "digests").asArr! cc.digests)
          -- the edges between components, as a list in the order they are kept in
          let edgeLine (role label : String) (ordinal fromComp toComp : Nat) (src tgt : String) : String :=
            s!"{fromComp}>{toComp} {role} {label} {ordinal} {src} -> {tgt}"
          let expectedEdges := (res.field "component_edges").asArr!.map (fun ee =>
            edgeLine (ee.field "role").asStr! (ee.field "label").asStr!
              (ee.field "ordinal").asInt!.toNat (ee.field "from").asInt!.toNat
              (ee.field "to").asInt!.toNat (ee.field "source").asStr! (ee.field "target").asStr!)
          let gotEdges := gh.componentEdges.map (fun e =>
            edgeLine e.role e.label e.ordinal.toNat e.fromComp e.toComp
              (keyText e.source.canonicalKeyBytes) (keyText e.target.canonicalKeyBytes))
          let readable := fun (xs : Array String) => xs.map (·.replace unitSep.toString " ")
          c ← check c s!"vector {name}/{label} component edges"
            (if expectedEdges == gotEdges then none
             else some s!"expected {readable expectedEdges} got {readable gotEdges}")
          c ← check c s!"vector {name}/{label} component edges go to lower indices"
            (if gh.componentEdges.all (fun e => e.toComp < e.fromComp) then none
             else some "an edge goes to an equal or higher component index")

  IO.println ""
  IO.println s!"lockstep: {c.pass} checks PASS, {c.fail} FAIL"

  -- 5. claims record ids (a separate file and a separate count)
  let claimsText ← IO.FS.readFile "../golden/claims-vectors.json"
  let claimsJson ← match Json.parse claimsText with
    | .ok v => pure v
    | .error e => do IO.eprintln s!"claims JSON parse error: {e}"; return 1
  let k ← claimsChecks claimsJson
  IO.println s!"claims: {k.pass} checks PASS, {k.fail} FAIL"

  -- 6. support rule and set roots (a third file and a third count)
  let supportText ← IO.FS.readFile "../golden/support-vectors.json"
  let supportJson ← match Json.parse supportText with
    | .ok v => pure v
    | .error e => do IO.eprintln s!"support JSON parse error: {e}"; return 1
  let sv ← supportChecks supportJson
  IO.println s!"support: {sv.pass} checks PASS, {sv.fail} FAIL"

  if c.fail == 0 && k.fail == 0 && sv.fail == 0 then
    IO.println "ALL GREEN: Lean spec matches the Rust corpus byte for byte."
    return 0
  else
    return 1
