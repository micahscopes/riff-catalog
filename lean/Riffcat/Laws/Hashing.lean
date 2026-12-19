/-
Facts about hashing computations (`Hashing`), for the proof that equal address
digests give equal per-dimension digests (Law 2, address form, in `Riffcat.Laws`).

  - `Blake3.hash_size`: the output of BLAKE3 has 32 bytes, whatever the input;
  - `Hashing.Post`: a postcondition on the value a hashing computation returns.
    It holds of a computation that fails. Rules: `post_pure`, `post_bind`,
    `post_bind_any` (used for a step whose value is not needed, lifted `Except`
    values included), `post_hashLogged` and `post_foldlM` (list folds);
  - `digestGraphH_post` and `digestGraph_widths`: every digest in the
    per-dimension map of `GraphHashes` has 32 bytes (`get_mem` reads an entry
    of the map as a member of the list);
  - `facetDigests_fold` and `facetAddress_spec`: what `GraphHashes.facetAddress`
    returns;
  - `addressBytes_combined`: the bytes of a combined facet address, as a list;
  - `entries_cancel`: equal entry bytes over one list of dimensions, with
    32-byte digests, give equal digests entry by entry.

Nothing here is classical: the postcondition is read off the definitions.
-/

import Riffcat.Reference
import Riffcat.Laws.Bytes
import Riffcat.Laws.Encoding

namespace Riffcat

/-! ## The size of a BLAKE3 digest -/

namespace Blake3

theorem push_u32le_size (o : ByteArray) (x : UInt32) :
    ((u32le x).foldl (fun o byte => o.push byte) o).size = o.size + 4 := by
  simp [u32le]

theorem fold_u32le_size (cv : Array UInt32) :
    ∀ (l : List Nat) (o : ByteArray),
      (l.foldl (fun out w => (u32le cv[w]!).foldl (fun o byte => o.push byte) out) o).size
        = o.size + 4 * l.length
  | [], o => by simp
  | w :: l, o => by
    simp only [List.foldl_cons, List.length_cons]
    rw [fold_u32le_size cv l, push_u32le_size]
    omega

theorem hash_size (input : ByteArray) : (hash input).size = 32 := by
  unfold hash
  dsimp only
  rw [fold_u32le_size]
  simp

end Blake3

/-! ## A postcondition for hashing computations -/

namespace Hashing

/-- Every value a hashing computation returns, from any starting log, satisfies `P`. -/
def Post {α : Type} (x : Hashing α) (P : α → Prop) : Prop :=
  ∀ s a s', x s = .ok (a, s') → P a

theorem post_pure {α : Type} {P : α → Prop} {a : α} (h : P a) : Post (pure a : Hashing α) P := by
  intro s b s' hrun
  have : (pure a : Hashing α) s = .ok (a, s) := rfl
  rw [this] at hrun
  cases hrun
  exact h

theorem post_bind {α β : Type} {x : Hashing α} {f : α → Hashing β} {P : α → Prop} {Q : β → Prop}
    (hx : Post x P) (hf : ∀ a, P a → Post (f a) Q) : Post (x >>= f) Q := by
  intro s b s'' hrun
  cases hxs : x s with
  | error e =>
    have e1 : (x >>= f) s = .error e := by simp only [bind, StateT.bind, hxs]; rfl
    rw [e1] at hrun; cases hrun
  | ok r =>
    obtain ⟨a, s1⟩ := r
    have e1 : (x >>= f) s = f a s1 := by simp only [bind, StateT.bind, hxs]; rfl
    rw [e1] at hrun
    exact hf a (hx s a s1 hxs) s1 b s'' hrun

theorem post_bind_any {α β : Type} {x : Hashing α} {f : α → Hashing β} {Q : β → Prop}
    (hf : ∀ a, Post (f a) Q) : Post (x >>= f) Q :=
  post_bind (P := fun _ => True) (fun _ _ _ _ => trivial) (fun a _ => hf a)

theorem post_hashLogged (bytes : ByteArray) :
    Post (Encode.hashLogged bytes) (fun d => d.bytes.size = 32) := by
  intro s d s' hrun
  have : Encode.hashLogged bytes s = .ok (⟨Blake3.hash bytes⟩, s.push bytes) := rfl
  rw [this] at hrun
  injection hrun with h
  injection h with h1 _
  rw [← h1]
  exact Blake3.hash_size bytes

