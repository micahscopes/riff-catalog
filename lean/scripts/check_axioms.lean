import Lean

/-!
# scripts/check_axioms.lean

Audits the compiled `Riffcat` environment directly from its `.olean` files.

Usage, from the package root after `lake build`:

    lake env lean --run scripts/check_axioms.lean [ROOT]

`ROOT` names the audited library root and defaults to `Riffcat`.

What is checked:

1. Discovery. Every `.olean` under `.lake/build/lib/lean` is a workspace
   module. Each must resolve through the Lean search path to that same file,
   and each must be rooted at the audited root (`Riffcat` by default).
2. Source coverage. Every `<ROOT>.lean` and `<ROOT>/**/*.lean` file
   has a discovered `.olean`, so a file the root module does not import is
   reported.
3. Import allow-list. The environment built from the discovered modules
   contains only modules of the audited root and modules rooted at `Init`, and every
   `Init` module is the toolchain's own file.
4. Declaration kinds. Every constant stored in an audited module (private
   names, names outside the root namespace and compiler-generated
   auxiliaries included) is rejected if it is an `axiom`, an `opaque` (which is
   how `partial def` is stored), `unsafe`, `partial`, `noncomputable`,
   `@[implemented_by]`, `@[extern]` or `@[csimp]`. Two compiler runtime helper
   forms are exempt from this step only: `f._unsafe_rec` next to a safe
   definition `f`, and `T.ctorIdx._impl` of an inductive type `T` (with the
   matching `@[implemented_by]` on `T.ctorIdx`).
5. Axiom ceilings, over the full transitive closure of every constant. A
   proposition, or a function whose result is `Prop`, may depend on `propext`
   and `Quot.sound` only. Every other constant, proofs embedded in it
   included, may depend on no axiom. `sorryAx`, `Lean.ofReduceBool`,
   `Lean.ofReduceNat`, `Lean.ofReduceString` and `Lean.trustCompiler` are
   rejected at both levels.
6. Loops. A constant stored in an audited module is rejected if its type or
   value directly references a constant in the `Lean.Loop` namespace, or the
   `ForIn` instance for `Lean.Loop`. A `while` or `repeat` loop that is not
   `partial` elaborates to `Lean.Loop.forIn`, whose inner loop is an opaque Init
   function that carries no axiom, so steps 4 and 5 do not see it. Reported
   under the tag `[LOOP]`.

Each failure is printed to standard error as a `FAIL:` line. The exit code is
0 when nothing failed and 1 otherwise.
-/

open Lean

namespace CheckAxioms

/-- Root of the audited library when no argument is given. -/
def defaultRoot : Name := `Riffcat

/-- The `ForIn` instance for `Lean.Loop` in v4.36.0 Init. Its name is not in the
`Lean.Loop` namespace. -/
def loopForInInstance : Name := `Lean.instForInLoopUnitOfMonad

