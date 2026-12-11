use crate::program::ManifestError;
use borsh::{BorshDeserialize as Deserialize, BorshSerialize as Serialize};
use bytemuck::{Pod, Zeroable};
use hypertree::trace;
use pinocchio::error::ProgramError;
use shank::ShankAccount;
use static_assertions::const_assert;
#[cfg(feature = "certora")]
use std::ops::Div;
use std::{
    cmp::Ordering,
    fmt::Display,
    ops::{Add, AddAssign, Sub, SubAssign},
    u128, u32, u64,
};

/// New and as_u64 for creating and switching to u64 when needing to use base or
/// quote
pub trait WrapperU64 {
    fn new(value: u64) -> Self;
    fn as_u64(&self) -> u64;
}

macro_rules! checked_math {
    ($type_name:ident) => {
        impl $type_name {
            #[inline(always)]
            pub fn checked_add(self, other: Self) -> Result<$type_name, ManifestError> {
                let result_or: Option<u64> = self.inner.checked_add(other.inner);
                if result_or.is_none() {
                    Err(ManifestError::Overflow)
                } else {
                    Ok($type_name::new(result_or.unwrap()))
                }
            }

            #[inline(always)]
            pub fn checked_sub(self, other: Self) -> Result<$type_name, ManifestError> {
                let result_or: Option<u64> = self.inner.checked_sub(other.inner);
                if result_or.is_none() {
                    Err(ManifestError::Overflow)
                } else {
                    Ok($type_name::new(result_or.unwrap()))
                }
            }
        }
    };
}

macro_rules! overflow_math {
    ($type_name:ident) => {
        impl $type_name {
            #[inline(always)]
            pub fn overflowing_add(self, other: Self) -> ($type_name, bool) {
                let (sum, overflow) = self.inner.overflowing_add(other.inner);
                ($type_name::new(sum), overflow)
            }

            #[inline(always)]
            pub fn saturating_add(self, other: Self) -> $type_name {
                let sum = self.inner.saturating_add(other.inner);
                $type_name::new(sum)
            }

            #[inline(always)]
            pub fn saturating_sub(self, other: Self) -> $type_name {
                let difference = self.inner.saturating_sub(other.inner);
                $type_name::new(difference)
            }

            #[inline(always)]
            pub fn wrapping_add(self, other: Self) -> $type_name {
                let sum = self.inner.wrapping_add(other.inner);
                $type_name::new(sum)
            }

            #[inline(always)]
            pub fn wrapping_sub(self, other: Self) -> $type_name {
                let difference = self.inner.wrapping_sub(other.inner);
                $type_name::new(difference)
            }
        }
    };
}

macro_rules! basic_math {
    ($type_name:ident) => {
        impl Add for $type_name {
            type Output = Self;

            #[inline(always)]
            fn add(self, other: Self) -> Self {
                $type_name::new(self.inner + other.inner)
            }
        }

        impl AddAssign for $type_name {
            #[inline(always)]
            fn add_assign(&mut self, other: Self) {
                *self = *self + other;
            }
        }

        impl Sub for $type_name {
            type Output = Self;

            #[inline(always)]
            fn sub(self, other: Self) -> Self {
                $type_name::new(self.inner - other.inner)
            }
        }

        impl SubAssign for $type_name {
            #[inline(always)]
            fn sub_assign(&mut self, other: Self) {
                *self = *self - other;
            }
        }

        impl Default for $type_name {
            #[inline(always)]
            fn default() -> Self {
                Self::ZERO
            }
        }

        impl Display for $type_name {
            #[inline(always)]
            fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                self.inner.fmt(f)
            }
        }

        impl PartialEq for $type_name {
            #[inline(always)]
            fn eq(&self, other: &Self) -> bool {
                self.inner == other.inner
            }
        }

        impl Eq for $type_name {}
    };
}

macro_rules! basic_u64 {
    ($type_name:ident) => {
        impl WrapperU64 for $type_name {
            #[inline(always)]
            fn new(value: u64) -> Self {
                $type_name { inner: value }
            }

            #[inline(always)]
            fn as_u64(&self) -> u64 {
                self.inner
            }
        }

        impl $type_name {
            pub const ZERO: Self = $type_name { inner: 0 };
            pub const ONE: Self = $type_name { inner: 1 };

            #[inline(always)]
            pub fn min(self, other: Self) -> Self {
                if self.inner <= other.inner {
                    self
                } else {
                    other
                }
            }
        }

        impl From<$type_name> for u64 {
            #[inline(always)]
            fn from(x: $type_name) -> u64 {
                x.inner
            }
        }

        // Below should only be used in tests.
        impl PartialEq<u64> for $type_name {
            #[inline(always)]
            fn eq(&self, other: &u64) -> bool {
                self.inner == *other
            }
        }

        impl PartialEq<$type_name> for u64 {
            #[inline(always)]
            fn eq(&self, other: &$type_name) -> bool {
                *self == other.inner
            }
        }

        basic_math!($type_name);
        checked_math!($type_name);
        overflow_math!($type_name);
    };
}

#[derive(
    Debug, Clone, Copy, PartialOrd, Ord, Zeroable, Pod, Deserialize, Serialize, ShankAccount,
)]
#[repr(transparent)]
pub struct QuoteAtoms {
    inner: u64,
}
basic_u64!(QuoteAtoms);

#[derive(
    Debug, Clone, Copy, PartialOrd, Ord, Zeroable, Pod, Deserialize, Serialize, ShankAccount,
)]
#[repr(transparent)]
pub struct BaseAtoms {
    inner: u64,
}
basic_u64!(BaseAtoms);

#[derive(
    Debug, Clone, Copy, PartialOrd, Ord, Zeroable, Pod, Deserialize, Serialize, ShankAccount,
)]
#[repr(transparent)]
pub struct GlobalAtoms {
    inner: u64,
}
basic_u64!(GlobalAtoms);

// Manifest pricing
#[derive(Clone, Copy, Default, Zeroable, Pod, Deserialize, Serialize, ShankAccount)]
#[repr(C)]
pub struct QuoteAtomsPerBaseAtom {
    pub(crate) inner: [u64; 2],
}

// These conversions are necessary, bc. the compiler forces 16 byte alignment
// on the u128 type, which is not necessary given that the target architecture
// has no native support for u128 math and requires us only to be 8 byte
// aligned.
#[cfg(not(feature = "certora"))]
/// The little endian split of a u128 into its low and high words.
///
/// Done with shifts rather than by reinterpreting the bytes. A `u128` may
/// need 16 byte alignment while `[u64; 2]` guarantees only 8, so the pointer
/// version had to go through an unaligned read, and that made the compiler
/// round the value through the stack instead of keeping it in the register
/// pair it already occupies. These conversions sit under every price
/// comparison and every piece of price arithmetic, so that round trip was
/// paid at every level of every orderbook tree descent.
const fn u128_to_u64_slice(a: u128) -> [u64; 2] {
    [a as u64, (a >> 64) as u64]
}
pub(crate) const fn u64_slice_to_u128(a: [u64; 2]) -> u128 {
    ((a[1] as u128) << 64) | (a[0] as u128)
}

#[cfg(all(not(feature = "certora"), test))]
const ATOM_LIMIT: u128 = u64::MAX as u128;
const D18: u128 = 10u128.pow(18);
/// Exact `x / 10^18`. The common u64 quotient uses normalized long division
/// with native 64-bit operations. sBPF v3 lacks v2's high-multiply opcode,
/// which made the previous 256-bit reciprocal product expensive. Keeping the
/// remainder also makes ceiling division cheap without multiplying back.
#[cfg(all(not(feature = "certora"), test))]
#[inline(always)]
fn div_d18(x: u128) -> u128 {
    div_rem_d18(x).0
}

/// Formal verification keeps the plain division.
///
/// The Certora state-machine rules use the reduced price model in
/// `quantities_certora.rs`, not the deployed full-width arithmetic.
/// `div_d18_test` checks the optimized production arithmetic against Rust's
/// full-width operations on boundaries, bit patterns, random inputs, and
/// complete price conversions, including overflow and rounding.
#[cfg(feature = "certora")]
#[allow(dead_code)]
#[inline(always)]
fn div_d18(x: u128) -> u128 {
    x / D18
}

/// `ceil(x / 10^18)`.
#[cfg(any(feature = "certora", test))]
#[cfg_attr(feature = "certora", allow(dead_code))]
#[inline(always)]
fn div_ceil_d18(x: u128) -> u128 {
    #[cfg(not(feature = "certora"))]
    {
        let (quotient, remainder) = div_rem_d18(x);
        quotient + u128::from(remainder != 0)
    }
    #[cfg(feature = "certora")]
    {
        let quotient: u128 = div_d18(x);
        // quotient * 10^18 <= x, so this cannot overflow.
        quotient + ((x != quotient * D18) as u128)
    }
}

