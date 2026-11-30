import Manifest.Rust.Execution

namespace core.result

/--
The Rust result type. A returned `Err` is distinct from
an execution failure.
-/
inductive Result (T : Type u) (E : Type v) where
  | Ok : T → Result T E
  | Err : E → Result T E

end core.result

namespace core.convert

/--
The displayed value type or constructor used in the
program arguments and returned outcomes.
-/
structure From (Self : Type u) (T : Type v) where
  «from» : T → Rust.Execution Self

/--
The displayed value type or constructor used in the
program arguments and returned outcomes.
-/
structure Into (Self : Type u) (T : Type v) where
  into : Self → Rust.Execution T

/--
The Rust conversion trait, exposed through its
conversion method.
-/
axiom TryFrom (Self T Error : Type) : Type

/--
The displayed value type or constructor used in the
program arguments and returned outcomes.
-/
axiom TryFrom.try_from {Self T Error : Type} :
  TryFrom Self T Error → T → Rust.Execution (core.result.Result Self Error)

end core.convert
