import Manifest.Rust.Integers

namespace Rust

/--
A Rust array, with its exact length retained in the
type.
-/
abbrev Array (α : Type u) (length : Nat) :=
  Subtype (λ elements : List α => elements.length = length)

/--
A Rust slice, whose length fits in a native-size
unsigned integer.
-/
abbrev Slice (α : Type u) :=
  Subtype (λ elements : List α => elements.length ≤ Usize.max)

/--
The finite sequence representation or operation
displayed below, used for stored bytes and ordered
values.
-/
abbrev BoundedBytes := Slice U8

end Rust