/// Count leading zeros of a nonzero `u64` with 6 branch steps instead of
/// LLVM's ~35-instruction bit-smear + popcnt lowering on sBPF v3.
#[cfg(not(feature = "certora"))]
#[inline(always)]
fn leading_zeros_nonzero(mut x: u64) -> u32 {
    debug_assert_ne!(x, 0);
    let mut n = 0u32;
    if (x >> 32) == 0 {
        n = n.wrapping_add(32);
        x <<= 32;
    }
    if (x >> 48) == 0 {
        n = n.wrapping_add(16);
        x <<= 16;
    }
    if (x >> 56) == 0 {
        n = n.wrapping_add(8);
        x <<= 8;
    }
    if (x >> 60) == 0 {
        n = n.wrapping_add(4);
        x <<= 4;
    }
    if (x >> 62) == 0 {
        n = n.wrapping_add(2);
        x <<= 2;
    }
    if (x >> 63) == 0 {
        n = n.wrapping_add(1);
    }
    n
}

/// Divide a 128-bit value `(u_hi << 64) | u_lo` by a normalized 64-bit
/// divisor `v >= 2^63`, requiring `u_hi < v`. Uses two base-2^32 Knuth digits
/// with native 64-bit operations.
#[cfg(not(feature = "certora"))]
#[inline(always)]
fn div_rem_2by1_normalized(u_hi: u64, u_lo: u64, v: u64) -> (u64, u64) {
    const BASE: u64 = 1 << 32;
    const MASK: u64 = BASE - 1;
    let v_hi = v >> 32;
    let v_lo = v & MASK;

    #[inline(always)]
    fn digit(top: u64, next: u64, v_hi: u64, v_lo: u64) -> u64 {
        // v_hi >= 2^31 and top < v, so q <= 2^32 + 1 and q * v_hi <= top.
        let mut q = top / v_hi;
        let mut r = top.wrapping_sub(q.wrapping_mul(v_hi));
        if q >= BASE {
            let diff = q.wrapping_sub(BASE - 1);
            q = BASE - 1;
            r = r.wrapping_add(diff.wrapping_mul(v_hi));
        }
        // q <= 2^32 - 1 and v_lo <= 2^32 - 1, so q * v_lo fits u64.
        // The loop runs at most twice because v_hi >= 2^31.
        while r < BASE && q.wrapping_mul(v_lo) > ((r << 32) | next) {
            q = q.wrapping_sub(1);
            r = r.wrapping_add(v_hi);
        }
        q
    }

    let next = u_lo >> 32;
    let last = u_lo & MASK;
    let q1 = digit(u_hi, next, v_hi, v_lo);
    let mid = (u_hi << 32)
        .wrapping_add(next)
        .wrapping_sub(q1.wrapping_mul(v));
    let q0 = digit(mid, last, v_hi, v_lo);
    let rem = (mid << 32)
        .wrapping_add(last)
        .wrapping_sub(q0.wrapping_mul(v));
    ((q1 << 32) | q0, rem)
}

/// Checked 64x64 product without widening to `u128` (which emits a `__multi3`
/// call on sBPF v3).
#[cfg(not(feature = "certora"))]
#[inline(always)]
fn checked_mul_u64(a: u64, b: u64) -> Option<u64> {
    let a1 = a >> 32;
    let b1 = b >> 32;
    if (a1 | b1) == 0 {
        return Some(a.wrapping_mul(b));
    }
    if a1 != 0 && b1 != 0 {
        return None;
    }
    let a0 = a & u32::MAX as u64;
    let b0 = b & u32::MAX as u64;
    let cross = a1.wrapping_mul(b0).wrapping_add(a0.wrapping_mul(b1));
    if cross > u32::MAX as u64 {
        return None;
    }
    a0.wrapping_mul(b0).checked_add(cross << 32)
}

/// Exact 64x64 -> 128 product as `[low, high]` using 32-bit limbs.
#[cfg(not(feature = "certora"))]
#[inline(always)]
fn mul_u64_wide(a: u64, b: u64) -> [u64; 2] {
    let a0 = a & u32::MAX as u64;
    let a1 = a >> 32;
    let b0 = b & u32::MAX as u64;
    let b1 = b >> 32;
    let p00 = a0.wrapping_mul(b0);
    let middle = a1.wrapping_mul(b0).wrapping_add(p00 >> 32);
    let carry = (middle & u32::MAX as u64).wrapping_add(a0.wrapping_mul(b1));
    let low = (carry << 32) | (p00 & u32::MAX as u64);
    let high = a1
        .wrapping_mul(b1)
        .wrapping_add(middle >> 32)
        .wrapping_add(carry >> 32);
    [low, high]
}

/// Divide `[low, high]` by `10^18` when `high < 10^18` (so the quotient fits
/// in `u64`). Avoids emitting a dead `__udivti3` fallback in callers that
/// already enforce the `high < 10^18` bound.
#[cfg(not(feature = "certora"))]
#[inline(always)]
fn div_rem_d18_u64_quotient(low: u64, high: u64) -> (u64, u64) {
    const DIVISOR: u64 = D18 as u64;
    const NORMALIZED: u64 = DIVISOR << 4;
    const HIGH: u64 = NORMALIZED >> 32;
    const LOW: u64 = NORMALIZED & u32::MAX as u64;
    const BASE: u64 = 1 << 32;
    const MASK: u64 = BASE - 1;

    debug_assert!(high < DIVISOR);

    #[inline(always)]
    fn digit(top: u64, next: u64) -> u64 {
        let mut quotient = top / HIGH;
        let mut remainder = top.wrapping_sub(quotient.wrapping_mul(HIGH));
        // LOW < HIGH, so quotient * LOW <= top and cannot overflow.
        while quotient >= BASE || quotient.wrapping_mul(LOW) > ((remainder << 32) | next) {
            quotient = quotient.wrapping_sub(1);
            remainder = remainder.wrapping_add(HIGH);
            if remainder >= BASE {
                break;
            }
        }
        quotient
    }

    if high == 0 {
        let q = low / DIVISOR;
        return (q, low.wrapping_sub(q.wrapping_mul(DIVISOR)));
    }
    let top = (high << 4) | (low >> 60);
    let bottom = low << 4;
    let next = bottom >> 32;
    let last = bottom & MASK;
    let q1 = digit(top, next);
    let middle = (top << 32)
        .wrapping_add(next)
        .wrapping_sub(q1.wrapping_mul(NORMALIZED));
    let q0 = digit(middle, last);
    let remainder = (middle << 32)
        .wrapping_add(last)
        .wrapping_sub(q0.wrapping_mul(NORMALIZED))
        >> 4;
    ((q1 << 32) | q0, remainder)
}

/// Divide in base 2^32 using two quotient digits. Normalizing 10^18 by four
/// bits makes its high digit at least 2^31, so each quotient estimate needs
/// at most two corrections. All products fit u64; the wrapping operations
/// discard the high base-2^32 digits that cancel in the subtraction.
#[cfg(all(not(feature = "certora"), test))]
#[inline(always)]
fn div_rem_d18(x: u128) -> (u128, u64) {
    const DIVISOR: u64 = D18 as u64;
    let high = (x >> 64) as u64;
    let low = x as u64;
    // The fast path has a u64 quotient. Larger results are rejected by the
    // caller's atom limit, but retain exact full-width semantics here.
    if high >= DIVISOR {
        return (x / D18, (x % D18) as u64);
    }
    let (q, rem) = div_rem_d18_u64_quotient(low, high);
    (q as u128, rem)
}

/// Checked 128-by-64 product as `[low, high]` using 32-bit limbs. sBPF v3
/// has native 64-bit low multiplication but no high multiplication opcode.
#[cfg(not(feature = "certora"))]
#[inline(always)]
fn checked_price_product_words(price: [u64; 2], amount: u64) -> Option<[u64; 2]> {
    let [low, high] = mul_u64_wide(price[0], amount);
    let high = if price[1] == 0 {
        high
    } else {
        high.checked_add(checked_mul_u64(price[1], amount)?)?
    };
    Some([low, high])
}

#[cfg(all(not(feature = "certora"), test))]
#[inline(always)]
fn checked_price_product(price: [u64; 2], amount: u64) -> Option<u128> {
    checked_price_product_words(price, amount).map(u64_slice_to_u128)
}

