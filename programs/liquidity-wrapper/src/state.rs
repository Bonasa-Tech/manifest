use bytemuck::{Pod, Zeroable};
use manifest::state::OrderType;
use pinocchio::error::ProgramError;
use solana_program::pubkey::Pubkey;
use static_assertions::const_assert_eq;

/// First 8 bytes of every position account. Chosen by hand, not derived: the
/// ASCII tag "mfxposn" (Manifest position) followed by the layout version
/// digit, so an account dump starts with the readable bytes `mfxposn0`. Bump
/// the digit whenever the [`Position`] layout changes, so accounts of an
/// older layout fail the discriminant check instead of being misread.
pub const POSITION_DISCRIMINANT: u64 = u64::from_le_bytes(*b"mfxposn0");

/// How far the creation time named in the PDA seeds may be from the cluster
/// clock. The client picks the time before signing, so it has to allow for the
/// transaction's lifetime and for clock skew either way.
pub const MAX_CREATED_AT_DRIFT_SECONDS: i64 = 300;

/// Upper bound on the ladder stored after the header.
pub const MAX_LADDER_BYTES: usize = 1024;
/// Upper bound on the orders one ladder describes.
pub const MAX_TOTAL_ORDERS: usize = 1024;

pub const POSITION_SEED: &[u8] = b"position";
/// Seeds of the position's trader: [TRADER_SEED, position]. A system account
/// without data that the program signs for; it holds the position's seat on
/// the market and its two token accounts.
pub const TRADER_SEED: &[u8] = b"trader";

/// A price in quote tokens per base token, `mantissa · 10^exponent`, in
/// Manifest's own format: it keeps its digits however cheap or dear the
/// token, and does not depend on either mint's decimals. Zero (a zero
/// mantissa) only where none is set.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct Price {
    pub mantissa: u32,
    pub exponent: i8,
    pub _padding: [u8; 3],
}

/// Exponents a price may carry: far beyond any token's, and small enough
/// that the ladder arithmetic cannot overflow on them.
pub const PRICE_EXPONENTS: core::ops::RangeInclusive<i8> = -40..=20;
/// A price in instruction data: mantissa u32, exponent i8, little-endian.
pub const PRICE_BYTES: usize = 5;

impl Price {
    pub const fn new(mantissa: u32, exponent: i8) -> Self {
        Price {
            mantissa,
            exponent,
            _padding: [0; 3],
        }
    }

    pub fn is_set(&self) -> bool {
        self.mantissa != 0
    }

    /// A price from instruction data; it must be set and its exponent in
    /// range.
    pub fn read(bytes: &[u8]) -> Result<Self, ProgramError> {
        Price::read_unchecked(bytes).checked()
    }

    /// A price from instruction data as it stands, for when it may go unused.
    pub fn read_unchecked(bytes: &[u8]) -> Self {
        Price::new(
            u32::from_le_bytes(bytes[..4].try_into().unwrap()),
            bytes[4] as i8,
        )
    }

    /// The price, if it is set and its exponent in range.
    pub fn checked(self) -> Result<Self, ProgramError> {
        if !self.is_set() || !PRICE_EXPONENTS.contains(&self.exponent) {
            return Err(ProgramError::InvalidArgument);
        }
        Ok(self)
    }

    pub fn to_bytes(&self) -> [u8; PRICE_BYTES] {
        let mut out = [0; PRICE_BYTES];
        out[..4].copy_from_slice(&self.mantissa.to_le_bytes());
        out[4] = self.exponent as u8;
        out
    }
}

/// One balance snapshot.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct Snapshot {
    pub base_atoms: u64,
    pub quote_atoms: u64,
    pub price: Price,
}

/// Fixed header of a position account. `ladder_len` bytes of the ladder
/// follow it, then one bit per order, set once that order went out.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct Position {
    pub discriminant: u64,
    pub owner: Pubkey,
    pub market: Pubkey,
    pub created_at: u32,
    /// 0 while the position is open.
    pub closed_at: u32,
    /// What placing the ladder took from the owner so far, at the opening
    /// price. Grows with every batch.
    pub created_with: Snapshot,
    /// What closing handed back to the owner, at the closing price, which
    /// the first CancelOrders or ClosePosition records (nonzero once
    /// closing began). Grows with every ClosePosition after the first.
    pub closed_with: Snapshot,
    pub total_orders: u16,
    /// Was the placed count; the bitmap after the ladder holds it.
    pub _reserved: u16,
    pub ladder_len: u16,
    pub bump: u8,
    pub trader_bump: u8,
}
pub const POSITION_HEADER_SIZE: usize = 136;
const_assert_eq!(core::mem::size_of::<Position>(), POSITION_HEADER_SIZE);

