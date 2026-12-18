/-
Iterative Tarjan SCC, mirroring `crates/riff-catalog-core/src/hash/scc.rs`.

Components are emitted in reverse topological order of the condensation (every
component a node can reach is emitted before the node's own), with members
sorted by node id. Emission order and indices are never hashed; they only order
computation and reporting (invariant I5), but the order is load-bearing for the
WL fold (successors emitted first), so we reproduce the iterative algorithm
faithfully rather than substituting a different SCC routine.
-/

import Riffcat.Core
import Riffcat.Sort

namespace Riffcat
namespace Hash

/-- Internal mutable state of the iterative Tarjan walk. -/
private structure TarjanState where
  index : Array Nat        -- UNDEF marker = "undef" via the `defined` array
  defined : Array Bool
  lowlink : Array Nat
  onStack : Array Bool
  stack : Array Nat
  nextIndex : Nat
  components : Array (Array Nat)

/-- Sort a component's members ascending (Rust `sort_unstable` on u32 ids). -/
private def sortAsc (xs : Array Nat) : Array Nat := sortArray (· < ·) xs

/-- Pop stack members into `acc` until `node` has been popped, clearing their
`onStack` flags. One member per unit of fuel; the caller passes the stack size,
which bounds the number of pops. An empty stack ends the loop. -/
private def popComponent : Nat → Nat → TarjanState → Array Nat → TarjanState × Array Nat
  | 0, _, st, acc => (st, acc)
  | fuel + 1, node, st, acc =>
    match st.stack.back? with
    | none => (st, acc)
    | some member =>
      let st' := { st with stack := st.stack.pop
                           onStack := st.onStack.set! member false }
      let acc' := acc.push member
      if member == node then (st', acc') else popComponent fuel node st' acc'

/-- One step of the frame loop per unit of fuel. `frames` is the explicit stack
of `(node, nextSuccessorPosition)`; an empty `frames` ends the walk. Each step
either advances one successor position of the top frame or pops a frame, so
`n + totalEdges + 1` fuel per root suffices. -/
private def walk (succ : Array (Array UInt32)) :
    Nat → Array (Nat × Nat) → TarjanState → TarjanState
  | 0, _, st => st
  | fuel + 1, frames, st =>
    if frames.size == 0 then st else
    let top := frames[frames.size - 1]!
    let node := top.1
    let pos := top.2
    let st : TarjanState :=
      if pos == 0 then
        { st with
          index := st.index.set! node st.nextIndex
          defined := st.defined.set! node true
          lowlink := st.lowlink.set! node st.nextIndex
          nextIndex := st.nextIndex + 1
          stack := st.stack.push node
          onStack := st.onStack.set! node true }
      else st
    if pos < succ[node]!.size then
      let next := (succ[node]![pos]!).toNat
      let frames := frames.set! (frames.size - 1) (node, pos + 1)
      if !st.defined[next]! then
        walk succ fuel (frames.push (next, 0)) st
      else if st.onStack[next]! then
        let m := min st.lowlink[node]! st.index[next]!
        walk succ fuel frames { st with lowlink := st.lowlink.set! node m }
      else
        walk succ fuel frames st
    else
      let st : TarjanState :=
        if st.lowlink[node]! == st.index[node]! then
          let popped := popComponent st.stack.size node st #[]
          { popped.1 with components := popped.1.components.push (sortAsc popped.2) }
        else st
      let frames := frames.pop
      if frames.size == 0 then
        walk succ fuel frames st
      else
        let parent := (frames[frames.size - 1]!).1
        let m := min st.lowlink[parent]! st.lowlink[node]!
        walk succ fuel frames { st with lowlink := st.lowlink.set! parent m }

/-- The Tarjan walk in `Nat` id space (cleaner for array indexing). -/
def stronglyConnectedComponentsNat (succ : Array (Array UInt32)) : Array (Array Nat) :=
  let n := succ.size
  let totalEdges := succ.foldl (fun acc s => acc + s.size) 0
  let st : TarjanState := {
    index := Array.replicate n 0
    defined := Array.replicate n false
    lowlink := Array.replicate n 0
    onStack := Array.replicate n false
    stack := #[]
    nextIndex := 0
    components := #[]
  }
  let final := (List.range n).foldl (fun st root =>
    if st.defined[root]! then st
    else walk succ (n + totalEdges + 1) #[(root, 0)] st) st
  final.components

/-- Strongly connected components over the successor lists, in id space.
Components are returned with `UInt32` member ids (the id space the WL/edge
layer uses), in Tarjan emission order, members sorted ascending. -/
def stronglyConnectedComponents (succ : Array (Array UInt32)) : Array (Array UInt32) :=
  amap (fun c => amap UInt32.ofNat c) (stronglyConnectedComponentsNat succ)

end Hash
end Riffcat