/// Try to divide `price = [p_lo, p_hi]` by `10^9` exactly when `p_hi < 10^9`.
/// A 1-cycle bitmask `(p_lo & 0x1ff) == 0` (divisibility by `2^9 = 512`)
/// filters out 511/512 non-decimal prices before doing any division.
#[cfg(not(feature = "certora"))]
#[inline(always)]
fn try_div_price_by_1e9(price: [u64; 2]) -> Option<u64> {
    const D9: u64 = 1_000_000_000;
    let [p_lo, p_hi] = price;
    if (p_lo & 0x1ff) != 0 || p_hi >= D9 {
        return None;
    }
    if p_hi == 0 {
        let q = p_lo / D9;
        return (p_lo.wrapping_sub(q.wrapping_mul(D9)) == 0).then_some(q);
    }
    let mid = (p_hi << 32) | (p_lo >> 32);
    let q1 = mid / D9;
    let r1 = mid.wrapping_sub(q1.wrapping_mul(D9));
    let bot = (r1 << 32) | (p_lo & u32::MAX as u64);
    let q0 = bot / D9;
    if bot.wrapping_sub(q0.wrapping_mul(D9)) == 0 {
        Some((q1 << 32) | q0)
    } else {
        None
    }
}

/// Exact `(quote_atoms * 10^18) / price` with remainder, returning `None` if
/// the quotient exceeds `u64::MAX`. Requires `price != [0, 0]`.
#[cfg(not(feature = "certora"))]
fn div_rem_quote_d18(quote_atoms: u64, price: [u64; 2]) -> Option<(u64, [u64; 2])> {
    if quote_atoms == 0 {
        return Some((0, [0, 0]));
    }
    let [p_lo, p_hi] = price;
    if p_hi == 0 {
        let [d_lo, d_hi] = mul_u64_wide(quote_atoms, D18 as u64);
        if d_hi >= p_lo {
            return None;
        }
        if d_hi == 0 {
            let q = d_lo / p_lo;
            return Some((q, [d_lo.wrapping_sub(q.wrapping_mul(p_lo)), 0]));
        }
        if p_lo <= u32::MAX as u64 {
            let mid = (d_hi << 32) | (d_lo >> 32);
            let q1 = mid / p_lo;
            let r1 = mid.wrapping_sub(q1.wrapping_mul(p_lo));
            let bot = (r1 << 32) | (d_lo & u32::MAX as u64);
            let q0 = bot / p_lo;
            let r0 = bot.wrapping_sub(q0.wrapping_mul(p_lo));
            return Some((((q1 << 32) | q0), [r0, 0]));
        }
        let shift = leading_zeros_nonzero(p_lo);
        let v = p_lo << shift;
        let u_hi = if shift == 0 {
            d_hi
        } else {
            (d_hi << shift) | (d_lo >> (64 - shift))
        };
        let u_lo = d_lo << shift;
        let (q, rem) = div_rem_2by1_normalized(u_hi, u_lo, v);
        return Some((q, [rem >> shift, 0]));
    }

    // p_hi != 0: price >= 2^64 and dividend < 2^124, so quotient < 2^60 fits u64.
    let [d_lo, d_hi] = mul_u64_wide(quote_atoms, D18 as u64);
    if d_hi < p_hi || (d_hi == p_hi && d_lo < p_lo) {
        return Some((0, [d_lo, d_hi]));
    }
    let shift = leading_zeros_nonzero(p_hi);
    let v_hi = if shift == 0 {
        p_hi
    } else {
        (p_hi << shift) | (p_lo >> (64 - shift))
    };
    let (u2, u1) = if shift == 0 {
        (0, d_hi)
    } else {
        (
            d_hi >> (64 - shift),
            (d_hi << shift) | (d_lo >> (64 - shift)),
        )
    };
    let (mut q, _) = div_rem_2by1_normalized(u2, u1, v_hi);
    // Because v_hi >= 2^63, q is at most true_q + 1. Correct downward if q * price > dividend.
    loop {
        if let Some([prod_lo, prod_hi]) = checked_price_product_words(price, q) {
            if prod_hi < d_hi || (prod_hi == d_hi && prod_lo <= d_lo) {
                let (rem_lo, borrow) = d_lo.overflowing_sub(prod_lo);
                let rem_hi = d_hi.wrapping_sub(prod_hi).wrapping_sub(u64::from(borrow));
                return Some((q, [rem_lo, rem_hi]));
            }
        }
        q = q.wrapping_sub(1);
    }
}

#[cfg(test)]
mod div_d18_test {
    use super::*;

    /// Reference: the plain division the fast path replaces.
    fn reference(x: u128, round_up: bool) -> u128 {
        if round_up {
            x.div_ceil(D18)
        } else {
            x / D18
        }
    }

    fn check(x: u128) {
        assert_eq!(div_d18(x), reference(x, false), "floor {x}");
        assert_eq!(div_ceil_d18(x), reference(x, true), "ceil {x}");
    }

    /// Simple deterministic generator so the tests need no dependencies.
    struct XorShift(u128);
    impl XorShift {
        fn next(&mut self) -> u128 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    #[test]
    fn edge_values() {
        for x in [
            0,
            1,
            2,
            D18 - 2,
            D18 - 1,
            D18,
            D18 + 1,
            D18 + 2,
            u32::MAX as u128,
            u64::MAX as u128 - 1,
            u64::MAX as u128,
            u64::MAX as u128 + 1,
            1u128 << 64,
            (1u128 << 64) + 1,
            1u128 << 100,
            1u128 << 127,
            (1u128 << 127) + 1,
            u128::MAX - 2,
            u128::MAX - 1,
            u128::MAX,
            D18 * D18 - 1,
            D18 * D18,
            D18 * D18 + 1,
            ATOM_LIMIT * D18 - 1,
            ATOM_LIMIT * D18,
            ATOM_LIMIT * D18 + 1,
            (ATOM_LIMIT + 1) * D18 - 1,
            (ATOM_LIMIT + 1) * D18,
        ] {
            check(x);
        }
    }

    /// Every power of two and its neighbours across the whole width.
    #[test]
    fn powers_of_two() {
        for shift in 0..128u32 {
            let p: u128 = 1u128 << shift;
            for x in [p.wrapping_sub(2), p - 1, p, p + 1, p.wrapping_add(2)] {
                check(x);
            }
            // Also every power of two scaled by the divisor and by 10^9.
            for scale in [D18, 1_000_000_000u128] {
                if let Some(v) = p.checked_mul(scale) {
                    for x in [v - 1, v, v + 1] {
                        check(x);
                    }
                }
            }
        }
    }

    /// Exact multiples of the divisor and their neighbours, which are the
    /// values where floor/ceil rounding flips, for small, large and random
    /// multipliers.
    #[test]
    fn around_multiples_of_the_divisor() {
        for k in 0..=200_000u128 {
            let base: u128 = k * D18;
            for x in [base.wrapping_sub(1), base, base + 1] {
                check(x);
            }
        }
        for shift in 0..64u32 {
            for k in [(1u128 << shift) - 1, 1u128 << shift, (1u128 << shift) + 1] {
                let base: u128 = k * D18;
                for x in [
                    base.wrapping_sub(2),
                    base.wrapping_sub(1),
                    base,
                    base + 1,
                    base + 2,
                ] {
                    check(x);
                }
            }
        }
        // Exact multiples are where a wrong magic number or shift shows
        // itself, so sample the multiplier across the whole range a quotient
        // can take, up to `u128::MAX / 10^18`, which is about 2^68. Drawing
        // 64 bit multipliers would leave the top of that range untested.
        const K_MAX: u128 = u128::MAX / D18;
        let mut rng = XorShift(0x243f6a8885a308d313198a2e03707344);
        for k in [0, 1, 2, K_MAX - 1, K_MAX] {
            check_multiple(k);
        }
        for _ in 0..300_000 {
            check_multiple(rng.next() % (K_MAX + 1));
        }
    }

    /// `k * 10^18` and the two values on either side of it, skipping the ones
    /// that fall outside a `u128`.
    fn check_multiple(k: u128) {
        let base: u128 = k * D18;
        for delta in [2, 1] {
            if base >= delta {
                check(base - delta);
            }
        }
        check(base);
        for delta in [1, 2] {
            if let Some(x) = base.checked_add(delta) {
                check(x);
            }
        }
    }

    /// Every 16-bit pattern in every 16-bit lane of the dividend, with the
    /// other lanes zero, all ones, or the divisor's bits.
    #[test]
    fn bit_lanes() {
        for lane in 0..8u32 {
            for pattern in 0..=u16::MAX {
                let placed: u128 = (pattern as u128) << (16 * lane);
                check(placed);
                check(placed | !((0xffffu128) << (16 * lane)));
                check(placed ^ D18);
            }
        }
    }

    /// Random dividends of every bit length, plus uniformly random ones.
    #[test]
    fn random_dividends() {
        let mut rng = XorShift(0x9e3779b97f4a7c15f39cc0605cedc835);
        for i in 0..2_000_000u32 {
            let raw: u128 = rng.next();
            let x: u128 = match i % 5 {
                0 => raw,
                1 => raw >> (i % 128),
                2 => raw >> 64,
                3 => (raw >> 64).wrapping_mul(D18).wrapping_add(raw % 3),
                _ => raw | (1u128 << 127),
            };
            check(x);
        }
    }