impl Position {
    pub fn is_closed(&self) -> bool {
        self.closed_at != 0
    }

    /// A CancelOrders or ClosePosition recorded the closing price.
    pub fn is_closing(&self) -> bool {
        self.closed_with.price.is_set()
    }
}

pub const fn placed_bitmap_len(total_orders: usize) -> usize {
    total_orders.div_ceil(8)
}

pub fn get_position_address(owner: &Pubkey, market: &Pubkey, created_at: u32) -> (Pubkey, u8) {
    Pubkey::find_program_address(
        &[
            POSITION_SEED,
            owner.as_ref(),
            market.as_ref(),
            &created_at.to_le_bytes(),
        ],
        &crate::ID,
    )
}

pub fn get_trader_address(position: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[TRADER_SEED, position.as_ref()], &crate::ID)
}

// ───────────────────────────── ladder ─────────────────────────────
//
// The ladder is a list of bands, each spreading `levels` orders evenly over
// [lo, hi] around the opening price. Order k is level k counted through
// the bands in order. The client (manifest-app lib/spreads/ladder.ts)
// computes the same orders with the same integer arithmetic to preview and to
// pick which ones to place.
//
// A band's size and reverse spread each run in a straight line from the value
// at its lowest level to the value at its highest, see `lerp`; a flat band
// gives both ends the same. That shapes a ladder the way a market maker
// tunes one: sizes that taper away from the price (a bid band's sizes rise
// towards hi, an ask band's fall), spreads that widen away from it (the
// other way round), and several bands for any other curve.
//
//   header: version u8 (= 2), band count u8, 2 reserved bytes (= 0)
//   band:   lo i16, hi i16, levels u8, flags u8, spread_lo u16, spread_hi u16,
//           size_lo_quote_atoms u64, size_hi_quote_atoms u64
//
// A band's flags choose between two settings each:
// - BAND_TIGHT: spreads in 1e-8 (up to 6.5535 bps), placed as ReverseTight.
//   Without it spreads are in tenths of a basis point (up to 6553.5 bps),
//   placed as ReverseTight below 6.6 bps and as Reverse from there.
// - BAND_FINE: edges in hundredths of a basis point (up to ±327.67 bps).
//   Without it edges are in basis points.
//
// A band without flags reads as bands did before there were any: then
// levels was a u16, and as one of up to 255 levels it is the same bytes.

pub const LADDER_VERSION: u8 = 2;
const LADDER_HEADER_BYTES: usize = 4;
const BAND_BYTES: usize = 26;

/// Band flag: spreads in 1e-8, placed as ReverseTight.
pub const BAND_TIGHT: u8 = 1;
/// Band flag: edges in hundredths of a basis point.
pub const BAND_FINE: u8 = 2;
/// Below this many tenths of a basis point a band without BAND_TIGHT places
/// ReverseTight, its spread scaled to 1e-8.
const TIGHT_BELOW_E1: u16 = 66;

/// Scale of `rel_e8`, an order's distance from the opening price.
const REL_ONE: i128 = 100_000_000;
const REL_ONE_EXP: i32 = 8;
/// Manifest's smallest price exponent. Also the largest power of ten a
/// band's size (a u64) is scaled up by on its way to base atoms, which keeps
/// the product inside an i128.
const MIN_PRICE_EXP: i32 = -18;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Band {
    /// Edges around the opening price, in basis points or, `fine`, in
    /// hundredths of one.
    pub lo: i16,
    pub hi: i16,
    pub levels: u8,
    /// Spreads in 1e-8, placed as ReverseTight; else in tenths of a basis
    /// point.
    pub tight: bool,
    /// Edges in hundredths of a basis point; else in basis points.
    pub fine: bool,
    /// Reverse spread of the lowest and of the highest level.
    pub spread_lo: u16,
    pub spread_hi: u16,
    /// Size of the lowest and of the highest level, in quote atoms.
    pub size_lo_quote_atoms: u64,
    pub size_hi_quote_atoms: u64,
}