/-- A constant that a `while` or `repeat` loop elaborates to: anything in the
`Lean.Loop` namespace (the type, `Lean.Loop.mk`, `Lean.Loop.forIn`) or the
`ForIn` instance for it. -/
def isLoopConstant (n : Name) : Bool :=
  (`Lean.Loop).isPrefixOf n || n == loopForInInstance

/-- Where Lake puts the compiled workspace modules. -/
def buildDir : System.FilePath := ".lake/build/lib/lean"

/-- Axioms a proposition or a predicate may depend on. -/
def propCeiling : List Name := [``propext, ``Quot.sound]

/-- Axioms that are never acceptable, at either level. -/
def forbiddenAxioms : List Name :=
  [``sorryAx, `Lean.ofReduceBool, `Lean.ofReduceNat, `Lean.ofReduceString,
   `Lean.trustCompiler]

/-- A proposition, or a function type whose result is `Prop`. -/
def isPropOrPredicate (e : Expr) : MetaM Bool :=
  Meta.withTransparency .all do
    if ← Meta.isProp e then
      return true
    Meta.forallTelescopeReducing e fun _ body => do
      match ← Meta.whnf body with
      | .sort .zero => pure true
      | _ => pure false

/-- Module names of all files with extension `ext` below `dir`, whose names are
`modPref` followed by the path. -/
partial def collectDirModules (ext : String) (dir : System.FilePath) (modPref : Name) :
    IO (Array Name) := do
  if !(← dir.pathExists) then
    return #[]
  let mut out : Array Name := #[]
  for entry in (← dir.readDir) do
    let fn := entry.fileName
    let p := entry.path
    if ext == "olean" && (fn.endsWith ".olean.private" || fn.endsWith ".olean.server") then
      throw <| IO.userError s!"unsupported multipart workspace artifact: {p}"
    if ← p.isDir then
      out := out ++ (← collectDirModules ext p (.str modPref fn))
    else if p.extension == some ext then
      if let some stem := p.fileStem then
        out := out.push (.str modPref stem)
  return out

def sortNames (xs : Array Name) : Array Name :=
  xs.qsort fun a b => a.toString < b.toString

/-- Runtime helper names that the compiler adds next to user declarations:
`f._unsafe_rec` (the partial copy of a recursive definition `f` that the code
generator runs) and `T.ctorIdx._impl` (the unsafe implementation of the
constructor index of an inductive type `T`). -/
def isRuntimeHelper (env : Environment) (n : Name) : Bool :=
  match Compiler.isUnsafeRecName? n with
  | some f =>
    -- Only next to an ordinary, safe definition `f`. A helper-shaped name whose
    -- base is missing, opaque, partial or unsafe gets the full kind checks.
    match env.find? f with
    | some (.defnInfo v) => v.safety == .safe
    | _ => false
  | none =>
    match n with
    | .str (.str ind "ctorIdx") "_impl" =>
      match env.find? ind with
      | some (.inductInfo _) => true
      | _ => false
    | _ => false

/-- `T.ctorIdx` of an inductive type `T`, which the compiler marks
`@[implemented_by T.ctorIdx._impl]`. Only that exact pairing is exempt from the
`implemented_by` check. -/
def isCtorIdxPairing (env : Environment) (n impl : Name) : Bool :=
  match n with
  | .str ind "ctorIdx" =>
    impl == .str n "_impl" && (match env.find? ind with | some (.inductInfo _) => true | _ => false)
  | _ => false

/-- All modules reachable from `todo` through direct imports, `todo` included. -/
partial def reachable (data : Std.HashMap Name ModuleData) : List Name -> NameSet -> NameSet
  | [], seen => seen
  | m :: rest, seen =>
    if seen.contains m then reachable data rest seen
    else
      let deps := ((data[m]?.map (·.imports)).getD #[]).toList.map (·.module)
      reachable data (deps ++ rest) (seen.insert m)

/-- Step 1: workspace modules from the build directory. Returns the modules
and the failures found while discovering them. -/
def discover (libRoot : Name) : IO (Array Name × Array String) := do
  let files := sortNames (← collectDirModules "olean" buildDir .anonymous)
  if files.isEmpty then
    throw <| IO.userError s!"no workspace .oleans found under {buildDir}, run lake build"
  let mut failures : Array String := #[]
  let mut built : Array Name := #[]
  for m in files do
    if m.getRoot != libRoot then
      failures := failures.push s!"[WORKSPACE] unaudited workspace artifact `{m}` (root `{m.getRoot}`)"
      continue
    let expected := modToFilePath buildDir m "olean"
    try
      if (← realPathNormalized (← findOLean m)) != (← realPathNormalized expected) then
        failures := failures.push s!"[WORKSPACE] module `{m}` is shadowed on the Lean search path"
        continue
    catch e =>
      failures := failures.push s!"[WORKSPACE] module `{m}` does not resolve on the Lean search path: {e}"
      continue
    built := built.push m
  return (built, failures)

/-- Step 2: every source file has a discovered `.olean`. -/
def checkSources (libRoot : Name) (built : Array Name) : IO (Array String) := do
  let mut sources ← collectDirModules "lean" (System.FilePath.mk libRoot.toString) libRoot
  if ← (System.FilePath.mk s!"{libRoot}.lean").pathExists then
    sources := sources.push libRoot
  let mut failures : Array String := #[]
  for m in sortNames sources do
    unless built.contains m do
      failures := failures.push
        s!"[SOURCE] `{m}` has a source file but no compiled module (is it imported by `{libRoot}`?)"
  return failures

/-- The `Init` module `m` is the toolchain's own file. -/
def checkInit (lib : System.FilePath) (m : Name) : IO (Option String) := do
  try
    let found ← realPathNormalized (← findOLean m)
    let expected ← realPathNormalized (modToFilePath lib m "olean")
    if found != expected then
      return some s!"[IMPORT] `{m}` does not resolve inside the toolchain library {lib}"
    return none
  catch e =>
    return some s!"[IMPORT] `{m}` cannot be resolved in the toolchain library: {e}"

/-- Step 4 and 5 for one constant. Returns the failures and whether the constant
was classified as a proposition-level one. -/
def checkConstant (env : Environment) (csimpThms : SSet Name) (modName : Name)
    (ci : ConstantInfo) : MetaM (Array String × Bool) := do
  let n := ci.name
  let mut failures : Array String := #[]
  unless isRuntimeHelper env n do
    if let .axiomInfo _ := ci then
      failures := failures.push s!"[AXIOM DECL] {modName}: {n}"
    if let .opaqueInfo _ := ci then
      failures := failures.push s!"[OPAQUE] {modName}: {n} (opaque or partial definition)"
    if ci.isUnsafe then
      failures := failures.push s!"[UNSAFE] {modName}: {n}"
    if ci.isPartial then
      failures := failures.push s!"[PARTIAL] {modName}: {n}"
    if isNoncomputable env n then
      failures := failures.push s!"[NONCOMPUTABLE] {modName}: {n}"
    if let some impl := Compiler.getImplementedBy? env n then
      unless isCtorIdxPairing env n impl do
        failures := failures.push s!"[IMPLEMENTED_BY] {modName}: {n} -> {impl}"
    if isExtern env n then
      failures := failures.push s!"[EXTERN] {modName}: {n}"
    if csimpThms.contains n then
      failures := failures.push s!"[CSIMP] {modName}: {n}"
  -- Step 6: a loop in the type or value.
  let loopRefs := sortNames (ci.getUsedConstantsAsSet.toList.toArray.filter isLoopConstant)
  unless loopRefs.isEmpty do
    failures := failures.push
      s!"[LOOP] {modName}: {n} references {", ".intercalate (loopRefs.toList.map toString)}"
  let propLike ← isPropOrPredicate ci.type
  let axs := sortNames (← collectAxioms n)
  for ax in axs do
    if forbiddenAxioms.contains ax then
      failures := failures.push s!"[FORBIDDEN AXIOM] {modName}: {n} uses {ax}"
    else if propLike then
      unless propCeiling.contains ax do
        failures := failures.push s!"[PROP AXIOM] {modName}: {n} uses {ax}"
    else
      failures := failures.push s!"[DATA AXIOM] {modName}: {n} uses {ax}"
  return (failures, propLike)

unsafe def audit (libRoot : Name) : IO UInt32 := do
  enableInitializersExecution
  let sysroot ← findSysroot
  initSearchPath sysroot
  let lib ← getLibDir sysroot
  let (built, discoveryFailures) ← discover libRoot
  let mut failures := discoveryFailures
  failures := failures ++ (← checkSources libRoot built)
  let env ← importModules (built.map fun m => { module := m }) {} 0 (loadExts := true)
  -- Import allow-list.
  let mut moduleData : Std.HashMap Name ModuleData := {}
  for m in env.header.moduleNames, data in env.header.moduleData do
    moduleData := moduleData.insert m data
  let mut outside : Array Name := #[]
  for m in env.header.moduleNames do
    if built.contains m then
      continue
    if m.getRoot == `Init then
      if let some f ← checkInit lib m then
        failures := failures.push f
    else
      outside := outside.push m
  let mut reported : NameSet := {}
  for m in built do
    for imp in (moduleData[m]?.map (·.imports)).getD #[] do
      if outside.contains imp.module then
        failures := failures.push
          s!"[IMPORT] `{m}` imports `{imp.module}` (root `{imp.module.getRoot}`), outside `{libRoot}` and `Init`"
        reported := reported.insert imp.module
  let covered := reachable moduleData reported.toList {}
  for m in outside do
    unless covered.contains m do
      failures := failures.push
        s!"[IMPORT] `{m}` (root `{m.getRoot}`) is in the environment, outside `{libRoot}` and `Init`"
  -- Declaration kinds and axiom ceilings.
  let csimpThms := (Compiler.CSimp.ext.getState env).thmNames
  let mut total : Nat := 0
  let mut props : Nat := 0
  let ctx : Core.Context := { fileName := "scripts/check_axioms.lean", fileMap := default }
  let run : MetaM (Array String × Nat × Nat) := do
    let mut fs : Array String := #[]
    let mut n : Nat := 0
    let mut p : Nat := 0
    for m in built do
      let some data := moduleData[m]? | continue
      for ci in data.constants do
        let (f, propLike) ← checkConstant env csimpThms m ci
        fs := fs ++ f
        n := n + 1
        if propLike then p := p + 1
    return (fs, n, p)
  let ((fs, n, p), _) ← Core.CoreM.toIO (Meta.MetaM.run' run) ctx { env }
  failures := failures ++ fs
  total := n
  props := p
  if !failures.isEmpty then
    for f in failures do
      IO.eprintln s!"FAIL: {f}"
    IO.eprintln s!"check_axioms: FAILED ({failures.size} failures; {built.size} modules, {total} declarations)"
    return 1
  IO.println s!"check_axioms: PASS ({built.size} modules, {total} declarations: {props} proposition-level within propext + Quot.sound, {total - props} data-level with no axioms; imports within Init; no axiom/opaque/partial/unsafe/noncomputable/implemented_by/extern/csimp/loop)"
  return 0

end CheckAxioms

unsafe def main (args : List String) : IO UInt32 := do
  let root ← match args with
    | [] => pure CheckAxioms.defaultRoot
    | [r] => pure r.toName
    | _ =>
      IO.eprintln "Usage: lake env lean --run scripts/check_axioms.lean [ROOT]"
      return 1
  try
    CheckAxioms.audit root
  catch e =>
    IO.eprintln s!"FAIL: {e}"
    IO.eprintln "check_axioms: FAILED (audit could not complete)"
    return 1