    #[test]
    fn mantissa_conversion_matches_full_width_multiplication() {
        let mut rng = XorShift(0x13198a2e03707344243f6a8885a308d3);
        for exponent in -18..=8i8 {
            let scale = 10u128.pow((exponent + 18) as u32);
            for mantissa in [0, 1, 2, 0x7fff_ffff, 0x8000_0000, u32::MAX]
                .into_iter()
                .chain((0..10_000).map(|_| rng.next() as u32))
            {
                let price =
                    QuoteAtomsPerBaseAtom::try_from_mantissa_and_exponent(mantissa, exponent)
                        .unwrap();
                assert_eq!(u64_slice_to_u128(price.inner), scale * mantissa as u128);
            }
        }
    }

    #[cfg(not(feature = "certora"))]
    #[test]
    fn price_product_matches_checked_u128_multiplication() {
        let mut rng = XorShift(0x082efa98ec4e6c89452821e638d01377);
        for i in 0..500_000 {
            let raw = rng.next();
            let price = match i % 4 {
                0 => raw,
                1 => raw >> 64,
                2 => u128::MAX >> (i % 128),
                _ => 1u128 << (i % 128),
            };
            let amount = rng.next() as u64 >> (i % 64);
            assert_eq!(
                checked_price_product(u128_to_u64_slice(price), amount),
                price.checked_mul(amount as u128)
            );
        }
        for price in [0, 1, u64::MAX as u128, 1u128 << 64, u128::MAX] {
            for amount in [0, 1, 2, u32::MAX as u64, 1u64 << 32, u64::MAX] {
                assert_eq!(
                    checked_price_product(u128_to_u64_slice(price), amount),
                    price.checked_mul(amount as u128)
                );
            }
        }
    }

    #[test]
    fn decimal_factor_fast_path_and_fallback_match_reference() {
        let mut rng = XorShift(0x9e3779b97f4a7c15d1b54a32d192ed03);
        for i in 0..100_000 {
            let raw = rng.next();
            let factor = if i % 8 < 4 {
                1_000_000_000
            } else {
                1_000_000_000_000
            };
            let factored = ((raw as u64 as u128) / factor) * factor;
            let inner = match i % 4 {
                0 => factored,
                1 => factored + 1,
                2 => factored.saturating_sub(1),
                _ => raw,
            };
            let size = (rng.next() as u64) >> (i % 64);
            let price = QuoteAtomsPerBaseAtom {
                inner: u128_to_u64_slice(inner),
            };
            for round_up in [false, true] {
                let expected = inner
                    .checked_mul(size as u128)
                    .ok_or_else(|| ProgramError::from(PriceConversionError(0x8)))
                    .and_then(|product| {
                        let quote = reference(product, round_up);
                        if quote <= ATOM_LIMIT {
                            Ok(QuoteAtoms::new(quote as u64))
                        } else {
                            Err(PriceConversionError(0x9).into())
                        }
                    });
                assert_eq!(
                    price.checked_quote_for_base(BaseAtoms::new(size), round_up),
                    expected
                );
            }
        }
    }

    #[test]
    fn decimal_factor_product_boundaries() {
        for factor in [1_000_000_000u64, 1_000_000_000_000] {
            for reduced in [1, 999, 1000, u64::MAX / factor] {
                let inner = (reduced * factor) as u128;
                let limit = u64::MAX / reduced;
                let price = QuoteAtomsPerBaseAtom {
                    inner: u128_to_u64_slice(inner),
                };
                for size in [
                    0,
                    1,
                    factor - 1,
                    factor,
                    factor + 1,
                    limit - 1,
                    limit,
                    limit.saturating_add(1),
                    u64::MAX,
                ] {
                    for round_up in [false, true] {
                        let expected = reference(inner * size as u128, round_up);
                        let expected = if expected <= ATOM_LIMIT {
                            Ok(QuoteAtoms::new(expected as u64))
                        } else {
                            Err(PriceConversionError(0x9).into())
                        };
                        assert_eq!(
                            price.checked_quote_for_base(BaseAtoms::new(size), round_up),
                            expected
                        );
                    }
                }
            }
        }
        for size in [0, 1, u64::MAX] {
            for round_up in [false, true] {
                assert_eq!(
                    QuoteAtomsPerBaseAtom::ZERO
                        .checked_quote_for_base(BaseAtoms::new(size), round_up)
                        .unwrap(),
                    QuoteAtoms::ZERO
                );
            }
        }
    }

    /// The fast path is only reachable through `checked_quote_for_base`;
    /// compare that whole function against the reference on a price and size
    /// grid covering every exponent, extreme mantissas and extreme sizes.
    #[test]
    fn checked_quote_for_base_matches_reference() {
        let mantissas: [u32; 7] = [1, 2, 7, 999, 123_456_789, u32::MAX - 1, u32::MAX];
        let sizes: [u64; 9] = [
            1,
            2,
            999,
            1_000_000,
            1_000_000_000,
            1 << 32,
            u64::MAX / 3,
            u64::MAX - 1,
            u64::MAX,
        ];
        let mut cases: u32 = 0;
        for exponent in -18..=8i8 {
            for mantissa in mantissas {
                let Ok(price) =
                    QuoteAtomsPerBaseAtom::try_from_mantissa_and_exponent(mantissa, exponent)
                else {
                    continue;
                };
                let inner: u128 = u64_slice_to_u128(price.inner);
                for size in sizes {
                    for round_up in [false, true] {
                        let expected: Result<u128, ()> = inner
                            .checked_mul(size as u128)
                            .map(|product| reference(product, round_up))
                            .filter(|quote| *quote <= ATOM_LIMIT)
                            .ok_or(());
                        let actual: Result<u128, ()> = price
                            .checked_quote_for_base(BaseAtoms::new(size), round_up)
                            .map(|quote| quote.as_u64() as u128)
                            .map_err(|_| ());
                        assert_eq!(
                            actual, expected,
                            "{mantissa}e{exponent} x {size} round_up={round_up}"
                        );
                        cases += 1;
                    }
                }
            }
        }
        assert!(cases > 1_000, "grid covered {cases} cases");
        // And random price/size pairs.
        let mut rng = XorShift(0x452821e638d01377be5466cf34e90c6c);
        for _ in 0..200_000 {
            let raw: u128 = rng.next();
            let mantissa: u32 = (raw >> 96) as u32;
            let exponent: i8 = ((raw >> 64) as u8 % 27) as i8 - 18;
            let size: u64 = raw as u64 >> (raw >> 90 & 63);
            let Ok(price) =
                QuoteAtomsPerBaseAtom::try_from_mantissa_and_exponent(mantissa, exponent)
            else {
                continue;
            };
            let inner: u128 = u64_slice_to_u128(price.inner);
            for round_up in [false, true] {
                let expected: Result<u128, ()> = inner
                    .checked_mul(size as u128)
                    .map(|product| reference(product, round_up))
                    .filter(|quote| *quote <= ATOM_LIMIT)
                    .ok_or(());
                let actual: Result<u128, ()> = price
                    .checked_quote_for_base(BaseAtoms::new(size), round_up)
                    .map(|quote| quote.as_u64() as u128)
                    .map_err(|_| ());
                assert_eq!(
                    actual, expected,
                    "{mantissa}e{exponent} x {size} round_up={round_up}"
                );
            }
        }
    }

    /// Rounding invariants that hold independently of the reference.
    #[test]
    fn rounding_invariants() {
        let mut rng = XorShift(0xc0ac29b7c97c50dd3f84d5b5b5470917);
        for _ in 0..500_000 {
            let x: u128 = rng.next();
            let floor: u128 = div_d18(x);
            let ceil: u128 = div_ceil_d18(x);
            assert!(floor * D18 <= x);
            assert!(x - floor * D18 < D18);
            assert!(ceil == floor || ceil == floor + 1);
            assert_eq!(ceil == floor, x == floor * D18);
        }
    }