theorem post_foldlM {α β : Type} {f : β → α → Hashing β} {I : β → Prop}
    (hf : ∀ b a, I b → Post (f b a) I) :
    ∀ (l : List α) (init : β), I init → Post (l.foldlM f init) I
  | [], _, h => post_pure h
  | a :: l, init, h => post_bind (hf init a h) (fun b hb => post_foldlM hf l b hb)

theorem digestRecordIn_post (policy : HashPolicy) (bin tag : String)
    (writePayload : Encode.Builder → Encode.Builder) :
    Post (Encode.digestRecordIn policy bin tag writePayload) (fun d => d.bytes.size = 32) :=
  post_bind_any (fun _ => post_hashLogged _)

theorem refineAndDigest_post (policy : HashPolicy) (bin : String)
    (edges : Array Hash.SkeletonEdge) (initial : Array Digest) :
    Post (Hash.refineAndDigest policy bin edges initial) (fun r => r.1.bytes.size = 32) := by
  unfold Hash.refineAndDigest
  refine post_bind_any (fun colours => ?_)
  dsimp only
  refine post_bind (digestRecordIn_post _ _ _ _) (fun d hd => ?_)
  exact post_pure hd

theorem graphDigestsAndColours_post (policy : HashPolicy) (g : Graph) (v : View.IndexedGraph)
    (finalDigests : Array Hash.DimDigests) (dimensions : List Dimension) :
    Post (Hash.graphDigestsAndColours policy g v finalDigests dimensions)
      (fun r : Hash.DimDigests × List (Dimension × Array Digest) =>
        ∀ e ∈ r.1, e.2.bytes.size = 32) := by
  unfold Hash.graphDigestsAndColours
  refine post_foldlM (I := fun st : Hash.DimDigests × List (Dimension × Array Digest) =>
      ∀ e ∈ st.1, e.2.bytes.size = 32) ?_ dimensions ([], []) ?_
  · intro st dimension hst
    refine post_bind (P := fun r : Digest × Array Digest => r.1.bytes.size = 32)
      (refineAndDigest_post _ _ _ _) (fun r hr => ?_)
    obtain ⟨dig, fc⟩ := r
    refine post_pure ?_
    intro e he
    simp only [List.mem_append, List.mem_singleton] at he
    rcases he with he | he
    · exact hst e he
    · subst he
      exact hr
  · intro e he
    cases he

theorem digestGraphH_post (policy : HashPolicy) (graphKey : GraphKey) (g : Graph)
    (dimensions : List Dimension) :
    Post (Hash.digestGraphH policy graphKey g dimensions)
      (fun gh => ∀ e ∈ gh.graph, e.2.bytes.size = 32) := by
  unfold Hash.digestGraphH
  refine post_bind_any (fun _ => ?_)
  refine post_bind_any (fun _ => ?_)
  refine post_bind_any (fun _ => ?_)
  dsimp only
  refine post_bind_any (fun _ => ?_)
  refine post_bind_any (fun _ => ?_)
  refine post_bind (graphDigestsAndColours_post _ _ _ _ _) (fun r hr => ?_)
  refine post_bind_any (fun _ => ?_)
  refine post_bind_any (fun _ => ?_)
  exact post_pure hr

theorem result_ok {α : Type} {x : Hashing α} {a : α} (h : x.result = .ok a) :
    ∃ s, x #[] = .ok (a, s) := by
  unfold result at h
  cases hx : x.run #[] with
  | error e => rw [hx] at h; cases h
  | ok r =>
    obtain ⟨b, s⟩ := r
    rw [hx] at h
    have h2 : b = a := Except.ok.inj h
    subst h2
    exact ⟨s, hx⟩

theorem Post.of_result {α : Type} {x : Hashing α} {P : α → Prop} (hx : Post x P) {a : α}
    (h : x.result = .ok a) : P a := by
  obtain ⟨s, hs⟩ := result_ok h
  exact hx _ _ _ hs

end Hashing

namespace Laws