impl Band {
    /// 1e-8 per unit of `lo` and `hi`.
    fn edge_e8(&self) -> i64 {
        if self.fine {
            100
        } else {
            10_000
        }
    }

    /// The order type and spread, in that type's unit, of level `i`.
    fn spread(&self, i: usize) -> (OrderType, u16) {
        let s = lerp(self.spread_lo as u64, self.spread_hi as u64, i, self.levels) as u16;
        if self.tight {
            (OrderType::ReverseTight, s)
        } else if s < TIGHT_BELOW_E1 {
            (OrderType::ReverseTight, s * 1000)
        } else {
            (OrderType::Reverse, s)
        }
    }
}

/// Level `i`'s share of a value that runs in a straight line from `lo` at a
/// band's lowest level to `hi` at its highest, rounded towards `lo`. A band
/// of one level takes `lo`.
fn lerp(lo: u64, hi: u64, i: usize, levels: u8) -> u64 {
    if levels <= 1 {
        return lo;
    }
    let step = |d: u64| (d as u128 * i as u128 / (levels as u128 - 1)) as u64;
    if hi >= lo {
        lo + step(hi - lo)
    } else {
        lo - step(lo - hi)
    }
}

pub struct Ladder<'a> {
    bytes: &'a [u8],
}

impl<'a> Ladder<'a> {
    /// Checks the encoding and every band, so later reads cannot fail; the
    /// ladder and how many orders it describes.
    pub fn parse(bytes: &'a [u8]) -> Result<(Self, usize), ProgramError> {
        // Reserved bytes and flags this program does not know are refused,
        // so that they can mean something later.
        if bytes.len() < LADDER_HEADER_BYTES
            || bytes[0] != LADDER_VERSION
            || bytes[2] != 0
            || bytes[3] != 0
        {
            return Err(ProgramError::InvalidInstructionData);
        }
        let n = bytes[1] as usize;
        if bytes.len() != LADDER_HEADER_BYTES + n * BAND_BYTES || n == 0 {
            return Err(ProgramError::InvalidInstructionData);
        }
        let ladder = Ladder { bytes };
        let mut total: usize = 0;
        for i in 0..n {
            let b = ladder.band(i);
            // Every price stays above zero: lo > -100%.
            // Spreads above zero at both ends are above zero in between.
            if b.levels == 0
                || b.hi <= b.lo
                || b.lo as i64 * b.edge_e8() <= -(REL_ONE as i64)
                || b.spread_lo == 0
                || b.spread_hi == 0
                || ladder.band_bytes(i)[5] & !(BAND_TIGHT | BAND_FINE) != 0
            {
                return Err(ProgramError::InvalidInstructionData);
            }
            total += b.levels as usize;
        }
        if total > MAX_TOTAL_ORDERS {
            return Err(ProgramError::InvalidInstructionData);
        }
        Ok((ladder, total))
    }

    /// A ladder that already passed `parse`, as a position stores it.
    pub fn checked(bytes: &'a [u8]) -> Self {
        Ladder { bytes }
    }

    pub fn band_count(&self) -> usize {
        self.bytes[1] as usize
    }

    fn band_bytes(&self, i: usize) -> &[u8] {
        &self.bytes[LADDER_HEADER_BYTES + i * BAND_BYTES..][..BAND_BYTES]
    }

    pub fn band(&self, i: usize) -> Band {
        let b = self.band_bytes(i);
        Band {
            lo: i16::from_le_bytes([b[0], b[1]]),
            hi: i16::from_le_bytes([b[2], b[3]]),
            levels: b[4],
            tight: b[5] & BAND_TIGHT != 0,
            fine: b[5] & BAND_FINE != 0,
            spread_lo: u16::from_le_bytes([b[6], b[7]]),
            spread_hi: u16::from_le_bytes([b[8], b[9]]),
            size_lo_quote_atoms: u64::from_le_bytes(b[10..18].try_into().unwrap()),
            size_hi_quote_atoms: u64::from_le_bytes(b[18..26].try_into().unwrap()),
        }
    }