    #[cfg(not(feature = "certora"))]
    #[test]
    fn checked_base_for_quote_and_debit_matches_reference() {
        let prices: [u128; 24] = [
            0,
            1,
            2,
            3,
            u32::MAX as u128,
            u32::MAX as u128 + 1,
            1_000_000_000,
            1_000_000_000_000,
            150_000_000_000_000_000,
            D18 - 1,
            D18,
            D18 + 1,
            2_998_500_000_000_000_000,
            18 * D18,
            u64::MAX as u128,
            (1u128 << 64),
            (1u128 << 64) + 1,
            19 * D18,
            32 * D18,
            32 * D18 - 1,
            32 * D18 + 1,
            100_000 * D18,
            (1u128 << 100) + 7,
            u128::MAX,
        ];
        let quotes: [u64; 14] = [
            0,
            1,
            2,
            999,
            1_000_000,
            1_000_000_000,
            3_000_000_000,
            18_446_744_073,
            32_000_000_000,
            u64::MAX / 1_000_000_000,
            u64::MAX / 1_000_000,
            u64::MAX / 3,
            u64::MAX - 1,
            u64::MAX,
        ];

        let verify_pair = |raw_price: u128, q: u64| {
            let price = QuoteAtomsPerBaseAtom {
                inner: u128_to_u64_slice(raw_price),
            };
            let quote = QuoteAtoms::new(q);
            if raw_price == 0 {
                assert_eq!(
                    price.checked_base_for_quote(quote, false).unwrap(),
                    BaseAtoms::ZERO
                );
                assert_eq!(
                    price.checked_base_for_quote(quote, true).unwrap(),
                    BaseAtoms::ZERO
                );
                assert_eq!(
                    price.checked_base_for_quote_and_debit(quote).unwrap(),
                    (BaseAtoms::ZERO, QuoteAtoms::ZERO)
                );
                return;
            }
            let dividend = D18 * (q as u128);
            let exp_floor = dividend / raw_price;
            let exp_ceil = dividend.div_ceil(raw_price);
            for (round_up, exp) in [(false, exp_floor), (true, exp_ceil)] {
                let actual = price.checked_base_for_quote(quote, round_up).ok();
                let expected = (exp <= ATOM_LIMIT).then(|| BaseAtoms::new(exp as u64));
                assert_eq!(
                    actual, expected,
                    "base_for_quote price={raw_price} q={q} round_up={round_up}"
                );
            }
            let actual_pair = price.checked_base_for_quote_and_debit(quote).ok();
            if exp_floor <= ATOM_LIMIT {
                let expected_base = BaseAtoms::new(exp_floor as u64);
                let expected_debit = expected_base.checked_mul(price, true).unwrap();
                assert_eq!(
                    actual_pair,
                    Some((expected_base, expected_debit)),
                    "base_for_quote_and_debit price={raw_price} q={q}"
                );
            } else {
                assert_eq!(
                    actual_pair, None,
                    "base_for_quote_and_debit overflow price={raw_price} q={q}"
                );
            }
        };

        for raw_price in prices {
            for q in quotes {
                verify_pair(raw_price, q);
            }
        }

        // Also test Knuth normalization boundaries and random prices across all bit widths.
        let mut rng = XorShift(0x243f6a8885a308d313198a2e03707344);
        for i in 0..200_000u32 {
            let r = rng.next();
            let raw_price: u128 = match i % 6 {
                0 => (r as u64 as u128).max(1),
                1 => ((r as u32 as u128) * 1_000_000_000_000).max(1),
                2 => ((r as u64 as u128) * 1_000_000_000).max(1),
                3 => r >> (i % 127),
                // Exercise Knuth top-digit clamping (v_hi near 2^31).
                4 => ((0x8000_0000_u128 << 32) | (r & 0xffff_ffff)) << (i % 64),
                _ => r.max(1),
            };
            let q: u64 = (rng.next() as u64) >> (i % 64);
            verify_pair(raw_price, q);
        }
    }
}
const D18F: f64 = D18 as f64;

#[cfg(not(feature = "certora"))]
const DECIMAL_CONSTANTS: [u128; 27] = [
    10u128.pow(26),
    10u128.pow(25),
    10u128.pow(24),
    10u128.pow(23),
    10u128.pow(22),
    10u128.pow(21),
    10u128.pow(20),
    10u128.pow(19),
    10u128.pow(18),
    10u128.pow(17),
    10u128.pow(16),
    10u128.pow(15),
    10u128.pow(14),
    10u128.pow(13),
    10u128.pow(12),
    10u128.pow(11),
    10u128.pow(10),
    10u128.pow(09),
    10u128.pow(08),
    10u128.pow(07),
    10u128.pow(06),
    10u128.pow(05),
    10u128.pow(04),
    10u128.pow(03),
    10u128.pow(02),
    10u128.pow(01),
    10u128.pow(00),
];
// ensures that the index lookup is correct when converting from floating point
#[cfg(not(feature = "certora"))]
static_assertions::const_assert_eq!(
    DECIMAL_CONSTANTS[QuoteAtomsPerBaseAtom::MAX_EXP as usize],
    D18
);

// ensures that we can remove bounds checks on certain multiplications
#[cfg(not(feature = "certora"))]
const_assert!(DECIMAL_CONSTANTS[0] * (u32::MAX as u128) < u128::MAX);

const_assert!(D18 * (u64::MAX as u128) < u128::MAX);

#[cfg(feature = "certora")]
#[path = "quantities_certora.rs"]
mod quantities_certora;

#[cfg(not(feature = "certora"))]
impl QuoteAtomsPerBaseAtom {
    pub const ZERO: Self = QuoteAtomsPerBaseAtom { inner: [0; 2] };
    pub const MIN: Self = QuoteAtomsPerBaseAtom::from_mantissa_and_exponent_(1, Self::MIN_EXP);
    pub const MAX: Self =
        QuoteAtomsPerBaseAtom::from_mantissa_and_exponent_(u32::MAX, Self::MAX_EXP);
    pub const MIN_EXP: i8 = -18;
    pub const MAX_EXP: i8 = 8;

    #[inline(always)]
    const fn from_mantissa_and_exponent_(mantissa: u32, exponent: i8) -> Self {
        /* map exponent to array range
          8 ->  [0] -> D26
          0 ->  [8] -> D18
        -10 -> [18] -> D08
        -18 -> [26] ->  D0
        */
        let offset: usize = (Self::MAX_EXP as i64).wrapping_sub(exponent as i64) as usize;
        #[cfg(feature = "certora")]
        {
            let inner: u128 = DECIMAL_CONSTANTS[offset].wrapping_mul(mantissa as u128);
            QuoteAtomsPerBaseAtom {
                inner: u128_to_u64_slice(inner),
            }
        }
        #[cfg(not(feature = "certora"))]
        {
            // Three native 64-bit products instead of a generic u128 multiply.
            // The low and middle products fit because mantissa has 32 bits;
            // the final high word fits because 10^26 * u32::MAX < u128::MAX.
            let decimal = u128_to_u64_slice(DECIMAL_CONSTANTS[offset]);
            let mantissa = mantissa as u64;
            let low = (decimal[0] & u32::MAX as u64).wrapping_mul(mantissa);
            let middle = (decimal[0] >> 32)
                .wrapping_mul(mantissa)
                .wrapping_add(low >> 32);
            QuoteAtomsPerBaseAtom {
                inner: [
                    (middle << 32) | (low & u32::MAX as u64),
                    decimal[1].wrapping_mul(mantissa).wrapping_add(middle >> 32),
                ],
            }
        }
    }

    #[inline(always)]
    pub fn checked_multiply_rational(
        self,
        numerator: u32,
        denominator: u32,
        round_up: bool,
    ) -> Result<Self, PriceConversionError> {
        if numerator == denominator && denominator != 0 {
            return Ok(self);
        }
        // Multiply by u32 using 32-bit limbs so LLVM does not emit __multi3
        // calls for checked u128 multiplication on sBPF v3.
        let n = u64::from(numerator);
        let p0 = (self.inner[0] & u32::MAX as u64).wrapping_mul(n);
        let p1 = (self.inner[0] >> 32).wrapping_mul(n).wrapping_add(p0 >> 32);
        let low = (p1 << 32) | (p0 & u32::MAX as u64);
        let high = if self.inner[1] == 0 {
            p1 >> 32
        } else {
            let p2 = (self.inner[1] & u32::MAX as u64)
                .wrapping_mul(n)
                .wrapping_add(p1 >> 32);
            let p3 = (self.inner[1] >> 32).wrapping_mul(n).wrapping_add(p2 >> 32);
            if p3 > u32::MAX as u64 {
                return Err(PriceConversionError(0x4));
            }
            (p3 << 32) | (p2 & u32::MAX as u64)
        };
        // Divide the high word first, then carry its remainder through two
        // 32-bit limbs. A u32 divisor keeps each partial dividend within u64.
        let divisor = u64::from(denominator);
        if high == 0 {
            let q = low / divisor;
            let round = u64::from(round_up && low.wrapping_sub(q.wrapping_mul(divisor)) != 0);
            // If remainder != 0 then divisor >= 2 and q <= u64::MAX / 2.
            return Ok(QuoteAtomsPerBaseAtom {
                inner: [q.wrapping_add(round), 0],
            });
        }
        let (high_quotient, high_rem) = if high < divisor {
            (0, high)
        } else {
            let hq = high / divisor;
            (hq, high.wrapping_sub(hq.wrapping_mul(divisor)))
        };
        let middle = (high_rem << 32) | (low >> 32);
        let middle_quotient = middle / divisor;
        let middle_rem = middle.wrapping_sub(middle_quotient.wrapping_mul(divisor));
        let bottom = (middle_rem << 32) | (low & u64::from(u32::MAX));
        let bottom_quotient = bottom / divisor;
        let low_quotient = (middle_quotient << 32) | bottom_quotient;
        let round =
            u64::from(round_up && bottom.wrapping_sub(bottom_quotient.wrapping_mul(divisor)) != 0);
        let (low_quotient, carry) = low_quotient.overflowing_add(round);
        Ok(QuoteAtomsPerBaseAtom {
            inner: [low_quotient, high_quotient.wrapping_add(u64::from(carry))],
        })
    }

