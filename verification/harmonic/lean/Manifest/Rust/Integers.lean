import Std


namespace Rust

/--
The integer representation or bound displayed below. Bit
widths connect program values to unbounded arithmetic.
-/
inductive UnsignedKind where
  | Usize | U8 | U16 | U32 | U64 | U128

/--
The integer representation or bound displayed below. Bit
widths connect program values to unbounded arithmetic.
-/
inductive SignedKind where
  | Isize | I8 | I16 | I32 | I64 | I128

/--
Bit width of the selected machine integer kind.
Fixed-width values retain the displayed width.
-/
def UnsignedKind.numBits : UnsignedKind → Nat
  | .Usize => System.Platform.numBits
  | .U8 => 8
  | .U16 => 16
  | .U32 => 32
  | .U64 => 64
  | .U128 => 128

/--
Bit width of the selected machine integer kind.
Fixed-width values retain the displayed width.
-/
def SignedKind.numBits : SignedKind → Nat
  | .Isize => System.Platform.numBits
  | .I8 => 8
  | .I16 => 16
  | .I32 => 32
  | .I64 => 64
  | .I128 => 128

/--
The integer representation or bound displayed below. Bit
widths connect program values to unbounded arithmetic.
-/
structure Unsigned (kind : UnsignedKind) where
  bv : BitVec kind.numBits
  deriving DecidableEq

/--
The integer representation or bound displayed below. Bit
widths connect program values to unbounded arithmetic.
-/
structure Signed (kind : SignedKind) where
  bv : BitVec kind.numBits
  deriving DecidableEq

/--
A machine integer of the width and signedness displayed
below, used for program quantities.
-/
abbrev U8 := Unsigned .U8
/--
A machine integer of the width and signedness displayed
below, used for program quantities.
-/
abbrev U16 := Unsigned .U16
/--
A machine integer of the width and signedness displayed
below, used for program quantities.
-/
abbrev U32 := Unsigned .U32
/--
A machine integer of the width and signedness displayed
below, used for program quantities.
-/
abbrev U64 := Unsigned .U64
/--
A machine integer of the width and signedness displayed
below, used for program quantities.
-/
abbrev U128 := Unsigned .U128
/--
A machine integer of the width and signedness displayed
below, used for program quantities.
-/
abbrev Usize := Unsigned .Usize
/--
A machine integer of the width and signedness displayed
below, used for program quantities.
-/
abbrev I8 := Signed .I8
/--
A machine integer of the width and signedness displayed
below, used for program quantities.
-/
abbrev I16 := Signed .I16
/--
A machine integer of the width and signedness displayed
below, used for program quantities.
-/
abbrev I32 := Signed .I32
/--
A machine integer of the width and signedness displayed
below, used for program quantities.
-/
abbrev I64 := Signed .I64
/--
A machine integer of the width and signedness displayed
below, used for program quantities.
-/
abbrev I128 := Signed .I128
/--
A machine integer of the width and signedness displayed
below, used for program quantities.
-/
abbrev Isize := Signed .Isize

/--
Read an unsigned machine integer as an unbounded natural
number.
-/
def Unsigned.toNat {kind} (word : Unsigned kind) : Nat := word.bv.toNat

/--
Read the signed word as an unbounded integer, retaining
its sign and bit width.
-/
def Signed.toInt {kind} (word : Signed kind) : Int := word.bv.toInt

/--
Read the bounded word as an unbounded number for the
arithmetic conditions of the report.
-/
abbrev Unsigned.toU8Nat (word : U8) := word.toNat
/--
Read the bounded word as an unbounded number for the
arithmetic conditions of the report.
-/
abbrev Unsigned.toU16Nat (word : U16) := word.toNat
/--
Read the bounded word as an unbounded number for the
arithmetic conditions of the report.
-/
abbrev Unsigned.toU32Nat (word : U32) := word.toNat
/--
Read the bounded word as an unbounded number for the
arithmetic conditions of the report.
-/
abbrev Unsigned.toU64Nat (word : U64) := word.toNat
/--
Read the bounded word as an unbounded number for the
arithmetic conditions of the report.
-/
abbrev Unsigned.toU128Nat (word : U128) := word.toNat
/--
Read the bounded word as an unbounded number for the
arithmetic conditions of the report.
-/
abbrev Unsigned.toUsizeNat (word : Usize) := word.toNat

/--
The integer representation or bound displayed below. Bit
widths connect program values to unbounded arithmetic.
-/
def Usize.max : Nat := 2^System.Platform.numBits - 1

/--
Interpret the displayed integer literal or provide the
stated default value without changing its width.
-/
instance {kind} : Inhabited (Unsigned kind) := ⟨⟨0⟩⟩
/--
Interpret the displayed integer literal or provide the
stated default value without changing its width.
-/
instance {kind} : Inhabited (Signed kind) := ⟨⟨0⟩⟩

/--
Interpret the displayed integer literal or provide the
stated default value without changing its width.
-/
instance {kind} {n : Nat} : OfNat (Unsigned kind) n :=
  ⟨⟨BitVec.ofNat kind.numBits n⟩⟩

/--
Interpret the displayed integer literal or provide the
stated default value without changing its width.
-/
instance {kind} {n : Nat} : OfNat (Signed kind) n :=
  ⟨⟨BitVec.ofNat kind.numBits n⟩⟩

end Rust