    /// Fails when any order around `price` is one Manifest cannot take.
    /// Within a band prices rise with the level, and the price exponent with
    /// them. The size runs in a straight line between the two ends, so it is
    /// largest at one of them, and so is the base amount, a straight line
    /// over a straight line; so each band's lowest and highest level are its
    /// extremes.
    pub fn check_orders(
        &self,
        price: Price,
        base_decimals: u8,
        quote_decimals: u8,
    ) -> Result<(), ProgramError> {
        for i in 0..self.band_count() {
            let b = self.band(i);
            level_order(&b, 0, price, base_decimals, quote_decimals)?;
            level_order(
                &b,
                b.levels as i128 - 1,
                price,
                base_decimals,
                quote_decimals,
            )?;
        }
        Ok(())
    }

    /// Order `k` around `price`, None when it rounds to nothing (no
    /// distance from the price, or too small for one base atom).
    pub fn order(
        &self,
        k: usize,
        price: Price,
        base_decimals: u8,
        quote_decimals: u8,
    ) -> Result<Option<LadderOrder>, ProgramError> {
        let mut k = k;
        for i in 0..self.band_count() {
            let b = self.band(i);
            if k >= b.levels as usize {
                k -= b.levels as usize;
                continue;
            }
            return level_order(&b, k as i128, price, base_decimals, quote_decimals);
        }
        Err(ProgramError::InvalidArgument)
    }

    /// Fails unless, on each side of the opening price, no placed order is
    /// farther from it than an unplaced one. Placing nearest first keeps the
    /// position from trading with itself: an order that fills flips to the
    /// other side by its spread, so it stays between the position's
    /// outermost bid and ask, and every later order goes out beyond those.
    /// Levels at the opening price, which place nothing, are on neither side.
    pub fn check_nearest_first(&self, placed: &[u8]) -> Result<(), ProgramError> {
        let is_placed = |k: usize| placed[k / 8] & (1 << (k % 8)) != 0;
        // Per side, the farthest placed and the nearest unplaced distance.
        let mut bids = (0u64, u64::MAX);
        let mut asks = (0u64, u64::MAX);
        let mut first = 0;
        for i in 0..self.band_count() {
            let b = self.band(i);
            let levels = b.levels as usize;
            // Levels rise in price: bids, perhaps one at the opening price,
            // then asks.
            let bid_levels = partition_point(levels, |l| level_rel_e8(&b, l) < 0);
            let ask_from = if bid_levels < levels && level_rel_e8(&b, bid_levels) == 0 {
                bid_levels + 1
            } else {
                bid_levels
            };
            // Bids nearest first from the top, asks from the bottom.
            let placed_here = |l: usize| is_placed(first + l);
            for (side, (last_placed, first_unplaced)) in [
                (&mut bids, frontier((0..bid_levels).rev(), placed_here)?),
                (&mut asks, frontier(ask_from..levels, placed_here)?),
            ] {
                if let Some(l) = last_placed {
                    side.0 = side.0.max(level_rel_e8(&b, l).unsigned_abs());
                }
                if let Some(l) = first_unplaced {
                    side.1 = side.1.min(level_rel_e8(&b, l).unsigned_abs());
                }
            }
            first += levels;
        }
        if bids.0 > bids.1 || asks.0 > asks.1 {
            return Err(ProgramError::Custom(ERROR_NOT_NEAREST_FIRST));
        }
        Ok(())
    }
}

/// PlaceOrders fails with this when an order would go out before a nearer
/// one of its side, see `Ladder::check_nearest_first`.
pub const ERROR_NOT_NEAREST_FIRST: u32 = 1002;

/// Along one side's levels of a band, nearest first: the last placed and the
/// first unplaced level. Fails when a placed level follows an unplaced one.
fn frontier(
    mut near: impl Iterator<Item = usize>,
    is_placed: impl Fn(usize) -> bool,
) -> Result<(Option<usize>, Option<usize>), ProgramError> {
    let mut last_placed = None;
    for l in near.by_ref() {
        if !is_placed(l) {
            if near.any(&is_placed) {
                return Err(ProgramError::Custom(ERROR_NOT_NEAREST_FIRST));
            }
            return Ok((last_placed, Some(l)));
        }
        last_placed = Some(l);
    }
    Ok((last_placed, None))
}