    pub fn try_from_mantissa_and_exponent(
        mantissa: u32,
        exponent: i8,
    ) -> Result<Self, PriceConversionError> {
        if exponent > Self::MAX_EXP {
            trace!("invalid exponent {exponent} > 8 would truncate",);
            return Err(PriceConversionError(0x1));
        }
        if exponent < Self::MIN_EXP {
            trace!("invalid exponent {exponent} < -18 would truncate",);
            return Err(PriceConversionError(0x2));
        }
        Ok(Self::from_mantissa_and_exponent_(mantissa, exponent))
    }

    /// Floor base atoms for `quote_atoms`, together with exact quote debit
    /// `ceil(base_atoms * self / D18) == quote_atoms - floor(rem / D18)`.
    /// Reverse bid placement gets both the base size and exact quote debit in
    /// one division without multiplying back.
    #[inline(always)]
    pub fn checked_base_for_quote_and_debit(
        self,
        quote_atoms: QuoteAtoms,
    ) -> Result<(BaseAtoms, QuoteAtoms), ProgramError> {
        if self == Self::ZERO || quote_atoms.inner == 0 {
            return Ok((BaseAtoms::ZERO, QuoteAtoms::ZERO));
        }
        // Decimal-grid fast paths: cancel 10^12, 10^10, or 10^9 (for both
        // single-word and multi-word prices with p_hi < 10^9) so both the
        // quotient and leftover quote (`rem / D18`) reduce to single 64-bit
        // divisions. A 1-cycle `(p_lo & 0x1ff) == 0` mask rejects 511/512
        // arbitrary non-decimal prices immediately.
        let q_in = quote_atoms.inner;
        if let Some(reduced_9) = try_div_price_by_1e9(self.inner) {
            const D9: u64 = 1_000_000_000;
            const D8: u64 = 100_000_000;
            const D6: u64 = 1_000_000;
            if (reduced_9 & 7) == 0 && q_in <= u64::MAX / D6 {
                let reduced_12 = reduced_9 / 1_000;
                if reduced_9.wrapping_sub(reduced_12.wrapping_mul(1_000)) == 0 {
                    let dividend = q_in.wrapping_mul(D6);
                    let base_atoms = dividend / reduced_12;
                    let r_small = dividend.wrapping_sub(base_atoms.wrapping_mul(reduced_12));
                    let leftover_quote = if r_small < D6 { 0 } else { r_small / D6 };
                    return Ok((
                        BaseAtoms::new(base_atoms),
                        QuoteAtoms::new(q_in.wrapping_sub(leftover_quote)),
                    ));
                }
            }
            if (reduced_9 & 1) == 0 && q_in <= u64::MAX / D8 {
                let reduced_10 = reduced_9 / 10;
                if reduced_9.wrapping_sub(reduced_10.wrapping_mul(10)) == 0 {
                    let dividend = q_in.wrapping_mul(D8);
                    let base_atoms = dividend / reduced_10;
                    let r_small = dividend.wrapping_sub(base_atoms.wrapping_mul(reduced_10));
                    let leftover_quote = if r_small < D8 { 0 } else { r_small / D8 };
                    return Ok((
                        BaseAtoms::new(base_atoms),
                        QuoteAtoms::new(q_in.wrapping_sub(leftover_quote)),
                    ));
                }
            }
            if q_in <= u64::MAX / D9 {
                let dividend = q_in.wrapping_mul(D9);
                let base_atoms = dividend / reduced_9;
                let r_small = dividend.wrapping_sub(base_atoms.wrapping_mul(reduced_9));
                let leftover_quote = if r_small < D9 { 0 } else { r_small / D9 };
                return Ok((
                    BaseAtoms::new(base_atoms),
                    QuoteAtoms::new(q_in.wrapping_sub(leftover_quote)),
                ));
            }
        }
        let Some((base_atoms, [rem_lo, rem_hi])) = div_rem_quote_d18(q_in, self.inner) else {
            return Err(PriceConversionError(0x5).into());
        };
        let leftover_quote = if rem_hi == 0 {
            if rem_lo < D18 as u64 {
                0
            } else {
                rem_lo / (D18 as u64)
            }
        } else {
            // rem <= q_in * D18 < D18 * 2^64, so rem_hi < D18 always.
            div_rem_d18_u64_quotient(rem_lo, rem_hi).0
        };
        Ok((
            BaseAtoms::new(base_atoms),
            QuoteAtoms::new(q_in.wrapping_sub(leftover_quote)),
        ))
    }

    #[inline(always)]
    pub fn checked_base_for_quote(
        self,
        quote_atoms: QuoteAtoms,
        round_up: bool,
    ) -> Result<BaseAtoms, ProgramError> {
        // A zero price has no finite quote-to-base conversion. Return a
        // zero size so callers stop sizing fills at that price.
        if self == Self::ZERO {
            return Ok(BaseAtoms::ZERO);
        }
        let Some((base_atoms, [rem_lo, rem_hi])) = div_rem_quote_d18(quote_atoms.inner, self.inner)
        else {
            return Err(PriceConversionError(0x5).into());
        };
        if round_up && (rem_lo | rem_hi) != 0 {
            base_atoms
                .checked_add(1)
                .map(BaseAtoms::new)
                .ok_or_else(|| PriceConversionError(0x5).into())
        } else {
            Ok(BaseAtoms::new(base_atoms))
        }
    }

    #[inline(always)]
    pub fn checked_quote_for_base_floor_and_rem(
        self,
        base_atoms: BaseAtoms,
    ) -> Result<(u64, bool), ProgramError> {
        // Prices on decimal grids often contain these exact factors.
        // Cancel one before multiplying so ordinary order sizes fit u64.
        // A successful reduced product also proves the original product
        // fits u128: u64::MAX * 10^12 < u128::MAX. Otherwise use the full
        // checked path, preserving precision, overflow and rounding.
        if self.inner[1] == 0 {
            let (reduced_price, divisor, safe_base_limit) =
                if (self.inner[0] & 0xfff) == 0 && self.inner[0] % 1_000_000_000_000 == 0 {
                    (
                        self.inner[0] / 1_000_000_000_000,
                        1_000_000,
                        1_000_000_000_000,
                    )
                } else if (self.inner[0] & 0x1ff) == 0 && self.inner[0] % 1_000_000_000 == 0 {
                    (self.inner[0] / 1_000_000_000, 1_000_000_000, 1_000_000_000)
                } else {
                    (0, 0, 0)
                };
            if divisor != 0 {
                // reduced_price <= u64::MAX / safe_base_limit. If the
                // amount is at most that cancelled decimal factor, its
                // reduced product fits u64 without a wide overflow check.
                let product = if base_atoms.inner <= safe_base_limit {
                    Some(reduced_price.wrapping_mul(base_atoms.inner))
                } else {
                    checked_mul_u64(reduced_price, base_atoms.inner)
                };
                if let Some(product) = product {
                    let q = product / divisor;
                    return Ok((q, product.wrapping_sub(q.wrapping_mul(divisor)) != 0));
                }
            }
        } else if let Some(reduced_9) = try_div_price_by_1e9(self.inner) {
            const D9: u64 = 1_000_000_000;
            const D6: u64 = 1_000_000;
            if (reduced_9 & 7) == 0 {
                let reduced_12 = reduced_9 / 1_000;
                if reduced_9.wrapping_sub(reduced_12.wrapping_mul(1_000)) == 0 {
                    if let Some(product) = checked_mul_u64(reduced_12, base_atoms.inner) {
                        let q = product / D6;
                        return Ok((q, product.wrapping_sub(q.wrapping_mul(D6)) != 0));
                    }
                }
            }
            if let Some(product) = checked_mul_u64(reduced_9, base_atoms.inner) {
                let q = product / D9;
                return Ok((q, product.wrapping_sub(q.wrapping_mul(D9)) != 0));
            }
        }
        let [prod_lo, prod_hi] = checked_price_product_words(self.inner, base_atoms.inner)
            .ok_or(PriceConversionError(0x8))?;
        // A high word at least 10^18 makes the floor quotient at least
        // 2^64. Reject it before division; every remaining quotient fits
        // u64 and only ceiling's final carry can overflow the atom limit.
        if prod_hi >= D18 as u64 {
            return Err(PriceConversionError(0x9).into());
        }
        let (quotient, remainder) = div_rem_d18_u64_quotient(prod_lo, prod_hi);
        Ok((quotient, remainder != 0))
    }

