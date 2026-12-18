/-
The one sort used by the digest code: insertion sort on lists.

`Riffcat.Laws.Sorting` proves that `isort` permutes its input, sorts it, and is
invariant under permutation of its input for a total, transitive, antisymmetric
comparator. `sortArray` runs the same function, so the executed sort and the
proved sort are one definition. The sort is stable.
-/

namespace Riffcat

universe u

/-- Insert `a` into `l` under comparator `le` (insertion sort step). -/
def ins {α : Type u} (le : α → α → Bool) (a : α) : List α → List α
  | [] => [a]
  | b :: l => if le a b then a :: b :: l else b :: ins le a l

/-- Insertion sort under comparator `le`. -/
def isort {α : Type u} (le : α → α → Bool) : List α → List α
  | [] => []
  | a :: l => ins le a (isort le l)

/-- Sort an array by a strict comparator `lt`. Elements for which neither
`lt a b` nor `lt b a` holds keep their input order. -/
def sortArray {α : Type u} (lt : α → α → Bool) (xs : Array α) : Array α :=
  (isort (fun a b => !lt b a) xs.toList).toArray

end Riffcat