/-- A lookup that finds a digest finds an entry of the map. -/
theorem get_mem {m : Hash.DimDigests} {d : Dimension} {x : Digest}
    (h : m.get d = some x) : (d, x) ∈ m := by
  unfold Hash.DimDigests.get at h
  cases hf : m.find? (fun (k, _) => decide (k = d)) with
  | none => rw [hf] at h; cases h
  | some r =>
    rw [hf] at h
    have h2 : r.2 = x := Option.some.inj h
    have hmem := List.mem_of_find?_eq_some hf
    have hk := List.find?_some hf
    obtain ⟨k, y⟩ := r
    simp only [decide_eq_true_eq] at hk
    simp only at h2
    subst hk
    subst h2
    exact hmem

/-- Every digest in the per-dimension map of a successful `digestGraph` has 32 bytes. -/
theorem digestGraph_widths {policy : HashPolicy} {graphKey : GraphKey} {g : Graph}
    {dimensions : List Dimension} {gh : Hash.GraphHashes}
    (h : Hash.digestGraph policy graphKey g dimensions = .ok gh) :
    ∀ d x, gh.graph.get d = some x → x.bytes.size = 32 := by
  intro d x hget
  exact (Hashing.digestGraphH_post policy graphKey g dimensions).of_result h _ (get_mem hget)

/-- The fold that collects a facet's digests from the graph hashes: its result lists
the dimensions of the facet after those already collected, and every new entry is
what the graph hashes hold for its dimension. -/
theorem facetDigests_fold (gh : Hash.GraphHashes) :
    ∀ (ds : List Dimension) (acc r : List (Dimension × Digest)),
      List.foldlM (fun (digests : List (Dimension × Digest)) dimension =>
        match gh.graph.get dimension with
        | some d => Except.ok (digests ++ [(dimension, d)])
        | none => Except.error (strCat ["graph hashes are missing dimension ", dimension.asStr]))
        acc ds = Except.ok r →
      r.map (·.1) = acc.map (·.1) ++ ds ∧ ∀ e ∈ r, e ∈ acc ∨ gh.graph.get e.1 = some e.2
  | [], acc, r, h => by
    have h2 : acc = r := Except.ok.inj h
    subst h2
    exact ⟨(List.append_nil _).symm, fun e he => Or.inl he⟩
  | d :: ds, acc, r, h => by
    simp only [List.foldlM] at h
    cases hg : gh.graph.get d with
    | none => rw [hg] at h; simp only [bind, Except.bind] at h; cases h
    | some x =>
      rw [hg] at h
      simp only [bind, Except.bind] at h
      obtain ⟨h1, h2⟩ := facetDigests_fold gh ds _ r h
      refine ⟨?_, ?_⟩
      · rw [h1]
        simp
      · intro e he
        rcases h2 e he with h3 | h3
        · simp only [List.mem_append, List.mem_singleton] at h3
          rcases h3 with h4 | h4
          · exact Or.inl h4
          · subst h4
            exact Or.inr hg
        · exact Or.inr h3

/-- What the combined address at a facet is made of: the entries are the facet's
dimensions, in order, each with the digest the graph hashes hold for it. -/
theorem facetAddress_spec {gh : Hash.GraphHashes} {facet : Facet} {a : FacetAddress}
    (h : gh.facetAddress facet = .ok a) :
    ∃ ds : List (Dimension × Digest), a = { facet := facet, value := .combined ds } ∧
      ds.map (·.1) = facet.dimensions ∧ ∀ e ∈ ds, gh.graph.get e.1 = some e.2 := by
  unfold Hash.GraphHashes.facetAddress at h
  dsimp only at h
  split at h
  · split at h
    · simp only [bind, Except.bind] at h
      cases h
    · simp only [bind, Except.bind] at h
      split at h
      · cases h
      · rename_i r hf
        obtain ⟨h1, h2⟩ := facetDigests_fold gh _ _ _ hf
        unfold FacetAddress.new at h
        dsimp only at h
        split at h
        · have h3 : ({ facet := facet, value := .combined r } : FacetAddress) = a :=
            Except.ok.inj h
          subst h3
          refine ⟨r, rfl, ?_, ?_⟩
          · simpa using h1
          · intro e he
            rcases h2 e he with h4 | h4
            · cases h4
            · exact h4
        · cases h
  · simp only [bind, Except.bind] at h
    cases h