    #[inline(always)]
    fn checked_quote_for_base_(
        self,
        base_atoms: BaseAtoms,
        round_up: bool,
    ) -> Result<u64, ProgramError> {
        let (floor, has_rem) = self.checked_quote_for_base_floor_and_rem(base_atoms)?;
        floor
            .checked_add(u64::from(round_up && has_rem))
            .ok_or_else(|| PriceConversionError(0x9).into())
    }

    #[inline(always)]
    pub fn checked_quote_for_base(
        self,
        other: BaseAtoms,
        round_up: bool,
    ) -> Result<QuoteAtoms, ProgramError> {
        self.checked_quote_for_base_(other, round_up)
            .map(QuoteAtoms::new)
    }
}

impl Ord for QuoteAtomsPerBaseAtom {
    #[inline(always)]
    fn cmp(&self, other: &Self) -> Ordering {
        // `inner` is the little endian u64 split of the u128, so comparing the
        // high word and then the low word is the same ordering as comparing
        // the u128 itself, and it keeps both operands in registers.
        // The old conversion took the array by value and materialized the
        // u128 through an unaligned read, which cost a stack round trip.
        // This comparison runs at every level of every orderbook tree descent,
        // so that round trip is paid once per level per order.
        (self.inner[1], self.inner[0]).cmp(&(other.inner[1], other.inner[0]))
    }
}

impl PartialOrd for QuoteAtomsPerBaseAtom {
    #[inline(always)]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for QuoteAtomsPerBaseAtom {
    #[inline(always)]
    fn eq(&self, other: &Self) -> bool {
        (self.inner) == (other.inner)
    }
}

impl Eq for QuoteAtomsPerBaseAtom {}

impl std::fmt::Display for QuoteAtomsPerBaseAtom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_fmt(format_args!(
            "{}",
            &(u64_slice_to_u128(self.inner) as f64 / D18F)
        ))
    }
}

impl std::fmt::Debug for QuoteAtomsPerBaseAtom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuoteAtomsPerBaseAtom")
            .field("value", &(u64_slice_to_u128(self.inner) as f64 / D18F))
            .finish()
    }
}

#[derive(Debug)]
pub struct PriceConversionError(pub u32);

const PRICE_CONVERSION_ERROR_BASE: u32 = 100;

impl From<PriceConversionError> for ProgramError {
    fn from(value: PriceConversionError) -> Self {
        ProgramError::Custom(value.0 + PRICE_CONVERSION_ERROR_BASE)
    }
}

#[inline(always)]
fn encode_mantissa_and_exponent(value: f64) -> (u32, i8) {
    let mut exponent: i8 = 0;
    // prevent overflow when casting to u32
    while exponent < QuoteAtomsPerBaseAtom::MAX_EXP
        && calculate_mantissa(value, exponent) > u32::MAX as f64
    {
        exponent += 1;
    }
    // prevent underflow and maximize precision available
    while exponent > QuoteAtomsPerBaseAtom::MIN_EXP
        && calculate_mantissa(value, exponent) < (u32::MAX / 10) as f64
    {
        exponent -= 1;
    }
    (calculate_mantissa(value, exponent) as u32, exponent)
}

#[inline(always)]
fn calculate_mantissa(value: f64, exp: i8) -> f64 {
    (value * 10f64.powi(-exp as i32)).round()
}

impl TryFrom<f64> for QuoteAtomsPerBaseAtom {
    type Error = PriceConversionError;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        if value.is_infinite() {
            trace!("infinite can not be expressed as fixed point decimal");
            return Err(PriceConversionError(0xC));
        }
        if value.is_nan() {
            trace!("nan can not be expressed as fixed point decimal");
            return Err(PriceConversionError(0xD));
        }
        if value.is_sign_negative() {
            trace!("price {value} can not be negative");
            return Err(PriceConversionError(0xE));
        }
        if calculate_mantissa(value, Self::MAX_EXP) > u32::MAX as f64 {
            trace!("price {value} is too large");
            return Err(PriceConversionError(0xF));
        }

        let (mantissa, exponent) = encode_mantissa_and_exponent(value);

        Self::try_from_mantissa_and_exponent(mantissa, exponent)
    }
}

impl BaseAtoms {
    #[inline(always)]
    pub fn checked_mul(
        self,
        other: QuoteAtomsPerBaseAtom,
        round_up: bool,
    ) -> Result<QuoteAtoms, ProgramError> {
        other.checked_quote_for_base(self, round_up)
    }
}

#[cfg(feature = "certora")]
mod nondet {
    use super::*;

    impl ::nondet::Nondet for BaseAtoms {
        fn nondet() -> Self {
            Self::new(::nondet::nondet())
        }
    }

    impl ::nondet::Nondet for QuoteAtoms {
        fn nondet() -> Self {
            Self::new(::nondet::nondet())
        }
    }

    impl ::nondet::Nondet for QuoteAtomsPerBaseAtom {
        fn nondet() -> Self {
            Self {
                inner: [::nondet::nondet(), ::nondet::nondet()],
            }
        }
    }
}

#[test]
fn test_new_constructor_macro() {
    let base_atoms_1: BaseAtoms = BaseAtoms::new(5);
    let base_atoms_2: BaseAtoms = BaseAtoms::new(10);

    assert_eq!(base_atoms_1 + base_atoms_2, BaseAtoms::new(15));
    assert!((base_atoms_1 + base_atoms_2).eq(&BaseAtoms::new(15)));
    assert!((base_atoms_1 + base_atoms_2).eq(&15_u64));
    assert!(15u64.eq(&(base_atoms_1 + base_atoms_2)));
}

#[test]
fn test_checked_add() {
    let base_atoms_1: BaseAtoms = BaseAtoms::new(1);
    let base_atoms_2: BaseAtoms = BaseAtoms::new(2);
    assert_eq!(
        base_atoms_1.checked_add(base_atoms_2).unwrap(),
        BaseAtoms::new(3)
    );

    let base_atoms_1: BaseAtoms = BaseAtoms::new(u64::MAX - 1);
    let base_atoms_2: BaseAtoms = BaseAtoms::new(2);
    assert!(base_atoms_1.checked_add(base_atoms_2).is_err());
}

#[test]
fn test_checked_sub() {
    let base_atoms_1: BaseAtoms = BaseAtoms::new(1);
    let base_atoms_2: BaseAtoms = BaseAtoms::new(2);
    assert_eq!(
        base_atoms_2.checked_sub(base_atoms_1).unwrap(),
        BaseAtoms::new(1)
    );

    assert!(base_atoms_1.checked_sub(base_atoms_2).is_err());
}

#[test]
fn test_overflowing_add() {
    let base_atoms: BaseAtoms = BaseAtoms::new(u64::MAX);
    let (sum, overflow_detected) = base_atoms.overflowing_add(base_atoms);
    assert!(overflow_detected);

    let expected = base_atoms - BaseAtoms::ONE;
    assert_eq!(sum, expected);
}

#[test]
fn test_wrapping_add() {
    let base_atoms: BaseAtoms = BaseAtoms::new(u64::MAX);
    let sum = base_atoms.wrapping_add(base_atoms);
    let expected = base_atoms - BaseAtoms::ONE;
    assert_eq!(sum, expected);
}

#[cfg(not(feature = "certora"))]
#[test]
fn reverse_price_rational_matches_full_width_arithmetic() {
    let check = |raw: u128, numerator: u32, denominator: u32, round_up: bool| {
        let price = QuoteAtomsPerBaseAtom {
            inner: u128_to_u64_slice(raw),
        };
        let scaled = price
            .checked_multiply_rational(numerator, denominator, round_up)
            .ok()
            .map(|price| u64_slice_to_u128(price.inner));
        let expected = if numerator == denominator {
            Some(raw)
        } else {
            raw.checked_mul(u128::from(numerator)).map(|product| {
                if round_up {
                    product.div_ceil(u128::from(denominator))
                } else {
                    product / u128::from(denominator)
                }
            })
        };
        assert_eq!(
            scaled, expected,
            "raw={raw} numerator={numerator} denominator={denominator} round_up={round_up}"
        );
    };

    for raw in [
        0,
        1,
        u128::from(u64::MAX),
        D18,
        1 << 64,
        (1 << 96) - 1,
        u128::MAX / 100_000_000,
        u128::MAX / 100_000_000 + 1,
        u128::MAX - 1,
        u128::MAX,
    ] {
        for (numerator, denominator) in [
            (0, 1),
            (1, 1),
            (1, u32::MAX),
            (90_000, 100_000),
            (100_000, 90_000),
            (99_950_000, 100_000_000),
            (100_000_000, 99_950_000),
        ] {
            for round_up in [false, true] {
                check(raw, numerator, denominator, round_up);
            }
        }
    }

    // Exercise the manual 128-by-32 multiply and three-limb division across
    // the full input widths. This is deliberately dependency-free and
    // deterministic so a failing case is exactly reproducible.
    let mut rng = 0x6a09e667f3bcc909bb67ae8584caa73bu128;
    for i in 0..200_000u32 {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let raw = match i % 4 {
            0 => rng,
            1 => rng >> (i % 128),
            2 => u128::MAX.wrapping_sub(rng as u64 as u128),
            _ => 1u128 << (i % 128),
        };
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let numerator = rng as u32;
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let denominator = (rng as u32).max(1);
        for round_up in [false, true] {
            check(raw, numerator, denominator, round_up);
        }
        // Explicitly cover the product-cancelling equality fast path even when
        // raw * numerator would overflow u128.
        if i % 1024 == 0 {
            check(raw, denominator, denominator, false);
            check(raw, denominator, denominator, true);
        }
    }
}

