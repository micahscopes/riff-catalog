/-
Small array helpers shared by the computational core.

Some `Array` operations in Lean core (`Array.map` among them) are implemented
with a `for` loop that depends on axioms, which the library audit forbids. The
replacements here are plain folds over `Array.foldl` and `Array.push`.
-/

namespace Riffcat

universe u v

/-- Map a function over an array, element by element, in order. -/
def amap {α : Type u} {β : Type v} (f : α → β) (xs : Array α) : Array β :=
  xs.foldl (fun acc x => acc.push (f x)) #[]

/-- Number of distinct byte arrays in a list. Quadratic; the lists are the colour
classes of a graph, which are small. -/
def countDistinct (xs : List ByteArray) : Nat :=
  (xs.foldl (fun seen x => if seen.contains x then seen else x :: seen) []).length

end Riffcat