open Encode in
/-- The bytes of the (dimension, digest) entries of a combined address, in order. -/
def entriesBytes (ds : List (Dimension × Digest)) : List UInt8 :=
  ds.flatMap (fun e => strBytes e.1.asStr ++ e.2.bytes.data.toList)

open Encode in
theorem entries_fold_toList (ds : List (Dimension × Digest)) : ∀ b : ByteArray,
    (ds.foldl (fun b (dimension, digest) => pushDigest (pushStr b dimension.asStr) digest) b).data.toList
      = b.data.toList ++ entriesBytes ds := by
  induction ds with
  | nil => intro b; simp [entriesBytes]
  | cons e t ih =>
    intro b
    obtain ⟨d, x⟩ := e
    simp only [List.foldl_cons]
    rw [ih]
    simp [entriesBytes, pushDigest, pushStr_toList, List.append_assoc]

open Encode in
/-- The part of the bytes of a combined address that depends on the facet alone: the
header of the record and the facet id. -/
def addressPrefix (f : Facet) : List UInt8 :=
  strBytes magic ++ (leBytes 4 SCHEMA_VERSION.toNat ++
    (strBytes "riffcat.facet_address" ++ f.facetId.bytes.data.toList))

/-- The bytes of a combined address, as a list: a prefix that depends on the facet alone,
then for each dimension its name (length first) and its 32-byte digest. -/
theorem addressBytes_combined (facet : Facet) (ds : List (Dimension × Digest)) :
    (FacetAddress.addressBytes { facet := facet, value := .combined ds }).data.toList
      = addressPrefix facet ++ entriesBytes ds := by
  unfold FacetAddress.addressBytes
  dsimp only
  unfold Encode.metaBytes
  dsimp only
  rw [entries_fold_toList]
  simp only [Encode.pushU32, Encode.pushDigest, pushStr_toList, pushLe_toList, addressPrefix,
    ByteArray.data_append, Array.toList_append, List.append_assoc]
  have e : Encode.empty.data.toList = [] := rfl
  rw [e, List.nil_append]

/-- Entries with the same dimensions in the same order and 32-byte digests are read
back from their bytes in one way. No bound on the names is needed, because the names
are the same on both sides. -/
theorem entries_cancel :
    ∀ (ds₁ ds₂ : List (Dimension × Digest)),
      ds₁.map (·.1) = ds₂.map (·.1) →
      (∀ e ∈ ds₁, e.2.bytes.size = 32) → (∀ e ∈ ds₂, e.2.bytes.size = 32) →
      entriesBytes ds₁ = entriesBytes ds₂ → ds₁ = ds₂
  | [], [], _, _, _, _ => rfl
  | [], _ :: _, hm, _, _, _ => by simp at hm
  | _ :: _, [], hm, _, _, _ => by simp at hm
  | (d, x) :: t₁, (d', x') :: t₂, hm, w₁, w₂, h => by
    simp only [List.map_cons, List.cons.injEq] at hm
    obtain ⟨hd, ht⟩ := hm
    subst hd
    simp only [entriesBytes, List.flatMap_cons, List.append_assoc] at h
    have h2 := List.append_cancel_left h
    have hx : x.bytes.data.toList.length = x'.bytes.data.toList.length := by
      have a1 : x.bytes.size = 32 := w₁ (d, x) (List.mem_cons_self ..)
      have a2 : x'.bytes.size = 32 := w₂ (d, x') (List.mem_cons_self ..)
      have l1 : x.bytes.data.toList.length = x.bytes.size := by simp
      have l2 : x'.bytes.data.toList.length = x'.bytes.size := by simp
      omega
    obtain ⟨h3, h4⟩ := List.append_inj h2 hx
    have hxx : x = x' := digest_ext h3
    subst hxx
    have := entries_cancel t₁ t₂ ht (fun e he => w₁ e (List.mem_cons_of_mem _ he))
      (fun e he => w₂ e (List.mem_cons_of_mem _ he)) h4
    rw [this]

end Laws

end Riffcat