#[test]
fn test_checked_base_for_quote_edge_cases() {
    let quote_atoms_per_base_atom: QuoteAtomsPerBaseAtom =
        QuoteAtomsPerBaseAtom::from_mantissa_and_exponent_(0, 0);
    assert_eq!(
        quote_atoms_per_base_atom
            .checked_base_for_quote(QuoteAtoms::new(1), false)
            .unwrap(),
        BaseAtoms::new(0)
    );

    let quote_atoms_per_base_atom: QuoteAtomsPerBaseAtom =
        QuoteAtomsPerBaseAtom::from_mantissa_and_exponent_(1, -18);
    assert!(quote_atoms_per_base_atom
        .checked_base_for_quote(QuoteAtoms::new(u64::MAX), false)
        .is_err(),);
}

#[test]
fn test_checked_quote_for_base_edge_cases() {
    // edge case is where u64MAX * 10**18  < product < u128MAX
    let quote_atoms_per_base_atom: QuoteAtomsPerBaseAtom = QuoteAtomsPerBaseAtom::MAX;
    assert!(quote_atoms_per_base_atom
        .checked_quote_for_base(BaseAtoms::new(u64::MAX - 1), false)
        .is_err(),);
}

#[test]
fn test_quote_atoms_per_base_atom_edge_case() {
    assert!(QuoteAtomsPerBaseAtom::try_from(f64::NAN).is_err());
}

#[test]
fn test_multiply_macro() {
    let base_atoms: BaseAtoms = BaseAtoms::new(5);
    let quote_atoms_per_base_atom: QuoteAtomsPerBaseAtom = QuoteAtomsPerBaseAtom {
        inner: u128_to_u64_slice(100 * D18 - 1),
    };
    assert_eq!(
        base_atoms
            .checked_mul(quote_atoms_per_base_atom, true)
            .unwrap(),
        QuoteAtoms::new(500)
    );
}

#[test]
fn test_price_limits() {
    assert!(QuoteAtomsPerBaseAtom::try_from_mantissa_and_exponent(
        1,
        QuoteAtomsPerBaseAtom::MAX_EXP
    )
    .is_ok());
    assert!(QuoteAtomsPerBaseAtom::try_from_mantissa_and_exponent(
        u32::MAX,
        QuoteAtomsPerBaseAtom::MAX_EXP
    )
    .is_ok());
    assert!(QuoteAtomsPerBaseAtom::try_from_mantissa_and_exponent(
        1,
        QuoteAtomsPerBaseAtom::MIN_EXP
    )
    .is_ok());
    assert!(QuoteAtomsPerBaseAtom::try_from_mantissa_and_exponent(
        u32::MAX,
        QuoteAtomsPerBaseAtom::MIN_EXP
    )
    .is_ok());
    assert!(QuoteAtomsPerBaseAtom::try_from(0f64).is_ok());
    assert!(QuoteAtomsPerBaseAtom::try_from_mantissa_and_exponent(0, 0).is_ok());
    assert!(QuoteAtomsPerBaseAtom::try_from(
        u32::MAX as f64 * 10f64.powi(QuoteAtomsPerBaseAtom::MAX_EXP as i32)
    )
    .is_ok());

    // failures
    assert!(QuoteAtomsPerBaseAtom::try_from_mantissa_and_exponent(
        1,
        QuoteAtomsPerBaseAtom::MAX_EXP + 1
    )
    .is_err());
    assert!(QuoteAtomsPerBaseAtom::try_from_mantissa_and_exponent(
        1,
        QuoteAtomsPerBaseAtom::MIN_EXP - 1
    )
    .is_err());
    assert!(QuoteAtomsPerBaseAtom::try_from(-1f64).is_err());
    assert!(QuoteAtomsPerBaseAtom::try_from(u128::MAX as f64).is_err());
    assert!(QuoteAtomsPerBaseAtom::try_from(1f64 / 0f64).is_err());
}

#[allow(dead_code)]
#[derive(Clone, Copy, Default, Debug)]
#[repr(C)]
struct AlignmentTest {
    _alignment_fix: u128,
    _pad: u64,
    price: QuoteAtomsPerBaseAtom,
}

#[test]
fn test_alignment() {
    let mut t = AlignmentTest::default();
    t.price = QuoteAtomsPerBaseAtom::from_mantissa_and_exponent_(u32::MAX, 0);
    let mut s = t.clone();
    t.price = s.price.clone();
    let q = t
        .price
        .checked_base_for_quote(QuoteAtoms::new(u32::MAX as u64), true)
        .unwrap();
    t._pad = q.as_u64();
    s._pad = s.price.checked_quote_for_base(q, true).unwrap().as_u64();

    println!("s:{s:?} t:{t:?}");
}

#[test]
fn test_print() {
    println!("{}", BaseAtoms::new(1));
    println!("{}", QuoteAtoms::new(2));
    println!(
        "{}",
        QuoteAtomsPerBaseAtom {
            inner: u128_to_u64_slice(123 * D18 / 100),
        }
    );
}

#[test]
fn test_debug() {
    println!("{:?}", BaseAtoms::new(1));
    println!("{:?}", QuoteAtoms::new(2));
    println!(
        "{:?}",
        QuoteAtomsPerBaseAtom {
            inner: u128_to_u64_slice(123 * D18 / 100),
        }
    );
}

#[cfg(test)]
mod price_ordering_tests {
    use super::*;

    /// The word wise comparison in `Ord for QuoteAtomsPerBaseAtom` has to
    /// agree with comparing the u128 it stands for, including across the
    /// 64 bit boundary where only the high word separates two prices.
    #[test]
    fn word_wise_price_order_matches_u128() {
        let interesting: [u128; 14] = [
            0,
            1,
            2,
            u64::MAX as u128 - 1,
            u64::MAX as u128,
            u64::MAX as u128 + 1,
            u64::MAX as u128 + 2,
            1u128 << 64,
            (1u128 << 64) | 1,
            (1u128 << 64) | (u64::MAX as u128),
            2u128 << 64,
            u128::MAX - 1,
            u128::MAX,
            D18,
        ];
        for left in interesting.iter() {
            for right in interesting.iter() {
                let a: QuoteAtomsPerBaseAtom = QuoteAtomsPerBaseAtom {
                    inner: u128_to_u64_slice(*left),
                };
                let b: QuoteAtomsPerBaseAtom = QuoteAtomsPerBaseAtom {
                    inner: u128_to_u64_slice(*right),
                };
                assert_eq!(
                    a.cmp(&b),
                    left.cmp(right),
                    "comparing {left} against {right}"
                );
                assert_eq!(a == b, left == right, "equality of {left} and {right}");
            }
        }
    }
}

#[cfg(test)]
mod word_split_tests {
    use super::*;

    /// The shift based split has to be the same little endian split the byte
    /// reinterpretation produced, in both directions, or every stored price
    /// changes meaning.
    #[test]
    fn split_and_join_round_trip() {
        let interesting: [u128; 10] = [
            0,
            1,
            u64::MAX as u128,
            u64::MAX as u128 + 1,
            1u128 << 64,
            (1u128 << 64) | 0xdead_beef,
            u128::MAX,
            D18,
            D18 * 1_000,
            0x0123_4567_89ab_cdef_fedc_ba98_7654_3210,
        ];
        for value in interesting.iter() {
            let words: [u64; 2] = u128_to_u64_slice(*value);
            assert_eq!(words[0], *value as u64, "low word of {value}");
            assert_eq!(words[1], (*value >> 64) as u64, "high word of {value}");
            assert_eq!(u64_slice_to_u128(words), *value, "round trip of {value}");
            // What the pointer reinterpretation did, on a little endian target.
            let reinterpreted: [u64; 2] = unsafe {
                let ptr: *const u128 = value;
                *ptr.cast::<[u64; 2]>()
            };
            assert_eq!(words, reinterpreted, "byte order for {value}");
        }
    }
}
