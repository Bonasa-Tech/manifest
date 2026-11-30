import Std

namespace Rust

/--
Additional information accompanying an unsupported
operation.
-/
axiom ExecutionIssue : Type

/--
Failures that can occur while executing a function.
-/
inductive Failure where
  | assertionFailure
  | integerOverflow
  | divisionByZero
  | arrayOutOfBounds
  | maximumSizeExceeded
  | panic
  | undef
  | unsupportedOperation (context : ExecutionIssue)
  | unsupportedFloat

/--
A returned value, an execution failure, or divergence.
-/
inductive Execution (α : Type u) where
  | success (result : α)
  | failure (error : Failure)
  | divergent

/--
The default execution value is the panic outcome. This
supplies a value when a default is required; it does not
describe a successful call.
-/
instance : Inhabited (Execution α) := ⟨.failure .panic⟩

/--
Continue after success, preserving any earlier failure
or divergence.
-/
def Execution.bind (execution : Execution α) (continuation : α → Execution β) : Execution β :=
  match execution with
  | .success result => continuation result
  | .failure error => .failure error
  | .divergent => .divergent

/--
Successful termination with the stated property of the
returned value.
-/
def Execution.returnsSuccessfully {α : Type u}
    (execution : Execution α) (postcondition : α → Prop) : Prop :=
  match execution with
  | .success result => postcondition result
  | .failure _ => False
  | .divergent => False

end Rust