/// The first of `0..n` for which `pred` is false, `pred` true on a prefix.
fn partition_point(n: usize, pred: impl Fn(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if pred(mid) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

/// Level `i`'s centre relative to the opening price, in 1e-8: lo + (i + ½) ·
/// width / levels. Fits an i64 (at most about 3.3e8 · 2^9), and rises with
/// the level.
fn level_rel_e8(b: &Band, i: usize) -> i64 {
    let lo = b.lo as i64 * b.edge_e8();
    let width = (b.hi as i64 - b.lo as i64) * b.edge_e8();
    lo + (2 * i as i64 + 1) * width / (2 * b.levels as i64)
}

/// One order as Manifest takes it: quote atoms per base atom is
/// `price_mantissa * 10^price_exponent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LadderOrder {
    pub is_bid: bool,
    pub base_atoms: u64,
    pub price_mantissa: u32,
    pub price_exponent: i8,
    /// Quote atoms a bid locks: base × price, rounded up as Manifest does.
    pub quote_atoms: u64,
    /// Reverse or ReverseTight, with its spread in that type's unit.
    pub order_type: OrderType,
    pub spread: u16,
    /// Distance from the opening price, in 1e-8 of it.
    pub distance_e8: u64,
}

fn pow10(e: u32) -> Result<i128, ProgramError> {
    10i128
        .checked_pow(e)
        .ok_or(ProgramError::ArithmeticOverflow)
}

fn level_order(
    b: &Band,
    i: i128,
    price: Price,
    base_decimals: u8,
    quote_decimals: u8,
) -> Result<Option<LadderOrder>, ProgramError> {
    let overflow = || ProgramError::ArithmeticOverflow;
    let rel_e8 = level_rel_e8(b, i as usize) as i128;
    // Quote atoms per base atom at the level: p · 10^x, with p = mantissa ·
    // (1 + rel) · 1e8, above zero as lo > -100%.
    let mut p = price.mantissa as i128 * (REL_ONE + rel_e8);
    if p <= 0 {
        return Err(ProgramError::InvalidArgument);
    }
    let mut x = price.exponent as i32 - REL_ONE_EXP + quote_decimals as i32 - base_decimals as i32;
    // Base atoms are size · 10^-x / p: a price far below one quote atom per
    // base atom gives up digits of p, never more than it has.
    while x < MIN_PRICE_EXP {
        p /= 10;
        x += 1;
    }
    if p == 0 {
        return Err(ProgramError::InvalidArgument);
    }
    // Base atoms worth the level's size at the level's price.
    let size = lerp(
        b.size_lo_quote_atoms,
        b.size_hi_quote_atoms,
        i as usize,
        b.levels,
    ) as i128;
    let base_atoms = if x <= 0 {
        size.checked_mul(pow10((-x) as u32)?).ok_or_else(overflow)? / p
    } else {
        size / p.checked_mul(pow10(x as u32)?).ok_or_else(overflow)?
    };
    // Manifest takes a u32 mantissa and exponents from MIN_PRICE_EXP, which
    // x is already at or above, to 0 (ReverseTight's largest); the digits
    // beyond round down.
    let (mut mantissa, mut exponent) = (p, x);
    while mantissa > u32::MAX as i128 {
        mantissa /= 10;
        exponent += 1;
    }
    if exponent > 0 || mantissa == 0 {
        return Err(ProgramError::InvalidArgument);
    }
    let base_atoms: u64 = base_atoms.try_into().map_err(|_| overflow())?;
    let scale = pow10((-exponent) as u32)?;
    let quote_atoms: u64 = ((base_atoms as i128 * mantissa + scale - 1) / scale)
        .try_into()
        .map_err(|_| overflow())?;
    // Checked as if it were an order even when it rounds to nothing, so that
    // a band's extreme levels still bound the ones next to them.
    if rel_e8 == 0 || base_atoms == 0 {
        return Ok(None);
    }
    let (order_type, spread) = b.spread(i as usize);
    Ok(Some(LadderOrder {
        is_bid: rel_e8 < 0,
        base_atoms,
        price_mantissa: mantissa as u32,
        price_exponent: exponent as i8,
        quote_atoms,
        order_type,
        spread,
        distance_e8: rel_e8.unsigned_abs() as u64,
    }))
}
