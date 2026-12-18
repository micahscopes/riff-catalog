import Lake
open Lake DSL

/-!
The lockstep check executable, kept apart from the audited library `Riffcat` in
the parent directory. Run `lake exe check` from this directory.
-/

package «riffcat-check» where
  leanOptions := #[
    ⟨`autoImplicit, false⟩
  ]

require riffcat from ".."

/-- Reads `lean/golden/vectors.json` and `lean/golden/claims-vectors.json`
(as `../golden/...` from this directory), recomputes every digest, and diffs
against the Rust-produced expectations. Run with `lake exe check`. -/
@[default_target]
lean_exe «check» where
  root := `Main
