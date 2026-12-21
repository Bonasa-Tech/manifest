use crate::validation::AccountViewExt;
use pinocchio::{error::ProgramError, ProgramResult};
#[cfg(feature = "certora")]
use {crate::certora::hooks::*, hook_macro::cvt_hook_end, nondet::nondet};

use bytemuck::{Pod, Zeroable};
use hypertree::{
    get_helper, get_mut_helper, is_not_nil, trace, DataIndex, FreeList, FreeListNode, Get, PodBool,
    RBNode, NIL,
};
#[cfg(not(feature = "certora"))]
use hypertree::{
    HyperTreeReadOperations, HyperTreeValueIteratorTrait, HyperTreeWriteOperations, LookupStep,
    RedBlackTree, RedBlackTreeReadOnly,
};
use shank::ShankType;
use solana_program::pubkey::Pubkey;
use static_assertions::const_assert_eq;
use std::{collections::HashSet, mem::size_of};

use crate::{
    logs::{emit_stack, FillLog},
    program::{batch_update::MarketDataTreeNodeType, ManifestError},
    quantities::{BaseAtoms, GlobalAtoms, QuoteAtoms, QuoteAtomsPerBaseAtom, WrapperU64},
    require,
    state::{
        utils::{
            assert_can_take, remove_from_global, transfer_global_tokens,
            try_to_reduce_global_tokens,
        },
        OrderType,
    },
    validation::{
        get_vault_address, loaders::GlobalTradeAccounts, ManifestAccount, MintAccountInfo,
    },
};

use super::{
    claimed_seat::ClaimedSeat,
    constants::{MARKET_BLOCK_SIZE, MARKET_FIXED_SIZE},
    order_type_can_rest,
    utils::{
        assert_already_has_seat, assert_not_already_expired, can_back_order, get_now_slot,
        try_to_add_to_global,
    },
    DerefOrBorrow, DerefOrBorrowMut, DynamicAccount, RestingOrder, MARKET_FIXED_DISCRIMINANT,
    MARKET_FREE_LIST_BLOCK_SIZE, NO_EXPIRATION_LAST_VALID_SLOT,
};

#[path = "market_helpers.rs"]
pub mod market_helpers;
use market_helpers::*;

#[path = "cvt_munge.rs"]
#[cfg(feature = "certora")]
mod cvt_munge;
#[cfg(feature = "certora")]
pub use cvt_munge::*;

#[cfg(not(feature = "certora"))]
mod helpers {
    use super::*;
    /// Read a `RBNode<ClaimedSeat>` in an array of data at a given index.
    pub fn get_helper_seat(data: &[u8], index: DataIndex) -> &RBNode<ClaimedSeat> {
        get_helper::<RBNode<ClaimedSeat>>(data, index)
    }
    /// Read a `RBNode<ClaimedSeat>` in an array of data at a given index.
    pub fn get_mut_helper_seat(data: &mut [u8], index: DataIndex) -> &mut RBNode<ClaimedSeat> {
        get_mut_helper::<RBNode<ClaimedSeat>>(data, index)
    }

    pub fn get_helper_order(data: &[u8], index: DataIndex) -> &RBNode<RestingOrder> {
        get_helper::<RBNode<RestingOrder>>(data, index)
    }
    pub fn get_mut_helper_order(data: &mut [u8], index: DataIndex) -> &mut RBNode<RestingOrder> {
        get_mut_helper::<RBNode<RestingOrder>>(data, index)
    }

    pub fn get_helper_bid_order(data: &[u8], index: DataIndex) -> &RBNode<RestingOrder> {
        get_helper::<RBNode<RestingOrder>>(data, index)
    }
    pub fn get_mut_helper_bid_order(
        data: &mut [u8],
        index: DataIndex,
    ) -> &mut RBNode<RestingOrder> {
        get_mut_helper::<RBNode<RestingOrder>>(data, index)
    }

    pub fn get_helper_ask_order(data: &[u8], index: DataIndex) -> &RBNode<RestingOrder> {
        get_helper::<RBNode<RestingOrder>>(data, index)
    }
    pub fn get_mut_helper_ask_order(
        data: &mut [u8],
        index: DataIndex,
    ) -> &mut RBNode<RestingOrder> {
        get_mut_helper::<RBNode<RestingOrder>>(data, index)
    }
}

#[cfg(not(feature = "certora"))]
pub use helpers::*;

#[derive(Clone)]
pub struct AddOrderToMarketArgs<'a> {
    /// Only read when a fill is logged, so it is borrowed rather than copied
    /// into the arguments of every order placed.
    pub market: &'a Pubkey,
    pub trader_index: DataIndex,
    pub num_base_atoms: BaseAtoms,
    pub price: QuoteAtomsPerBaseAtom,
    pub is_bid: bool,
    pub last_valid_slot: u32,
    pub order_type: OrderType,
    pub global_trade_accounts_opts: &'a [Option<GlobalTradeAccounts<'a>>; 2],
    pub current_slot: Option<u32>,
}

pub struct AddOrderToMarketResult {
    pub order_sequence_number: u64,
    pub order_index: DataIndex,
    pub base_atoms_traded: BaseAtoms,
    pub quote_atoms_traded: QuoteAtoms,
}

#[repr(C, packed)]
#[derive(Default, Copy, Clone, Pod, Zeroable)]
pub struct MarketUnusedFreeListPadding {
    _padding: [u64; 9],
    _padding2: [u8; 4],
}
// 4 bytes are for the free list, rest is payload.
const_assert_eq!(
    size_of::<MarketUnusedFreeListPadding>(),
    MARKET_FREE_LIST_BLOCK_SIZE
);
// Does not need to align to word boundaries because does not deserialize.

#[repr(C)]
#[derive(Default, Copy, Clone, Zeroable, Pod, ShankType)]
pub struct MarketFixed {
    /// Discriminant for identifying this type of account.
    pub discriminant: u64,

    /// Version
    version: u8,
    base_mint_decimals: u8,
    quote_mint_decimals: u8,
    base_vault_bump: u8,
    quote_vault_bump: u8,
    _padding1: [u8; 3],

    /// Base mint
    base_mint: Pubkey,
    /// Quote mint
    quote_mint: Pubkey,

    /// Base vault
    base_vault: Pubkey,
    /// Quote vault
    quote_vault: Pubkey,

    /// The sequence number of the next order.
    order_sequence_number: u64,

    /// Num bytes allocated as RestingOrder or ClaimedSeat or FreeList. Does not
    /// include the fixed bytes.
    num_bytes_allocated: u32,

    /// Red-black tree root representing the bids in the order book.
    bids_root_index: DataIndex,
    bids_best_index: DataIndex,

    /// Red-black tree root representing the asks in the order book.
    asks_root_index: DataIndex,
    asks_best_index: DataIndex,

    /// Red-black tree root representing the seats
    claimed_seats_root_index: DataIndex,

    /// LinkedList representing all free blocks that could be used for ClaimedSeats or RestingOrders
    free_list_head_index: DataIndex,

    _padding2: [u32; 1],

    /// Quote volume traded over lifetime, can overflow. This is for
    /// informational and monitoring purposes only. This is not guaranteed to
    /// be maintained. It does not secure any value in manifest.
    /// Use at your own risk.
    quote_volume: QuoteAtoms,

    // These are not included in the normal usage because they are informational
    // only and not worth the CU.
    #[cfg(feature = "certora")]
    /// Base tokens reserved for seats
    withdrawable_base_atoms: BaseAtoms,
    #[cfg(feature = "certora")]
    /// Quote tokens reserved for seats
    withdrawable_quote_atoms: QuoteAtoms,
    #[cfg(feature = "certora")]
    /// Base tokens reserved for non-global orders
    pub orderbook_base_atoms: BaseAtoms,
    #[cfg(feature = "certora")]
    /// Quote tokens reserved for non-global orders
    pub orderbook_quote_atoms: QuoteAtoms,
    #[cfg(feature = "certora")]
    _padding3: [u64; 4],

    /// Canonical global account for the base mint, cached so that validating
    /// the global accounts on a trade is a key compare instead of a PDA
    /// search. All zero on markets created before this field existed (it was
    /// padding) until their first global batch update or swap derives and
    /// stores it.
    ///
    /// Neither this nor `quote_global` exists in the `certora` build. This
    /// struct is 256 bytes either way, and that build already spends these
    /// same 64 bytes on the informational atom totals below, which the specs
    /// reason about. Verification therefore derives the address on every
    /// check rather than reading a cache, which is also what lets the prover
    /// state the property directly; see `verify_market_global`. Everything
    /// else that touches these two fields is gated for the same reason.
    #[cfg(not(feature = "certora"))]
    base_global: Pubkey,
    /// Canonical global account for the quote mint, see `base_global`.
    #[cfg(not(feature = "certora"))]
    quote_global: Pubkey,
}
const_assert_eq!(
    size_of::<MarketFixed>(),
    8 +   // discriminant
    1 +   // version
    1 +   // base_mint_decimals
    1 +   // quote_mint_decimals
    1 +   // base_vault_bump
    1 +   // quote_vault_bump
    3 +   // padding
    32 +  // base_mint
    32 +  // quote_mint
    32 +  // base_vault
    32 +  // quote_vault
    8 +   // order_sequence_number
    4 +   // num_bytes_allocated
    4 +   // bids_root_index
    4 +   // bids_best_index
    4 +   // asks_root_index
    4 +   // asks_best_index
    4 +   // claimed_seats_root_index
    4 +   // claimed_seats_best_index
    4 +   // free_list_head_index
    8 +   // padding2
    32 +  // base_global
    32 // quote_global
);
const_assert_eq!(size_of::<MarketFixed>(), MARKET_FIXED_SIZE);
const_assert_eq!(size_of::<MarketFixed>() % 8, 0);
unsafe impl Get for MarketFixed {}

impl MarketFixed {
    pub fn new_empty(
        base_mint: &MintAccountInfo,
        quote_mint: &MintAccountInfo,
        market_key: &Pubkey,
    ) -> Self {
        let (base_vault, base_vault_bump) = get_vault_address(market_key, base_mint.info.pubkey());
        let (quote_vault, quote_vault_bump) =
            get_vault_address(market_key, quote_mint.info.pubkey());
        Self::new_empty_with_vaults(
            base_mint,
            quote_mint,
            base_vault,
            base_vault_bump,
            quote_vault,
            quote_vault_bump,
        )
    }

    /// Like `new_empty` for a caller that has already derived the vault PDAs.
    /// The global account cache starts empty, see `set_base_global`.
    pub fn new_empty_with_vaults(
        base_mint: &MintAccountInfo,
        quote_mint: &MintAccountInfo,
        base_vault: Pubkey,
        base_vault_bump: u8,
        quote_vault: Pubkey,
        quote_vault_bump: u8,
    ) -> Self {
        Self::new_empty_from_mint_parts(
            base_mint.info.pubkey(),
            base_mint.mint.decimals,
            quote_mint.info.pubkey(),
            quote_mint.mint.decimals,
            base_vault,
            base_vault_bump,
            quote_vault,
            quote_vault_bump,
        )
    }

    /// The same, from what it actually reads off the mints: their addresses
    /// and decimals. Callers holding an account for each use the wrapper
    /// above; tests and anything else describing a market without one use
    /// this, since the runtime's account type cannot be built off chain.
    #[allow(clippy::too_many_arguments)]
    pub fn new_empty_from_mint_parts(
        base_mint: &Pubkey,
        base_mint_decimals: u8,
        quote_mint: &Pubkey,
        quote_mint_decimals: u8,
        base_vault: Pubkey,
        base_vault_bump: u8,
        quote_vault: Pubkey,
        quote_vault_bump: u8,
    ) -> Self {
        MarketFixed {
            discriminant: MARKET_FIXED_DISCRIMINANT,
            version: 0,
            base_mint_decimals,
            quote_mint_decimals,
            base_vault_bump,
            quote_vault_bump,
            _padding1: [0; 3],
            base_mint: *base_mint,
            quote_mint: *quote_mint,
            base_vault,
            quote_vault,
            order_sequence_number: 0,
            num_bytes_allocated: 0,
            bids_root_index: NIL,
            bids_best_index: NIL,
            asks_root_index: NIL,
            asks_best_index: NIL,
            claimed_seats_root_index: NIL,
            #[cfg(not(feature = "certora"))]
            free_list_head_index: NIL,
            #[cfg(feature = "certora")]
            // non NIL
            free_list_head_index: 0,
            _padding2: [0; 1],
            quote_volume: QuoteAtoms::ZERO,
            // The global cache does not exist under certora, see the field
            // definitions; that build fills the same bytes with the totals
            // below instead.
            #[cfg(not(feature = "certora"))]
            base_global: Pubkey::default(),
            #[cfg(not(feature = "certora"))]
            quote_global: Pubkey::default(),
            #[cfg(feature = "certora")]
            withdrawable_base_atoms: BaseAtoms::new(0),
            #[cfg(feature = "certora")]
            withdrawable_quote_atoms: QuoteAtoms::new(0),
            #[cfg(feature = "certora")]
            orderbook_base_atoms: BaseAtoms::new(0),
            #[cfg(feature = "certora")]
            orderbook_quote_atoms: QuoteAtoms::new(0),
            #[cfg(feature = "certora")]
            _padding3: [0; 4],
        }
    }

    #[cfg(feature = "certora")]
    /** All fields are set to nondeterministic values except indexes to the tree **/
    pub fn new_nondet() -> Self {
        let claimed_seats_root_index = nondet();
        cvt::cvt_assume!(claimed_seats_root_index == NIL);
        MarketFixed {
            discriminant: MARKET_FIXED_DISCRIMINANT,
            version: 0,
            base_mint_decimals: nondet(),
            quote_mint_decimals: nondet(),
            base_vault_bump: nondet(),
            quote_vault_bump: nondet(),
            _padding1: [0; 3],
            base_mint: Pubkey::new_from_array(nondet()),
            quote_mint: Pubkey::new_from_array(nondet()),
            base_vault: Pubkey::new_from_array(nondet()),
            quote_vault: Pubkey::new_from_array(nondet()),
            order_sequence_number: nondet(),
            num_bytes_allocated: nondet(),
            bids_root_index: NIL,
            bids_best_index: NIL,
            asks_root_index: NIL,
            asks_best_index: NIL,
            claimed_seats_root_index,
            free_list_head_index: 0,
            _padding2: [0; 1],
            quote_volume: QuoteAtoms::ZERO,
            withdrawable_base_atoms: BaseAtoms::new(nondet()),
            withdrawable_quote_atoms: QuoteAtoms::new(nondet()),
            orderbook_base_atoms: BaseAtoms::new(nondet()),
            orderbook_quote_atoms: QuoteAtoms::new(nondet()),
            _padding3: [0; 4],
        }
    }

    pub fn get_base_mint(&self) -> &Pubkey {
        &self.base_mint
    }
    pub fn get_quote_mint(&self) -> &Pubkey {
        &self.quote_mint
    }
    /// Cached canonical global account for the base mint, or the default
    /// pubkey if it has not been derived for this market yet.
    ///
    /// These four accessors are gated only because the fields they read are:
    /// the `certora` build has no global cache, see `base_global`.
    #[cfg(not(feature = "certora"))]
    pub fn get_base_global(&self) -> &Pubkey {
        &self.base_global
    }
    /// Cached canonical global account for the quote mint, or the default
    /// pubkey if it has not been derived for this market yet.
    #[cfg(not(feature = "certora"))]
    pub fn get_quote_global(&self) -> &Pubkey {
        &self.quote_global
    }
    #[cfg(not(feature = "certora"))]
    pub fn set_base_global(&mut self, base_global: Pubkey) {
        self.base_global = base_global;
    }
    #[cfg(not(feature = "certora"))]
    pub fn set_quote_global(&mut self, quote_global: Pubkey) {
        self.quote_global = quote_global;
    }
    /// Sequence number the next placed order gets; increases with every
    /// order placed on the market, including ones that never rest.
    pub fn get_order_sequence_number(&self) -> u64 {
        self.order_sequence_number
    }
    pub fn get_base_vault(&self) -> &Pubkey {
        &self.base_vault
    }
    pub fn get_quote_vault(&self) -> &Pubkey {
        &self.quote_vault
    }
    pub fn get_base_mint_decimals(&self) -> u8 {
        self.base_mint_decimals
    }
    pub fn get_quote_mint_decimals(&self) -> u8 {
        self.quote_mint_decimals
    }
    pub fn get_base_vault_bump(&self) -> u8 {
        self.base_vault_bump
    }
    pub fn get_quote_vault_bump(&self) -> u8 {
        self.quote_vault_bump
    }
    pub fn get_quote_volume(&self) -> QuoteAtoms {
        self.quote_volume
    }

    // Used only in this file to construct iterator
    pub(crate) fn get_bids_root_index(&self) -> DataIndex {
        self.bids_root_index
    }
    pub(crate) fn get_asks_root_index(&self) -> DataIndex {
        self.asks_root_index
    }
    pub(crate) fn get_bids_best_index(&self) -> DataIndex {
        self.bids_best_index
    }
    pub(crate) fn get_asks_best_index(&self) -> DataIndex {
        self.asks_best_index
    }

    #[cfg(feature = "certora")]
    pub fn get_withdrawable_base_atoms(&self) -> BaseAtoms {
        self.withdrawable_base_atoms
    }
    #[cfg(feature = "certora")]
    pub fn get_withdrawable_quote_atoms(&self) -> QuoteAtoms {
        self.withdrawable_quote_atoms
    }
    #[cfg(feature = "certora")]
    pub fn get_orderbook_base_atoms(&self) -> BaseAtoms {
        self.orderbook_base_atoms
    }
    #[cfg(feature = "certora")]
    pub fn get_orderbook_quote_atoms(&self) -> QuoteAtoms {
        self.orderbook_quote_atoms
    }

    // Used in benchmark
    pub fn has_free_block(&self) -> bool {
        self.free_list_head_index != NIL
    }

    /// Validate the account-backed free list before off-chain clients follow
    /// its indices. RPC data is untrusted outside the on-chain runtime.
    pub fn validate_free_list(&self, dynamic: &[u8]) -> Result<(), &'static str> {
        let mut index = self.free_list_head_index;
        let mut seen = HashSet::new();
        while index != NIL {
            let offset = index as usize;
            let end = offset
                .checked_add(size_of::<FreeListNode<MarketUnusedFreeListPadding>>())
                .ok_or("free list offset overflow")?;
            if offset % 8 != 0 || end > dynamic.len() || !seen.insert(index) {
                return Err("invalid market free list");
            }
            let node: FreeListNode<MarketUnusedFreeListPadding> =
                hypertree::read_unaligned::<FreeListNode<MarketUnusedFreeListPadding>>(
                    &dynamic[offset..end],
                );
            index = node.get_next_index();
        }
        Ok(())
    }
}

impl ManifestAccount for MarketFixed {
    fn verify_discriminant(&self) -> ProgramResult {
        require!(
            self.discriminant == MARKET_FIXED_DISCRIMINANT,
            ProgramError::InvalidAccountData,
            "Invalid market discriminant actual: {} expected: {}",
            self.discriminant,
            MARKET_FIXED_DISCRIMINANT
        )?;
        Ok(())
    }
}

/// Fully owned Market, used in clients that can copy.
pub type MarketValue = DynamicAccount<MarketFixed, Vec<u8>>;
/// Full market reference type.
pub type MarketRef<'a> = DynamicAccount<&'a MarketFixed, &'a [u8]>;
/// Full market reference type.
pub type MarketRefMut<'a> = DynamicAccount<&'a mut MarketFixed, &'a mut [u8]>;

#[cfg(not(feature = "certora"))]
mod types {
    use super::*;
    pub type ClaimedSeatTree<'a> = RedBlackTree<'a, ClaimedSeat>;
    pub type ClaimedSeatTreeReadOnly<'a> = RedBlackTreeReadOnly<'a, ClaimedSeat>;
    pub type Bookside<'a> = RedBlackTree<'a, RestingOrder>;
    pub type BooksideReadOnly<'a> = RedBlackTreeReadOnly<'a, RestingOrder>;
}
#[cfg(not(feature = "certora"))]
pub use types::*;

#[cfg(all(feature = "certora"))]
mod cvt_mock_types {
    use super::*;
    pub type ClaimedSeatTree<'a> = CvtClaimedSeatTree<'a>;
    pub type ClaimedSeatTreeReadOnly<'a> = CvtClaimedSeatTreeReadOnly<'a>;
    pub type Bookside<'a> = CvtBookside<'a>;
    pub type BooksideReadOnly<'a> = CvtBooksideReadOnly<'a>;
}
#[cfg(feature = "certora")]
pub use cvt_mock_types::*;

// This generic impl covers MarketRef, MarketRefMut and other
// DynamicAccount variants that allow read access.
impl<Fixed: DerefOrBorrow<MarketFixed>, Dynamic: DerefOrBorrow<[u8]>>
    DynamicAccount<Fixed, Dynamic>
{
    fn borrow_market(&self) -> MarketRef<'_> {
        MarketRef {
            fixed: self.fixed.deref_or_borrow(),
            dynamic: self.dynamic.deref_or_borrow(),
        }
    }

    pub fn get_base_mint(&self) -> &Pubkey {
        let DynamicAccount { fixed, .. } = self.borrow_market();
        fixed.get_base_mint()
    }

    pub fn get_quote_mint(&self) -> &Pubkey {
        let DynamicAccount { fixed, .. } = self.borrow_market();
        fixed.get_quote_mint()
    }

    pub fn has_free_block(&self) -> bool {
        let DynamicAccount { fixed, .. } = self.borrow_market();
        let free_list_head_index: DataIndex = fixed.free_list_head_index;
        return free_list_head_index != NIL;
    }

    pub fn has_two_free_blocks(&self) -> bool {
        let DynamicAccount { fixed, dynamic } = self.borrow_market();
        let free_list_head_index: DataIndex = fixed.free_list_head_index;
        if free_list_head_index == NIL {
            return false;
        }
        let free_list_head: &FreeListNode<MarketUnusedFreeListPadding> =
            get_helper::<FreeListNode<MarketUnusedFreeListPadding>>(dynamic, free_list_head_index);
        free_list_head.has_next()
    }

    /**
    Returns None if length of the free list is larger or equal n.
    If less than n blocks are free, returns Some(n - length).
    */
    pub fn free_blocks_short_of_n(&self, mut n: u32) -> Option<u32> {
        let DynamicAccount { fixed, dynamic } = self.borrow_market();
        let mut current_index: DataIndex = fixed.free_list_head_index;

        while n > 0 {
            if current_index == NIL {
                return Some(n);
            }

            let current_node =
                get_helper::<FreeListNode<MarketUnusedFreeListPadding>>(dynamic, current_index);
            current_index = current_node.get_next_index();
            n -= 1;
        }

        if current_index == NIL {
            Some(0)
        } else {
            None
        }
    }

    pub fn impact_quote_atoms(
        &self,
        is_bid: bool,
        limit_base_atoms: BaseAtoms,
        global_trade_accounts_opts: &[Option<GlobalTradeAccounts>; 2],
    ) -> Result<QuoteAtoms, ProgramError> {
        let now_slot: u32 = get_now_slot();
        self.impact_quote_atoms_with_slot(
            is_bid,
            limit_base_atoms,
            global_trade_accounts_opts,
            now_slot,
        )
    }

    pub fn impact_quote_atoms_with_slot(
        &self,
        is_bid: bool,
        limit_base_atoms: BaseAtoms,
        global_trade_accounts_opts: &[Option<GlobalTradeAccounts>; 2],
        now_slot: u32,
    ) -> Result<QuoteAtoms, ProgramError> {
        let book: BooksideReadOnly = if is_bid {
            self.get_asks()
        } else {
            self.get_bids()
        };

        let mut total_matched_quote_atoms: QuoteAtoms = QuoteAtoms::ZERO;
        let mut remaining_base_atoms: BaseAtoms = limit_base_atoms;
        for (_, resting_order) in book.iter::<RestingOrder>() {
            // Skip expired orders
            if resting_order.is_expired(now_slot) {
                continue;
            }
            let matched_price: QuoteAtomsPerBaseAtom = resting_order.get_price();

            // Either fill the entire resting order, or only the
            // remaining_base_atoms, in which case, this is the last iteration
            let matched_base_atoms: BaseAtoms =
                resting_order.get_num_base_atoms().min(remaining_base_atoms);
            let did_fully_match_resting_order: bool =
                remaining_base_atoms >= resting_order.get_num_base_atoms();

            // Number of quote atoms matched exactly. Round in taker favor if
            // fully matching.
            let matched_quote_atoms: QuoteAtoms = matched_price.checked_quote_for_base(
                matched_base_atoms,
                is_bid != did_fully_match_resting_order,
            )?;

            // Stop walking if missing the needed global account.
            if self.is_missing_global_account(&resting_order, is_bid, global_trade_accounts_opts) {
                break;
            }

            // Skip unbacked global orders.
            if self.is_unbacked_global_order(
                &resting_order,
                is_bid,
                global_trade_accounts_opts,
                matched_base_atoms,
                matched_quote_atoms,
            )? {
                continue;
            }

            total_matched_quote_atoms =
                total_matched_quote_atoms.checked_add(matched_quote_atoms)?;

            if !did_fully_match_resting_order {
                break;
            }

            // prepare for next iteration
            remaining_base_atoms = remaining_base_atoms.checked_sub(matched_base_atoms)?;
        }

        // Note that when there are not enough orders on the market to use up or
        // to receive the desired number of base atoms, this returns just the
        // full amount on the bookside without differentiating that return.

        return Ok(total_matched_quote_atoms);
    }

    // Simplified version for certora. Those checks are actually stronger than
    // needed since it shows invariants hold on swap even when impact_base_atoms
    // returns a wrong value.
    #[cfg(feature = "certora")]
    pub fn impact_base_atoms(
        &self,
        is_bid: bool,
        limit_quote_atoms: QuoteAtoms,
        global_trade_accounts_opts: &[Option<GlobalTradeAccounts>; 2],
    ) -> Result<BaseAtoms, ProgramError> {
        crate::certora::summaries::impact_base_atoms::impact_base_atoms(
            self,
            is_bid,
            limit_quote_atoms,
            global_trade_accounts_opts,
        )
    }

    #[cfg(not(feature = "certora"))]
    pub fn impact_base_atoms(
        &self,
        is_bid: bool,
        limit_quote_atoms: QuoteAtoms,
        global_trade_accounts_opts: &[Option<GlobalTradeAccounts>; 2],
    ) -> Result<BaseAtoms, ProgramError> {
        let now_slot: u32 = get_now_slot();
        self.impact_base_atoms_with_slot(
            is_bid,
            limit_quote_atoms,
            global_trade_accounts_opts,
            now_slot,
        )
    }

    /// How many base atoms you get when you trade in limit_quote_atoms.
    #[cfg(not(feature = "certora"))]
    pub fn impact_base_atoms_with_slot(
        &self,
        is_bid: bool,
        limit_quote_atoms: QuoteAtoms,
        global_trade_accounts_opts: &[Option<GlobalTradeAccounts>; 2],
        now_slot: u32,
    ) -> Result<BaseAtoms, ProgramError> {
        let book: RedBlackTreeReadOnly<'_, RestingOrder> = if is_bid {
            self.get_asks()
        } else {
            self.get_bids()
        };

        let mut total_matched_base_atoms: BaseAtoms = BaseAtoms::ZERO;
        let mut remaining_quote_atoms: QuoteAtoms = limit_quote_atoms;

        for (_, resting_order) in book.iter::<RestingOrder>() {
            // Skip expired orders.
            if resting_order.is_expired(now_slot) {
                continue;
            }

            let matched_price: QuoteAtomsPerBaseAtom = resting_order.get_price();
            // base_atoms_limit is the number of base atoms that you get if you
            // were to trade all of the remaining quote atoms at the current
            // price. Rounding is done in the taker favor because at the limit,
            // it is a full match. So if you are checking against asks with 100
            // quote remaining against price 1.001, then the answer should be
            // 100, because the rounding is in favor of the taker. It takes 100
            // base atoms to exhaust 100 quote atoms at that price.
            //
            // A limit beyond u64::MAX base atoms (a dust-priced resting order
            // against a large remaining quote) is capped rather than
            // propagated: the min() below bounds the fill by the resting
            // order's actual size either way, and failing instead would let
            // one dust-priced resting order error every quote-denominated
            // swap on the market.
            let base_atoms_limit: BaseAtoms = matched_price
                .checked_base_for_quote(remaining_quote_atoms, !is_bid)
                .unwrap_or(BaseAtoms::new(u64::MAX));
            // Either fill the entire resting order, or only the
            // base_atoms_limit, in which case, this is the last iteration.
            let matched_base_atoms: BaseAtoms =
                resting_order.get_num_base_atoms().min(base_atoms_limit);
            let did_fully_match_resting_order: bool =
                base_atoms_limit >= resting_order.get_num_base_atoms();
            // Number of quote atoms matched exactly. Round in taker favor if
            // fully matching.
            let matched_quote_atoms: QuoteAtoms = matched_price.checked_quote_for_base(
                matched_base_atoms,
                is_bid != did_fully_match_resting_order,
            )?;

            // Stop walking if missing the needed global account.
            if self.is_missing_global_account(resting_order, is_bid, global_trade_accounts_opts) {
                break;
            }

            // Skip unbacked global orders.
            if self.is_unbacked_global_order(
                &resting_order,
                is_bid,
                global_trade_accounts_opts,
                matched_base_atoms,
                matched_quote_atoms,
            )? {
                continue;
            }

            total_matched_base_atoms = total_matched_base_atoms.checked_add(matched_base_atoms)?;

            // A complete fill can round its quote proceeds above the remaining
            // target (one base atom at price 1.5 charges two quote atoms
            // against a remaining target of one). The target is reached, so
            // stop before the subtraction below underflows.
            if !did_fully_match_resting_order || matched_quote_atoms >= remaining_quote_atoms {
                break;
            }

            // Prepare for next iteration
            remaining_quote_atoms = remaining_quote_atoms.checked_sub(matched_quote_atoms)?;

            // we can match exactly in base atoms but also deplete all quote atoms at the same time
            if remaining_quote_atoms == QuoteAtoms::ZERO {
                break;
            }
        }

        // Note that when there are not enough orders on the market to use up or
        // to receive the desired number of quote atoms, this returns just the
        // full amount on the bookside without differentiating that return.

        return Ok(total_matched_base_atoms);
    }

    #[cfg(not(feature = "certora"))]
    pub fn get_order_by_index(&self, index: DataIndex) -> &RestingOrder {
        let DynamicAccount { dynamic, .. } = self.borrow_market();
        &get_helper::<RBNode<RestingOrder>>(dynamic, index).get_value()
    }

    #[cfg(feature = "certora")]
    pub fn get_order_by_index(&self, index: DataIndex) -> &RestingOrder {
        let DynamicAccount { dynamic, .. } = self.borrow_market();
        &get_helper_order(dynamic, index).get_value()
    }

    pub fn get_trader_balance(&self, trader: &Pubkey) -> (BaseAtoms, QuoteAtoms) {
        self.get_trader_balance_by_index(self.get_trader_index(trader))
    }

    /// The caller must supply an existing seat index obtained from this market.
    pub(crate) fn get_trader_balance_by_index(
        &self,
        trader_index: DataIndex,
    ) -> (BaseAtoms, QuoteAtoms) {
        let DynamicAccount { dynamic, .. } = self.borrow_market();
        let claimed_seat: &ClaimedSeat = get_helper_seat(dynamic, trader_index).get_value();
        (
            claimed_seat.base_withdrawable_balance,
            claimed_seat.quote_withdrawable_balance,
        )
    }

    pub fn get_trader_key_by_index(&self, index: DataIndex) -> &Pubkey {
        let DynamicAccount { dynamic, .. } = self.borrow_market();

        &get_helper_seat(dynamic, index).get_value().trader
    }

    pub fn get_trader_voume(&self, trader: &Pubkey) -> QuoteAtoms {
        let DynamicAccount { fixed, dynamic } = self.borrow_market();

        let claimed_seats_tree: ClaimedSeatTreeReadOnly =
            ClaimedSeatTreeReadOnly::new(dynamic, fixed.claimed_seats_root_index, NIL);
        let trader_index: DataIndex =
            claimed_seats_tree.lookup_index(&ClaimedSeat::new_empty(*trader));
        let claimed_seat: &ClaimedSeat = get_helper_seat(dynamic, trader_index).get_value();

        claimed_seat.quote_volume
    }

    /// Expose the claimed-seat index for off-chain validation of order
    /// cross-references before quote traversal.
    pub fn get_claimed_seats(&self) -> ClaimedSeatTreeReadOnly<'_> {
        let market: MarketRef<'_> = self.borrow_market();
        let dynamic: &[u8] = market.dynamic;
        let fixed: &MarketFixed = market.fixed;
        ClaimedSeatTreeReadOnly::new(dynamic, fixed.claimed_seats_root_index, NIL)
    }

    pub fn get_bids(&self) -> BooksideReadOnly<'_> {
        let DynamicAccount { dynamic, fixed } = self.borrow_market();
        BooksideReadOnly::new(
            dynamic,
            fixed.get_bids_root_index(),
            fixed.get_bids_best_index(),
        )
    }

    pub fn get_asks(&self) -> BooksideReadOnly<'_> {
        let DynamicAccount { dynamic, fixed } = self.borrow_market();
        BooksideReadOnly::new(
            dynamic,
            fixed.get_asks_root_index(),
            fixed.get_asks_best_index(),
        )
    }

    fn is_missing_global_account(
        &self,
        resting_order: &RestingOrder,
        is_bid: bool,
        global_trade_accounts_opts: &[Option<GlobalTradeAccounts>; 2],
    ) -> bool {
        if resting_order.get_order_type() == OrderType::Global {
            // If global accounts are needed but not present, then this will
            // crash. This is an intentional product decision. Would be
            // valid to walk past, but we have chosen to give no fill rather
            // than worse price if the taker takes the shortcut of not
            // including global account.
            let global_trade_accounts_opt: &Option<GlobalTradeAccounts> = if is_bid {
                &global_trade_accounts_opts[0]
            } else {
                &global_trade_accounts_opts[1]
            };
            if global_trade_accounts_opt.is_none() {
                return true;
            }
        }
        return false;
    }

    fn is_unbacked_global_order(
        &self,
        resting_order: &RestingOrder,
        is_bid: bool,
        global_trade_accounts_opts: &[Option<GlobalTradeAccounts>; 2],
        matched_base_atoms: BaseAtoms,
        matched_quote_atoms: QuoteAtoms,
    ) -> Result<bool, ProgramError> {
        if resting_order.get_order_type() == OrderType::Global {
            // If global accounts are needed but not present, then this will
            // crash. This is an intentional product decision. Would be
            // valid to walk past, but we have chosen to give no fill rather
            // than worse price if the taker takes the shortcut of not
            // including global account.
            let global_trade_accounts_opt: &Option<GlobalTradeAccounts> = if is_bid {
                &global_trade_accounts_opts[0]
            } else {
                &global_trade_accounts_opts[1]
            };
            let has_enough_tokens: bool = can_back_order(
                global_trade_accounts_opt,
                self.get_trader_key_by_index(resting_order.get_trader_index()),
                GlobalAtoms::new(if is_bid {
                    matched_base_atoms.as_u64()
                } else {
                    matched_quote_atoms.as_u64()
                }),
            )?;
            if !has_enough_tokens {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Cached offsets are hints: compaction can move nodes or harvest a seat.
    #[cfg(not(feature = "certora"))]
    pub fn resolve_trader_index(&self, hint: DataIndex, trader: &Pubkey) -> DataIndex {
        let DynamicAccount { dynamic, .. } = self.borrow_market();
        if hint != NIL
            && hint as usize % MARKET_BLOCK_SIZE == 0
            && (hint as usize)
                .checked_add(MARKET_BLOCK_SIZE)
                .is_some_and(|end| end <= dynamic.len())
        {
            let node = get_helper::<RBNode<ClaimedSeat>>(dynamic, hint);
            if node.get_payload_type() == MarketDataTreeNodeType::ClaimedSeat as u8
                && node.get_value().trader == *trader
            {
                return hint;
            }
        }
        self.get_trader_index(trader)
    }

    /// Resolve stable order identity, including when the old offset was truncated
    /// or reused. Never substitute another trader's order at the same address.
    /// A missing hint searches only its side and price level, so normal fills
    /// and cancels do not require a scan of both books.
    #[cfg(not(feature = "certora"))]
    pub fn resolve_order_index(
        &self,
        hint: DataIndex,
        sequence: u64,
        trader: DataIndex,
        price: QuoteAtomsPerBaseAtom,
        is_bid: bool,
    ) -> DataIndex {
        if trader == NIL {
            return NIL;
        }
        let DynamicAccount { fixed, dynamic } = self.borrow_market();
        if hint != NIL
            && hint as usize % MARKET_BLOCK_SIZE == 0
            && (hint as usize)
                .checked_add(MARKET_BLOCK_SIZE)
                .is_some_and(|end| end <= dynamic.len())
        {
            let node = get_helper::<RBNode<RestingOrder>>(dynamic, hint);
            if node.get_payload_type() == MarketDataTreeNodeType::RestingOrder as u8
                && node.get_value().get_sequence_number() == sequence
                && node.get_value().get_trader_index() == trader
            {
                return hint;
            }
        }
        let root = if is_bid {
            fixed.bids_root_index
        } else {
            fixed.asks_root_index
        };
        RedBlackTreeReadOnly::<RestingOrder>::new(dynamic, root, NIL).lookup_index_by(
            &|order| {
                if is_bid {
                    order.get_price().cmp(&price)
                } else {
                    price.cmp(&order.get_price())
                }
            },
            &|order| order.get_sequence_number() == sequence && order.get_trader_index() == trader,
        )
    }

    pub fn get_trader_index(&self, trader: &Pubkey) -> DataIndex {
        let DynamicAccount { fixed, dynamic } = self.borrow_market();

        let claimed_seats_tree: ClaimedSeatTreeReadOnly =
            ClaimedSeatTreeReadOnly::new(dynamic, fixed.claimed_seats_root_index, NIL);
        let trader_index: DataIndex =
            claimed_seats_tree.lookup_index(&ClaimedSeat::new_empty(*trader));
        trader_index
    }
}

// This generic impl covers MarketRef, MarketRefMut and other
// DynamicAccount variants that allow write access.
impl<
        Fixed: DerefOrBorrowMut<MarketFixed> + DerefOrBorrow<MarketFixed>,
        Dynamic: DerefOrBorrowMut<[u8]> + DerefOrBorrow<[u8]>,
    > DynamicAccount<Fixed, Dynamic>
{
    fn borrow_mut(&mut self) -> MarketRefMut<'_> {
        MarketRefMut {
            fixed: self.fixed.deref_or_borrow_mut(),
            dynamic: self.dynamic.deref_or_borrow_mut(),
        }
    }

    pub fn market_expand(&mut self) -> ProgramResult {
        let DynamicAccount { fixed, dynamic } = self.borrow_mut();
        let mut free_list: FreeList<MarketUnusedFreeListPadding> =
            FreeList::new(dynamic, fixed.free_list_head_index);

        free_list.add(fixed.num_bytes_allocated);
        fixed.num_bytes_allocated += MARKET_BLOCK_SIZE as u32;
        fixed.free_list_head_index = free_list.get_head();
        Ok(())
    }

    pub fn market_expand_n(&mut self, mut n: u32) -> ProgramResult {
        let DynamicAccount { fixed, dynamic } = self.borrow_mut();
        let mut free_list: FreeList<MarketUnusedFreeListPadding> =
            FreeList::new(dynamic, fixed.free_list_head_index);
        while n > 0 {
            free_list.add(fixed.num_bytes_allocated);
            fixed.num_bytes_allocated += MARKET_BLOCK_SIZE as u32;
            fixed.free_list_head_index = free_list.get_head();
            n -= 1;
        }
        Ok(())
    }

    pub fn claim_seat(&mut self, trader: &Pubkey) -> ProgramResult {
        self.claim_seat_with_index(trader).map(|_| ())
    }

    /// Return the allocated index so callers do not need to look up the new seat.
    pub(crate) fn claim_seat_with_index(
        &mut self,
        trader: &Pubkey,
    ) -> Result<DataIndex, ProgramError> {
        let DynamicAccount { fixed, dynamic } = self.borrow_mut();
        let free_address: DataIndex = get_free_address_on_market_fixed_for_seat(fixed, dynamic);

        let mut claimed_seats_tree: ClaimedSeatTree =
            ClaimedSeatTree::new(dynamic, fixed.claimed_seats_root_index, NIL);

        let claimed_seat: ClaimedSeat = ClaimedSeat::new_empty(*trader);
        require!(
            claimed_seats_tree.lookup_index(&claimed_seat) == NIL,
            ManifestError::AlreadyClaimedSeat,
            "Already claimed seat",
        )?;
        claimed_seats_tree.insert(free_address, claimed_seat);
        // theoretically we need to update the total withdrawable amount, but it's always 0 here.
        // but let's check here that the assumption holds.
        #[cfg(feature = "certora")]
        {
            cvt::cvt_assert!(claimed_seat.base_withdrawable_balance == BaseAtoms::new(0));
            cvt::cvt_assert!(claimed_seat.quote_withdrawable_balance == QuoteAtoms::new(0));
        }
        fixed.claimed_seats_root_index = claimed_seats_tree.get_root_index();

        get_mut_helper::<RBNode<ClaimedSeat>>(dynamic, free_address)
            .set_payload_type(MarketDataTreeNodeType::ClaimedSeat as u8);
        Ok(free_address)
    }

    // Only used when temporarily claiming for swap and we dont have the system
    // program to expand. Otherwise, there is no reason to ever give up your
    // seat.
    pub fn release_seat(&mut self, trader: &Pubkey) -> ProgramResult {
        let trader_seat_index: DataIndex = self.get_trader_index(trader);
        self.release_seat_by_index(trader_seat_index)
    }

    /// The caller must supply the index of the temporary seat it claimed.
    pub(crate) fn release_seat_by_index(&mut self, trader_seat_index: DataIndex) -> ProgramResult {
        let DynamicAccount { fixed, dynamic } = self.borrow_mut();

        let mut claimed_seats_tree: ClaimedSeatTree =
            ClaimedSeatTree::new(dynamic, fixed.claimed_seats_root_index, NIL);
        claimed_seats_tree.remove_by_index(trader_seat_index);
        fixed.claimed_seats_root_index = claimed_seats_tree.get_root_index();

        // Put back seat on free list.
        release_address_on_market_fixed_for_seat(fixed, dynamic, trader_seat_index);
        Ok(())
    }

    pub fn deposit(
        &mut self,
        trader_index: DataIndex,
        amount_atoms: u64,
        is_base: bool,
    ) -> ProgramResult {
        require!(
            is_not_nil!(trader_index),
            ManifestError::InvalidDepositAccounts,
            "No seat initialized",
        )?;
        let DynamicAccount { fixed, dynamic } = self.borrow_mut();
        update_balance(fixed, dynamic, trader_index, is_base, true, amount_atoms)?;
        Ok(())
    }

    pub fn withdraw(
        &mut self,
        trader_index: DataIndex,
        amount_atoms: u64,
        is_base: bool,
    ) -> ProgramResult {
        let DynamicAccount { fixed, dynamic } = self.borrow_mut();
        update_balance(fixed, dynamic, trader_index, is_base, false, amount_atoms)?;
        Ok(())
    }

    pub fn place_order_(
        &mut self,
        args: AddOrderToMarketArgs,
    ) -> Result<AddOrderToMarketResult, ProgramError> {
        market_helpers::place_order_helper(self, args)
    }

    /// Place an order and update the market
    ///
    /// 1. Check the order against the opposite bookside
    /// 2. Rest any amount of the order leftover on the book
    pub fn place_order(
        &mut self,
        args: AddOrderToMarketArgs,
    ) -> Result<AddOrderToMarketResult, ProgramError> {
        if args.is_bid {
            self.place_order_on_side::<true>(args, None)
        } else {
            self.place_order_on_side::<false>(args, None)
        }
    }

    /// Execute an IOC bid sized by its quote budget, using live maker balances.
    #[cfg(not(feature = "certora"))]
    pub(crate) fn place_quote_budget_bid(
        &mut self,
        args: AddOrderToMarketArgs,
        quote_budget: QuoteAtoms,
    ) -> Result<AddOrderToMarketResult, ProgramError> {
        debug_assert!(args.is_bid && args.order_type == OrderType::ImmediateOrCancel);
        self.place_order_on_side::<true>(args, Some(quote_budget))
    }

    fn place_order_on_side<const IS_BID: bool>(
        &mut self,
        args: AddOrderToMarketArgs,
        mut remaining_quote_atoms: Option<QuoteAtoms>,
    ) -> Result<AddOrderToMarketResult, ProgramError> {
        let AddOrderToMarketArgs {
            market,
            trader_index,
            num_base_atoms,
            price,
            is_bid: _,
            last_valid_slot,
            order_type,
            global_trade_accounts_opts,
            current_slot,
        } = args;
        let is_bid: bool = IS_BID;
        assert_already_has_seat(trader_index)?;
        let now_slot: u32 = current_slot.unwrap_or_else(|| get_now_slot());

        // Reverse orders will have their last valid slot overriden to no expiration.
        if !order_type.is_reversible() {
            assert_not_already_expired(last_valid_slot, now_slot)?;
        }

        let DynamicAccount { fixed, dynamic } = self.borrow_mut();

        // The cursor is always the cached best on this side. Removing that
        // node already finds its predecessor and updates the cache, so read
        // the new best after removal instead of walking the tree twice.
        let mut current_maker_order_index: DataIndex = if is_bid {
            fixed.asks_best_index
        } else {
            fixed.bids_best_index
        };

        // Increment the sequence number before matching so that the taker logs
        // are correct, even if sequence numbers are consumed by reverse orders
        // during matching. We are claiming this_order_sequence_number for the
        // current order.
        let this_order_sequence_number: u64 = fixed.order_sequence_number;
        fixed.order_sequence_number = this_order_sequence_number.wrapping_add(1);

        let mut total_base_atoms_traded: BaseAtoms = BaseAtoms::ZERO;
        let mut total_quote_atoms_traded: QuoteAtoms = QuoteAtoms::ZERO;

        // Accumulator for batched global token transfers (only one side per order)
        let mut global_atoms_to_transfer: GlobalAtoms = GlobalAtoms::ZERO;

        let mut remaining_base_atoms: BaseAtoms = num_base_atoms;
        while is_not_nil!(current_maker_order_index)
            && match remaining_quote_atoms {
                Some(quote_atoms) => quote_atoms > QuoteAtoms::ZERO,
                None => remaining_base_atoms > BaseAtoms::ZERO,
            }
        {
            let maker_order: &RestingOrder =
                get_helper::<RBNode<RestingOrder>>(dynamic, current_maker_order_index).get_value();

            // Remove the resting order if expired or somehow a zero order got
            // on the book. This cleanup is intentionally unbounded today: an
            // attacker must rent-fund every order/account expansion, which has
            // kept the practical risk acceptable. If expired prefixes become
            // a production problem, add a per-instruction cleanup quota plus
            // a persistent cursor (or a separate cleanup instruction) so each
            // successful call makes monotonic progress rather than rolling the
            // entire prefix back with the taker's trade.
            if maker_order.is_expired(now_slot) || maker_order.get_num_base_atoms().as_u64() == 0 {
                remove_and_update_balances(
                    fixed,
                    dynamic,
                    current_maker_order_index,
                    global_trade_accounts_opts,
                )?;
                current_maker_order_index = if is_bid {
                    fixed.asks_best_index
                } else {
                    fixed.bids_best_index
                };
                continue;
            }

            // Stop trying to match if price no longer satisfies limit.
            if (is_bid && maker_order.get_price() > price)
                || (!is_bid && maker_order.get_price() < price)
            {
                break;
            }

            // Got a match. First make sure we are allowed to match. We check
            // inside the matching rather than skipping the matching altogether
            // because post only orders should fail, not produce a crossed book.
            assert_can_take(order_type)?;

            let maker_sequence_number = maker_order.get_sequence_number();
            let maker_trader_index: DataIndex = maker_order.get_trader_index();
            let matched_price: QuoteAtomsPerBaseAtom = maker_order.get_price();
            let maker_base_atoms: BaseAtoms = maker_order.get_num_base_atoms();
            let maker_order_type: OrderType = maker_order.get_order_type();
            let is_global: bool = maker_order.is_global();
            let is_maker_reverse: bool = maker_order.is_reversible();
            let maker_reverse_spread: u16 = maker_order.get_reverse_spread();

            #[cfg(feature = "certora")]
            let (did_fully_match_resting_order, base_atoms_traded, quote_atoms_traded) = {
                let base_atoms_limit = match remaining_quote_atoms {
                    Some(quote_atoms) => {
                        // Round down so even a partial fill rounded up in quote fits.
                        // A dust price can make the budget's base equivalent exceed u64.
                        let affordable = matched_price
                            .checked_base_for_quote(quote_atoms, false)
                            .unwrap_or(BaseAtoms::new(u64::MAX));
                        if affordable == BaseAtoms::ZERO {
                            break;
                        }
                        affordable
                    }
                    None => remaining_base_atoms,
                };
                let did_fully_match = base_atoms_limit >= maker_base_atoms;
                let base_traded = base_atoms_limit.min(maker_base_atoms);
                // on full fill: round in favor of the taker
                // on partial fill: round in favor of the maker
                let quote_traded =
                    matched_price.checked_quote_for_base(base_traded, is_bid != did_fully_match)?;
                (did_fully_match, base_traded, quote_traded)
            };

            #[cfg(not(feature = "certora"))]
            let (did_fully_match_resting_order, base_atoms_traded, quote_atoms_traded) =
                match remaining_quote_atoms {
                    Some(quote_atoms) => {
                        if matched_price == QuoteAtomsPerBaseAtom::ZERO {
                            break;
                        }
                        // A full fill requires quote_atoms * D18 >= maker_base * price,
                        // i.e. quote_atoms >= ceil(maker_base * price / D18). Checking
                        // that with a single multiply avoids dividing on every level
                        // except the final partial fill.
                        let full_fill = matched_price
                            .checked_quote_for_base_floor_and_rem(maker_base_atoms)
                            .ok()
                            .and_then(|(floor, has_rem)| {
                                floor
                                    .checked_add(u64::from(has_rem))
                                    .filter(|&ceil| quote_atoms.as_u64() >= ceil)
                                    .map(|ceil| (floor, ceil))
                            });
                        if let Some((floor_quote, ceil_quote)) = full_fill {
                            (
                                true,
                                maker_base_atoms,
                                QuoteAtoms::new(if is_bid { floor_quote } else { ceil_quote }),
                            )
                        } else {
                            let (affordable, quote_traded) = if is_bid {
                                match matched_price.checked_base_for_quote_and_debit(quote_atoms) {
                                    Ok((base, debit)) => (base, debit),
                                    Err(_) => (
                                        BaseAtoms::new(u64::MAX),
                                        matched_price.checked_quote_for_base(
                                            BaseAtoms::new(u64::MAX),
                                            true,
                                        )?,
                                    ),
                                }
                            } else {
                                let base = matched_price
                                    .checked_base_for_quote(quote_atoms, false)
                                    .unwrap_or(BaseAtoms::new(u64::MAX));
                                let quote = matched_price.checked_quote_for_base(base, false)?;
                                (base, quote)
                            };
                            if affordable == BaseAtoms::ZERO {
                                break;
                            }
                            (false, affordable, quote_traded)
                        }
                    }
                    None => {
                        let did_fully_match = remaining_base_atoms >= maker_base_atoms;
                        let base_traded = if did_fully_match {
                            maker_base_atoms
                        } else {
                            remaining_base_atoms
                        };
                        // on full fill: round in favor of the taker
                        // on partial fill: round in favor of the maker
                        let quote_traded = matched_price
                            .checked_quote_for_base(base_traded, is_bid != did_fully_match)?;
                        (did_fully_match, base_traded, quote_traded)
                    }
                };

            // If it is a global order, just in time bring the funds over, or
            // remove from the tree and continue on to the next order.
            let maker: Pubkey = get_helper_seat(dynamic, maker_trader_index)
                .get_value()
                .trader;
            let taker: Pubkey = get_helper_seat(dynamic, trader_index).get_value().trader;

            if is_global {
                let global_trade_accounts_opt: &Option<GlobalTradeAccounts> = if is_bid {
                    &global_trade_accounts_opts[0]
                } else {
                    &global_trade_accounts_opts[1]
                };
                // When the global account is not included, a taker order can
                // halt here, but a possible maker order will need to crash
                // since that would result in a crossed book.
                if global_trade_accounts_opt.is_none() {
                    if order_type_can_rest(order_type) {
                        return Err(ManifestError::MissingGlobal.into());
                    } else {
                        break;
                    }
                }
                // When is_bid, the taker is supplying quote, so the global
                // maker needs to supply base.
                let global_atoms_needed: GlobalAtoms = GlobalAtoms::new(if is_bid {
                    base_atoms_traded.as_u64()
                } else {
                    quote_atoms_traded.as_u64()
                });
                let has_enough_tokens: bool = try_to_reduce_global_tokens(
                    global_trade_accounts_opt,
                    &maker,
                    global_atoms_needed,
                )?;

                if !has_enough_tokens {
                    remove_and_update_balances(
                        fixed,
                        dynamic,
                        current_maker_order_index,
                        global_trade_accounts_opts,
                    )?;
                    current_maker_order_index = if is_bid {
                        fixed.asks_best_index
                    } else {
                        fixed.bids_best_index
                    };
                    continue;
                }
                global_atoms_to_transfer =
                    global_atoms_to_transfer.checked_add(global_atoms_needed)?;
            }

            if let Some(quote_atoms) = &mut remaining_quote_atoms {
                *quote_atoms = quote_atoms.checked_sub(quote_atoms_traded)?;
            }
            total_base_atoms_traded = total_base_atoms_traded.checked_add(base_atoms_traded)?;
            total_quote_atoms_traded = total_quote_atoms_traded.checked_add(quote_atoms_traded)?;

            // Possibly increase bonus atom maker gets from the rounding the
            // quote in their favor. They will get one less than expected when
            // cancelling because of rounding, this counters that. This ensures
            // that the amount of quote that the maker has credit for when they
            // cancel/expire is always the maximum amount that could have been
            // used in matching that order.
            // Example:
            // Maker deposits 11            | Balance: 0 base 11 quote | Orders: []
            // Maker bid for 10@1.15        | Balance: 0 base 0 quote  | Orders: [bid 10@1.15]
            // Swap    5 base <--> 5 quote  | Balance: 5 base 0 quote  | Orders: [bid 5@1.15]
            //     <this code block>        | Balance: 5 base 1 quote  | Orders: [bid 5@1.15]
            // Maker cancel                 | Balance: 5 base 6 quote  | Orders: []
            //
            // The swapper deposited 5 base and withdrew 5 quote. The maker deposited 11 quote.
            // If we didnt do this adjustment, there would be an unaccounted for
            // quote atom.
            // Note that we do not have to do this on the other direction
            // because the amount of atoms that a maker needs to support an ask
            // is exact. The rounding is always on quote.
            //
            // Do not credit the bonus atom on global orders. This is because
            // only the number of atoms required for the trade were brought
            // over.  The extra one that is no longer needed for taker rounding
            // is not brought over, so dont credit the maker for it.
            // On a full bid fill, quote_atoms_traded already equals
            // ceil(maker_base_atoms * price) and the remaining allocation is
            // zero, so the bonus is always zero.
            if !is_bid && !is_global && !did_fully_match_resting_order {
                // These are only used when !is_bid.
                let previous_maker_quote_atoms_allocated: QuoteAtoms =
                    matched_price.checked_quote_for_base(maker_base_atoms, true)?;
                let new_maker_quote_atoms_allocated: QuoteAtoms = matched_price
                    .checked_quote_for_base(
                        maker_base_atoms.checked_sub(base_atoms_traded)?,
                        true,
                    )?;
                let bonus_atom_or_zero: QuoteAtoms = previous_maker_quote_atoms_allocated
                    .checked_sub(new_maker_quote_atoms_allocated)?
                    .checked_sub(quote_atoms_traded)?;

                // The bonus atom isnt actually traded, it is recouped to the
                // maker though from the tokens that they had been using to back
                // the order since it is no longer needed. So we do not need to
                // update the fill logs or amounts.
                update_balance(
                    fixed,
                    dynamic,
                    maker_trader_index,
                    is_bid,
                    true,
                    bonus_atom_or_zero.as_u64(),
                )?;
            }

            // Decrease taker before increasing maker so self-trades require
            // the taker's counter-asset balance upfront and cannot overflow
            // withdrawable balances before the debit. Matches
            // `market_helpers::AddSingleOrderCtx::place_single_order`.
            update_balance(
                fixed,
                dynamic,
                trader_index,
                !is_bid,
                false,
                if is_bid {
                    quote_atoms_traded.into()
                } else {
                    base_atoms_traded.into()
                },
            )?;
            // Increase maker from the matched amount in the trade.
            update_balance(
                fixed,
                dynamic,
                maker_trader_index,
                !is_bid,
                true,
                if is_bid {
                    quote_atoms_traded.into()
                } else {
                    base_atoms_traded.into()
                },
            )?;
            // Increase taker
            update_balance(
                fixed,
                dynamic,
                trader_index,
                is_bid,
                true,
                if is_bid {
                    base_atoms_traded.into()
                } else {
                    quote_atoms_traded.into()
                },
            )?;

            // record maker & taker volume
            record_volume_by_trader_index(dynamic, maker_trader_index, quote_atoms_traded);
            record_volume_by_trader_index(dynamic, trader_index, quote_atoms_traded);

            emit_stack(FillLog {
                market: *market,
                maker,
                taker,
                base_mint: fixed.base_mint,
                quote_mint: fixed.quote_mint,
                base_atoms: base_atoms_traded,
                quote_atoms: quote_atoms_traded,
                price: matched_price,
                maker_sequence_number,
                taker_sequence_number: this_order_sequence_number,
                taker_is_buy: PodBool::from(is_bid),
                is_maker_global: PodBool::from(is_global),
                _padding: [0; 14],
            })?;

            // Keep a detached reverse maker block available for a fresh re-rest.
            // The verifier models separate bid and ask blocks.
            let mut reusable_order_index = NIL;
            if did_fully_match_resting_order {
                // Get paid for removing a global order.
                if is_global {
                    if is_bid {
                        remove_from_global(&global_trade_accounts_opts[0])?;
                    } else {
                        remove_from_global(&global_trade_accounts_opts[1])?;
                    }
                }

                if !cfg!(feature = "certora") && is_maker_reverse {
                    remove_order_from_tree(fixed, dynamic, current_maker_order_index, !is_bid)?;
                    reusable_order_index = current_maker_order_index;
                } else {
                    remove_order_from_tree_and_free(
                        fixed,
                        dynamic,
                        current_maker_order_index,
                        !is_bid,
                    )?;
                }
                if remaining_quote_atoms.is_none() {
                    remaining_base_atoms = remaining_base_atoms.checked_sub(base_atoms_traded)?;
                }
                current_maker_order_index = if is_bid {
                    fixed.asks_best_index
                } else {
                    fixed.bids_best_index
                };
            } else {
                #[cfg(feature = "certora")]
                remove_from_orderbook_balance(fixed, dynamic, current_maker_order_index);
                let maker_order: &mut RestingOrder =
                    get_mut_helper::<RBNode<RestingOrder>>(dynamic, current_maker_order_index)
                        .get_mut_value();
                maker_order.reduce(base_atoms_traded)?;
                #[cfg(feature = "certora")]
                add_to_orderbook_balance(fixed, dynamic, current_maker_order_index);
                remaining_base_atoms = BaseAtoms::ZERO;
            }

            // Place the reverse order if the maker was a reverse order type.
            // This is non-trivial because in order to prevent tons of orders
            // filling the books on partial fills, we coalesce on top of book.
            if is_maker_reverse {
                let maker_price_reverse = if is_bid {
                    RestingOrder::reverse_price_on_side::<false>(
                        matched_price,
                        maker_order_type,
                        maker_reverse_spread,
                    )
                } else {
                    RestingOrder::reverse_price_on_side::<true>(
                        matched_price,
                        maker_order_type,
                        maker_reverse_spread,
                    )
                };
                if let Ok(price_reverse) = maker_price_reverse {
                    #[cfg(feature = "certora")]
                    let (num_base_atoms_reverse, fresh_reverse_quote_debit): (
                        BaseAtoms,
                        Option<QuoteAtoms>,
                    ) = if is_bid {
                        // Maker is now buying with the exact number of quote atoms.
                        // Do not round_up because there might not be enough atoms
                        // for that. An exact size beyond u64::MAX base atoms is
                        // capped rather than propagated so a resting reverse
                        // order can never fail the taker's fill; the capped
                        // order still rounds up to at most the received quote
                        // when it is debited below.
                        (
                            price_reverse
                                .checked_base_for_quote(quote_atoms_traded, false)
                                .unwrap_or(BaseAtoms::new(u64::MAX)),
                            None,
                        )
                    } else {
                        (base_atoms_traded, None)
                    };
                    #[cfg(not(feature = "certora"))]
                    let (num_base_atoms_reverse, fresh_reverse_quote_debit): (
                        BaseAtoms,
                        Option<QuoteAtoms>,
                    ) = if is_bid {
                        // Maker is now buying with the exact number of quote atoms.
                        // Compute both floor(quote * D18 / price_reverse) and
                        // ceil(base * price_reverse / D18) in a single division.
                        // An exact size beyond u64::MAX base atoms is capped rather
                        // than propagated so a resting reverse order can never fail
                        // the taker's fill.
                        match price_reverse.checked_base_for_quote_and_debit(quote_atoms_traded) {
                            Ok((base, debit)) => (base, Some(debit)),
                            Err(_) => (BaseAtoms::new(u64::MAX), None),
                        }
                    } else {
                        (base_atoms_traded, None)
                    };

                    let mut coalesced: bool = false;
                    // Quote atoms the maker pays for the reverse bid. For a
                    // fresh order this is the usual rounded-up product,
                    // ceil(num_base_atoms_reverse * price_reverse), the exact
                    // amount the new order will refund when it is canceled.
                    //
                    // For the coalesce case that formula is wrong. The
                    // coalesced order's allocation is rounded as a whole, at
                    // its own price q, which may even sit one price increment
                    // away from price_reverse (RestingOrder::eq tolerates
                    // that). What the maker must pay is the growth of what the
                    // order will later refund:
                    //
                    //   ceil((old + X) * q) - ceil(old * q)
                    //
                    // which is not ceil(X * price_reverse) in general. Debiting
                    // the product either strands the difference in the vault
                    // forever or leaves the order under-backed, breaking
                    // vault == withdrawable + orderbook.
                    //
                    // Example (reverse_order_tight_type_test): ReverseTight ask
                    // 3 SOL at 3.0, spread 0.05%, so it comes back as a bid at
                    // 2.9985.
                    // Fill 1: 1 SOL trades, maker receives 3_000_000_000 quote.
                    //   Reverse bid rests fresh:
                    //   X1 = floor(3_000_000_000 / 2.9985) = 1_000_500_250,
                    //   debit ceil(1_000_500_250 * 2.9985)  = 3_000_000_000.
                    // Fill 2: 2 SOL trade, maker receives 6_000_000_000 quote.
                    //   X2 = floor(6_000_000_000 / 2.9985) = 2_001_000_500
                    //   coalesces into the resting bid, which grows to
                    //   3_001_500_750 atoms and will refund
                    //   ceil(3_001_500_750 * 2.9985) = 8_999_999_999 when
                    //   canceled -- a growth of 5_999_999_999.
                    //   Debiting ceil(X2 * 2.9985) = 6_000_000_000 instead
                    //   means the maker paid 9_000_000_000 in total for an
                    //   order that can only ever give back 8_999_999_999: one
                    //   atom stranded in the vault, owned by nobody.
                    let mut reverse_quote_atoms_debited: QuoteAtoms = QuoteAtoms::ZERO;
                    // Base atoms the maker pays for the reverse ask.
                    // Coalescing may cap this below num_base_atoms_reverse
                    // when the combined order would overflow.
                    let mut reverse_base_atoms_debited: BaseAtoms = num_base_atoms_reverse;
                    #[cfg(feature = "certora")]
                    let mut reverse_order = RestingOrder::new(
                        maker_trader_index,
                        num_base_atoms_reverse,
                        price_reverse,
                        0, // Size and sequence do not affect coalescing.
                        NO_EXPIRATION_LAST_VALID_SLOT,
                        is_bid,
                        maker_order_type,
                    )?;
                    #[cfg(not(feature = "certora"))]
                    let can_append_at_max: bool;
                    {
                        let (root_index, best_index) = if is_bid {
                            (fixed.bids_root_index, fixed.bids_best_index)
                        } else {
                            (fixed.asks_root_index, fixed.asks_best_index)
                        };
                        #[cfg(not(feature = "certora"))]
                        let (lookup_index, append_at_max) = {
                            let other_tree = BooksideReadOnly::new(dynamic, root_index, best_index);
                            other_tree.lookup_index_with_max_hint(
                                &|node: &RestingOrder| {
                                    let node_price = node.get_price();
                                    match node_price.cmp(&price_reverse) {
                                        std::cmp::Ordering::Equal => {
                                            if node.get_trader_index() == maker_trader_index
                                                && node.get_order_type() == maker_order_type
                                            {
                                                LookupStep::Match
                                            } else {
                                                LookupStep::EqualNoMatch
                                            }
                                        }
                                        std::cmp::Ordering::Greater => {
                                            if price_gt_by_one(node_price, price_reverse)
                                                && node.get_trader_index() == maker_trader_index
                                                && node.get_order_type() == maker_order_type
                                            {
                                                LookupStep::Match
                                            } else if is_bid {
                                                LookupStep::Left
                                            } else {
                                                LookupStep::Right
                                            }
                                        }
                                        std::cmp::Ordering::Less => {
                                            if price_gt_by_one(price_reverse, node_price)
                                                && node.get_trader_index() == maker_trader_index
                                                && node.get_order_type() == maker_order_type
                                            {
                                                LookupStep::Match
                                            } else if is_bid {
                                                LookupStep::Right
                                            } else {
                                                LookupStep::Left
                                            }
                                        }
                                    }
                                },
                                &|max_node: &RestingOrder| {
                                    let max_price = max_node.get_price();
                                    if is_bid {
                                        price_reverse > max_price
                                            && !price_gt_by_one(price_reverse, max_price)
                                    } else {
                                        price_reverse < max_price
                                            && !price_gt_by_one(max_price, price_reverse)
                                    }
                                },
                                &|max_node: &RestingOrder| {
                                    if is_bid {
                                        price_reverse > max_node.get_price()
                                    } else {
                                        price_reverse < max_node.get_price()
                                    }
                                },
                            )
                        };
                        #[cfg(not(feature = "certora"))]
                        {
                            can_append_at_max = append_at_max;
                        }
                        #[cfg(feature = "certora")]
                        let lookup_index = {
                            let other_tree = Bookside::new(dynamic, root_index, best_index);
                            other_tree.lookup_index(&reverse_order)
                        };
                        if lookup_index != NIL {
                            #[cfg(feature = "certora")]
                            remove_from_orderbook_balance(fixed, dynamic, lookup_index);
                            let order_to_coalesce_into: &mut RestingOrder =
                                get_mut_helper::<RBNode<RestingOrder>>(dynamic, lookup_index)
                                    .get_mut_value();
                            if is_bid {
                                let (base_atoms_to_add, quote_atoms_to_debit) =
                                    get_reverse_bid_coalesce_amounts(
                                        order_to_coalesce_into.get_price(),
                                        order_to_coalesce_into.get_num_base_atoms(),
                                        num_base_atoms_reverse,
                                        quote_atoms_traded,
                                    )?;
                                order_to_coalesce_into.increase(base_atoms_to_add)?;
                                reverse_quote_atoms_debited = quote_atoms_to_debit;
                            } else {
                                // Cap the growth so an oversized combined
                                // reverse ask cannot fail the taker's fill.
                                // The uncoalesced remainder is not debited and
                                // stays in the maker's withdrawable balance.
                                let base_atoms_to_add: BaseAtoms =
                                    num_base_atoms_reverse.min(BaseAtoms::new(
                                        u64::MAX
                                            - order_to_coalesce_into.get_num_base_atoms().as_u64(),
                                    ));
                                order_to_coalesce_into.increase(base_atoms_to_add)?;
                                reverse_base_atoms_debited = base_atoms_to_add;
                            }
                            #[cfg(feature = "certora")]
                            add_to_orderbook_balance(fixed, dynamic, lookup_index);
                            coalesced = true;
                        }
                    }
                    if !coalesced && is_bid {
                        reverse_quote_atoms_debited = match fresh_reverse_quote_debit {
                            Some(debit) => debit,
                            None => num_base_atoms_reverse.checked_mul(price_reverse, true)?,
                        };
                    }

                    // If there was 1 atom and because taker rounding is in effect,
                    // then this would result in an empty order.
                    if !coalesced && num_base_atoms_reverse.as_u64() > 0 {
                        // This code is similar to rest_remaining except it doesnt
                        // require borrowing data.  Non-trivial to combine the code
                        // because the certora formal verification inserted itself
                        // there.
                        let reverse_order_sequence_number: u64 = fixed.order_sequence_number;
                        fixed.order_sequence_number = reverse_order_sequence_number.wrapping_add(1);

                        #[cfg(not(feature = "certora"))]
                        if reusable_order_index != NIL {
                            let order_index = std::mem::replace(&mut reusable_order_index, NIL);
                            get_mut_helper::<RBNode<RestingOrder>>(dynamic, order_index)
                                .get_mut_value()
                                .update_for_reverse_reuse(
                                    num_base_atoms_reverse,
                                    price_reverse,
                                    reverse_order_sequence_number,
                                    is_bid,
                                );
                            insert_order_in_place_into_tree(
                                is_bid,
                                can_append_at_max,
                                fixed,
                                dynamic,
                                order_index,
                            );
                        } else {
                            let order_index = if is_bid {
                                get_free_address_on_market_fixed_for_bid_order(fixed, dynamic)
                            } else {
                                get_free_address_on_market_fixed_for_ask_order(fixed, dynamic)
                            };
                            let mut reverse_order = RestingOrder::new(
                                maker_trader_index,
                                num_base_atoms_reverse,
                                price_reverse,
                                reverse_order_sequence_number,
                                NO_EXPIRATION_LAST_VALID_SLOT,
                                is_bid,
                                maker_order_type,
                            )?;
                            reverse_order.set_reverse_spread(maker_reverse_spread);
                            if can_append_at_max {
                                insert_order_at_max_into_tree(
                                    is_bid,
                                    fixed,
                                    dynamic,
                                    order_index,
                                    &reverse_order,
                                );
                            } else {
                                insert_order_into_tree(
                                    is_bid,
                                    fixed,
                                    dynamic,
                                    order_index,
                                    &reverse_order,
                                );
                            }
                        }
                        #[cfg(feature = "certora")]
                        {
                            let order_index = if reusable_order_index != NIL {
                                std::mem::replace(&mut reusable_order_index, NIL)
                            } else if is_bid {
                                get_free_address_on_market_fixed_for_bid_order(fixed, dynamic)
                            } else {
                                get_free_address_on_market_fixed_for_ask_order(fixed, dynamic)
                            };
                            reverse_order.set_sequence_number(reverse_order_sequence_number);
                            reverse_order.set_reverse_spread(maker_reverse_spread);
                            insert_order_into_tree(
                                is_bid,
                                fixed,
                                dynamic,
                                order_index,
                                &reverse_order,
                            );
                            set_payload_order(dynamic, order_index);
                        }
                    }

                    update_balance(
                        fixed,
                        dynamic,
                        maker_trader_index,
                        !is_bid,
                        false,
                        if is_bid {
                            reverse_quote_atoms_debited.into()
                        } else {
                            reverse_base_atoms_debited.into()
                        },
                    )?;
                }
            }

            // Coalescing, zero-sized reversals, and unrepresentable reverse
            // prices leave the detached block available for other orders.
            #[cfg(not(feature = "certora"))]
            if reusable_order_index != NIL {
                release_address_on_market_fixed(fixed, dynamic, reusable_order_index);
            }

            // Stop if the last resting order did not fully match since that
            // means the taker was exhausted.
            if !did_fully_match_resting_order {
                break;
            }
        }

        // Batch transfer global tokens after all matching is complete.
        // Doing it here allows matching through many levels which is common for
        // destiny vaults. Without this, the CPI overhead would be massive and
        // limit the tx size.
        if global_atoms_to_transfer > GlobalAtoms::ZERO {
            let global_trade_accounts_opt: &Option<GlobalTradeAccounts> = if is_bid {
                &global_trade_accounts_opts[0]
            } else {
                &global_trade_accounts_opts[1]
            };
            transfer_global_tokens(global_trade_accounts_opt, global_atoms_to_transfer)?;
        }

        // Orders that make no trade leave market volume unchanged.
        if total_quote_atoms_traded != QuoteAtoms::ZERO {
            fixed.quote_volume = fixed.quote_volume.wrapping_add(total_quote_atoms_traded);
        }

        // If there is nothing left to rest, then return before resting.
        if !order_type_can_rest(order_type)
            || remaining_base_atoms == BaseAtoms::ZERO
            || price == QuoteAtomsPerBaseAtom::ZERO
        {
            return Ok(AddOrderToMarketResult {
                order_sequence_number: this_order_sequence_number,
                order_index: NIL,
                base_atoms_traded: total_base_atoms_traded,
                quote_atoms_traded: total_quote_atoms_traded,
            });
        }

        self.rest_remaining_on_side::<IS_BID>(
            args,
            remaining_base_atoms,
            this_order_sequence_number,
            total_base_atoms_traded,
            total_quote_atoms_traded,
        )
    }

    /// Rest the remaining order onto the market in a RestingOrder.
    #[cfg(feature = "certora")]
    pub fn certora_rest_remaining(
        &mut self,
        args: AddOrderToMarketArgs,
        remaining_base_atoms: BaseAtoms,
        order_sequence_number: u64,
        total_base_atoms_traded: BaseAtoms,
        total_quote_atoms_traded: QuoteAtoms,
    ) -> Result<AddOrderToMarketResult, ProgramError> {
        if args.is_bid {
            self.rest_remaining_on_side::<true>(
                args,
                remaining_base_atoms,
                order_sequence_number,
                total_base_atoms_traded,
                total_quote_atoms_traded,
            )
        } else {
            self.rest_remaining_on_side::<false>(
                args,
                remaining_base_atoms,
                order_sequence_number,
                total_base_atoms_traded,
                total_quote_atoms_traded,
            )
        }
    }

    fn rest_remaining(
        &mut self,
        args: AddOrderToMarketArgs,
        remaining_base_atoms: BaseAtoms,
        order_sequence_number: u64,
        total_base_atoms_traded: BaseAtoms,
        total_quote_atoms_traded: QuoteAtoms,
    ) -> Result<AddOrderToMarketResult, ProgramError> {
        if args.is_bid {
            self.rest_remaining_on_side::<true>(
                args,
                remaining_base_atoms,
                order_sequence_number,
                total_base_atoms_traded,
                total_quote_atoms_traded,
            )
        } else {
            self.rest_remaining_on_side::<false>(
                args,
                remaining_base_atoms,
                order_sequence_number,
                total_base_atoms_traded,
                total_quote_atoms_traded,
            )
        }
    }

    fn rest_remaining_on_side<const IS_BID: bool>(
        &mut self,
        args: AddOrderToMarketArgs,
        remaining_base_atoms: BaseAtoms,
        order_sequence_number: u64,
        total_base_atoms_traded: BaseAtoms,
        total_quote_atoms_traded: QuoteAtoms,
    ) -> Result<AddOrderToMarketResult, ProgramError> {
        let AddOrderToMarketArgs {
            trader_index,
            price,
            is_bid: _,
            last_valid_slot,
            order_type,
            global_trade_accounts_opts,
            ..
        } = args;
        let is_bid: bool = IS_BID;
        let DynamicAccount { fixed, dynamic } = self.borrow_mut();

        // Put the remaining in an order on the other bookside.
        let free_address: DataIndex = if is_bid {
            get_free_address_on_market_fixed_for_bid_order(fixed, dynamic)
        } else {
            get_free_address_on_market_fixed_for_ask_order(fixed, dynamic)
        };

        let mut resting_order: RestingOrder = RestingOrder::new(
            trader_index,
            remaining_base_atoms,
            price,
            order_sequence_number,
            if !order_type.is_reversible() {
                last_valid_slot
            } else {
                NO_EXPIRATION_LAST_VALID_SLOT
            },
            is_bid,
            order_type,
        )?;

        if order_type.is_reversible() {
            let reverse_spread: u16 = last_valid_slot
                .try_into()
                .map_err(|_| ManifestError::Overflow)?;
            resting_order.set_reverse_spread(reverse_spread);
        }

        if resting_order.is_global() {
            // Global cleanup and settlement represent quote quantities as u64.
            // Reject bids whose complete notional cannot be represented before
            // persisting them.
            if is_bid {
                remaining_base_atoms.checked_mul(price, true)?;
            }
            let global_trade_account_opt = &global_trade_accounts_opts[if is_bid { 1 } else { 0 }];
            require!(
                global_trade_account_opt.is_some(),
                ManifestError::MissingGlobal,
                "Missing global accounts when adding a global",
            )?;
            try_to_add_to_global(global_trade_account_opt.as_ref().unwrap(), &resting_order)?;
        } else {
            // Place the remaining.
            // Rounds up quote atoms so price can be rounded in favor of taker
            update_balance(
                fixed,
                dynamic,
                trader_index,
                !is_bid,
                false,
                if is_bid {
                    remaining_base_atoms.checked_mul(price, true)?.into()
                } else {
                    remaining_base_atoms.into()
                },
            )?;
        }
        insert_order_into_tree(is_bid, fixed, dynamic, free_address, &resting_order);

        #[cfg(feature = "certora")]
        set_payload_order(dynamic, free_address);

        Ok(AddOrderToMarketResult {
            order_sequence_number,
            order_index: free_address,
            base_atoms_traded: total_base_atoms_traded,
            quote_atoms_traded: total_quote_atoms_traded,
        })
    }

    // Does a linear scan over the orderbook to find the index to cancel.
    pub fn cancel_order(
        &mut self,
        trader_index: DataIndex,
        order_sequence_number: u64,
        global_trade_accounts_opts: &[Option<GlobalTradeAccounts>; 2],
    ) -> ProgramResult {
        let DynamicAccount { fixed, dynamic } = self.borrow_mut();

        let mut index_to_remove: DataIndex = NIL;

        // One iteration to find the index to cancel in the ask side.
        let tree: BooksideReadOnly =
            BooksideReadOnly::new(dynamic, fixed.asks_root_index, fixed.asks_best_index);
        for (index, resting_order) in tree.iter::<RestingOrder>() {
            if resting_order.get_sequence_number() == order_sequence_number {
                require!(
                    resting_order.get_trader_index() == trader_index,
                    ManifestError::InvalidCancel,
                    "Cannot cancel for another trader",
                )?;
                require!(
                    index_to_remove == NIL,
                    ManifestError::InvalidCancel,
                    "Book is broken, matched multiple orders",
                )?;
                index_to_remove = index;
            }
        }

        // Second iteration to find the index to cancel in the bid side.
        let tree: BooksideReadOnly =
            BooksideReadOnly::new(dynamic, fixed.bids_root_index, fixed.bids_best_index);
        for (index, resting_order) in tree.iter::<RestingOrder>() {
            if resting_order.get_sequence_number() == order_sequence_number {
                require!(
                    resting_order.get_trader_index() == trader_index,
                    ManifestError::InvalidCancel,
                    "Cannot cancel for another trader",
                )?;
                require!(
                    index_to_remove == NIL,
                    ManifestError::InvalidCancel,
                    "Book is broken, matched multiple orders",
                )?;
                index_to_remove = index;
            }
        }

        if is_not_nil!(index_to_remove) {
            // Cancel order by index will update balances.
            self.cancel_order_by_index(index_to_remove, global_trade_accounts_opts)?;
            return Ok(());
        }

        // Do not fail silently.
        require!(
            false,
            ManifestError::InvalidCancel,
            "Unable to find the order for cancel. Sequence number: {}",
            order_sequence_number
        )?;
        Ok(())
    }

    #[cfg_attr(feature = "certora", cvt_hook_end(cancel_order_by_index_was_called()))]
    pub fn cancel_order_by_index(
        &mut self,
        order_index: DataIndex,
        global_trade_accounts_opts: &[Option<GlobalTradeAccounts>; 2],
    ) -> ProgramResult {
        let DynamicAccount { dynamic, .. } = self.borrow_market();
        if get_helper_order(dynamic, order_index)
            .get_value()
            .get_is_bid()
        {
            self.cancel_order_on_side::<true>(order_index, global_trade_accounts_opts)
        } else {
            self.cancel_order_on_side::<false>(order_index, global_trade_accounts_opts)
        }
    }

    fn cancel_order_on_side<const IS_BID: bool>(
        &mut self,
        order_index: DataIndex,
        global_trade_accounts_opts: &[Option<GlobalTradeAccounts>; 2],
    ) -> ProgramResult {
        let DynamicAccount { fixed, dynamic } = self.borrow_mut();
        // TODO: Undo expansion here when it was just
        // remove_and_update_balances(fixed, dynamic, order_index, global_trade_accounts_opts)?;
        // because the tracking for

        let resting_order: &RestingOrder = get_helper_order(dynamic, order_index).get_value();
        let is_bid: bool = IS_BID;

        // Important to round up because there was an extra atom taken for full
        // taker rounding when the order was placed.
        let amount_atoms: u64 = if is_bid && !resting_order.is_global() {
            (resting_order
                .get_price()
                .checked_quote_for_base(resting_order.get_num_base_atoms(), true)
                .unwrap())
            .into()
        } else {
            resting_order.get_num_base_atoms().into()
        };

        // Update the accounting for the order that was just canceled.
        if resting_order.is_global() {
            // Global order balances live on the global account, so there is
            // nothing to give back on the market.
            if is_bid {
                remove_from_global(&global_trade_accounts_opts[1])?;
            } else {
                remove_from_global(&global_trade_accounts_opts[0])?;
            }
        } else {
            update_balance(
                fixed,
                dynamic,
                resting_order.get_trader_index(),
                !is_bid,
                true,
                amount_atoms,
            )?;
        }
        remove_order_from_tree_and_free(fixed, dynamic, order_index, is_bid)?;

        Ok(())
    }
}

#[cfg(feature = "certora")]
fn set_payload_order(dynamic: &mut [u8], free_address: DataIndex) {
    get_mut_helper_order(dynamic, free_address)
        .set_payload_type(MarketDataTreeNodeType::RestingOrder as u8);
}

#[cfg(feature = "certora")]
fn add_to_orderbook_balance(fixed: &mut MarketFixed, dynamic: &mut [u8], order_index: DataIndex) {
    // Update the sum of orderbook balance.
    let resting_order = get_helper_order(dynamic, order_index).get_value();
    let (base_amount, quote_amount) = match resting_order.get_orderbook_atoms() {
        Ok(result) => result,
        // make errors nondet(), so we can see the violation
        Err(_) => (nondet(), nondet()),
    };
    fixed.orderbook_base_atoms = fixed.orderbook_base_atoms.saturating_add(base_amount);
    fixed.orderbook_quote_atoms = fixed.orderbook_quote_atoms.saturating_add(quote_amount);
}

#[cfg(feature = "certora")]
fn remove_from_orderbook_balance(
    fixed: &mut MarketFixed,
    dynamic: &mut [u8],
    order_index: DataIndex,
) {
    // Update the sum of orderbook balance.
    let resting_order = get_helper_order(dynamic, order_index).get_value();
    let (base_amount, quote_amount) = match resting_order.get_orderbook_atoms() {
        Ok(result) => result,
        // make errors nondet(), so we can see the violation
        Err(_) => (nondet(), nondet()),
    };
    fixed.orderbook_base_atoms = fixed.orderbook_base_atoms.saturating_sub(base_amount);
    fixed.orderbook_quote_atoms = fixed.orderbook_quote_atoms.saturating_sub(quote_amount);
}

#[inline(always)]
fn remove_order_from_tree(
    fixed: &mut MarketFixed,
    dynamic: &mut [u8],
    order_index: DataIndex,
    is_bids: bool,
) -> ProgramResult {
    #[cfg(feature = "certora")]
    remove_from_orderbook_balance(fixed, dynamic, order_index);
    let mut tree: Bookside = if is_bids {
        Bookside::new(dynamic, fixed.bids_root_index, fixed.bids_best_index)
    } else {
        Bookside::new(dynamic, fixed.asks_root_index, fixed.asks_best_index)
    };
    tree.remove_by_index(order_index);

    // Possibly changes the root and/or best.
    if is_bids {
        trace!(
            "remove order bid root:{}->{} max:{}->{}",
            fixed.bids_root_index,
            tree.get_root_index(),
            fixed.bids_best_index,
            tree.get_max_index()
        );
        fixed.bids_root_index = tree.get_root_index();
        fixed.bids_best_index = tree.get_max_index();
    } else {
        trace!(
            "remove order ask root:{}->{} max:{}->{}",
            fixed.asks_root_index,
            tree.get_root_index(),
            fixed.asks_best_index,
            tree.get_max_index()
        );
        fixed.asks_root_index = tree.get_root_index();
        fixed.asks_best_index = tree.get_max_index();
    }
    Ok(())
}

// Remove order from the tree, free the block.
#[cfg_attr(
    feature = "certora",
    cvt_hook_end(remove_order_from_tree_and_free_was_called())
)]
#[inline(always)]
fn remove_order_from_tree_and_free(
    fixed: &mut MarketFixed,
    dynamic: &mut [u8],
    order_index: DataIndex,
    is_bids: bool,
) -> ProgramResult {
    remove_order_from_tree(fixed, dynamic, order_index, is_bids)?;
    // Separate release functions because certora needs that.
    if is_bids {
        release_address_on_market_fixed_for_bid_order(fixed, dynamic, order_index);
    } else {
        release_address_on_market_fixed_for_ask_order(fixed, dynamic, order_index);
    }
    Ok(())
}

#[allow(unused_variables)]
#[inline(always)]
pub fn update_balance(
    fixed: &mut MarketFixed,
    dynamic: &mut [u8],
    trader_index: DataIndex,
    is_base: bool,
    is_increase: bool,
    amount_atoms: u64,
) -> ProgramResult {
    let claimed_seat: &mut ClaimedSeat = get_mut_helper_seat(dynamic, trader_index).get_mut_value();

    trace!("update_balance_by_trader_index idx:{trader_index} base:{is_base} inc:{is_increase} amount:{amount_atoms}");

    // Update the sum of withdrawable balance.
    // Subtract the current value from the sum here and at the end of the function, add
    // the new value to the sum.
    #[cfg(feature = "certora")]
    {
        fixed.withdrawable_base_atoms = fixed
            .withdrawable_base_atoms
            .saturating_sub(claimed_seat.base_withdrawable_balance);
        fixed.withdrawable_quote_atoms = fixed
            .withdrawable_quote_atoms
            .saturating_sub(claimed_seat.quote_withdrawable_balance);
    }

    if is_base {
        if is_increase {
            claimed_seat.base_withdrawable_balance = claimed_seat
                .base_withdrawable_balance
                .checked_add(BaseAtoms::new(amount_atoms))?;
        } else {
            require!(
                claimed_seat.base_withdrawable_balance >= BaseAtoms::new(amount_atoms),
                ProgramError::InsufficientFunds,
                "Not enough base atoms. Has {}, needs {}",
                claimed_seat.base_withdrawable_balance,
                amount_atoms
            )?;
            claimed_seat.base_withdrawable_balance = claimed_seat
                .base_withdrawable_balance
                .checked_sub(BaseAtoms::new(amount_atoms))?;
        }
    } else if is_increase {
        claimed_seat.quote_withdrawable_balance = claimed_seat
            .quote_withdrawable_balance
            .checked_add(QuoteAtoms::new(amount_atoms))?;
    } else {
        require!(
            claimed_seat.quote_withdrawable_balance >= QuoteAtoms::new(amount_atoms),
            ProgramError::InsufficientFunds,
            "Not enough quote atoms. Has {}, needs {}",
            claimed_seat.quote_withdrawable_balance,
            amount_atoms
        )?;
        claimed_seat.quote_withdrawable_balance = claimed_seat
            .quote_withdrawable_balance
            .checked_sub(QuoteAtoms::new(amount_atoms))?;
    }

    // Update the sum of withdrawable balance, second part.
    #[cfg(feature = "certora")]
    {
        fixed.withdrawable_base_atoms = fixed
            .withdrawable_base_atoms
            .saturating_add(claimed_seat.base_withdrawable_balance);
        fixed.withdrawable_quote_atoms = fixed
            .withdrawable_quote_atoms
            .saturating_add(claimed_seat.quote_withdrawable_balance);
    }

    Ok(())
}

fn record_volume_by_trader_index(
    dynamic: &mut [u8],
    trader_index: DataIndex,
    amount_atoms: QuoteAtoms,
) {
    let claimed_seat: &mut ClaimedSeat = get_mut_helper_seat(dynamic, trader_index).get_mut_value();
    claimed_seat.quote_volume = claimed_seat.quote_volume.wrapping_add(amount_atoms);
}

#[cfg(not(feature = "certora"))]
#[inline(always)]
fn price_gt_by_one(hi: QuoteAtomsPerBaseAtom, lo: QuoteAtomsPerBaseAtom) -> bool {
    let (next_lo, carry) = lo.inner[0].overflowing_add(1);
    hi.inner[0] == next_lo && hi.inner[1] == lo.inner[1].wrapping_add(u64::from(carry))
}

#[cfg(not(feature = "certora"))]
#[inline(always)]
fn insert_order_in_place_into_tree(
    is_bid: bool,
    at_max: bool,
    fixed: &mut MarketFixed,
    dynamic: &mut [u8],
    order_index: DataIndex,
) {
    let mut tree: Bookside = if is_bid {
        Bookside::new(dynamic, fixed.bids_root_index, fixed.bids_best_index)
    } else {
        Bookside::new(dynamic, fixed.asks_root_index, fixed.asks_best_index)
    };
    if at_max {
        tree.insert_at_max_in_place(order_index);
    } else {
        tree.insert_in_place(order_index);
    }
    if is_bid {
        fixed.bids_root_index = tree.get_root_index();
        fixed.bids_best_index = tree.get_max_index();
    } else {
        fixed.asks_root_index = tree.get_root_index();
        fixed.asks_best_index = tree.get_max_index();
    }
}

#[cfg(not(feature = "certora"))]
#[inline(always)]
fn insert_order_at_max_into_tree(
    is_bid: bool,
    fixed: &mut MarketFixed,
    dynamic: &mut [u8],
    free_address: DataIndex,
    resting_order: &RestingOrder,
) {
    let mut tree: Bookside = if is_bid {
        Bookside::new(dynamic, fixed.bids_root_index, fixed.bids_best_index)
    } else {
        Bookside::new(dynamic, fixed.asks_root_index, fixed.asks_best_index)
    };
    tree.insert_at_max_with_payload_type::<{ MarketDataTreeNodeType::RestingOrder as u8 }>(
        free_address,
        *resting_order,
    );

    if is_bid {
        fixed.bids_root_index = tree.get_root_index();
        fixed.bids_best_index = tree.get_max_index();
    } else {
        fixed.asks_root_index = tree.get_root_index();
        fixed.asks_best_index = tree.get_max_index();
    }
}

#[inline(always)]
fn insert_order_into_tree(
    is_bid: bool,
    fixed: &mut MarketFixed,
    dynamic: &mut [u8],
    free_address: DataIndex,
    resting_order: &RestingOrder,
) {
    let mut tree: Bookside = if is_bid {
        Bookside::new(dynamic, fixed.bids_root_index, fixed.bids_best_index)
    } else {
        Bookside::new(dynamic, fixed.asks_root_index, fixed.asks_best_index)
    };
    #[cfg(not(feature = "certora"))]
    tree.insert_with_payload_type::<{ MarketDataTreeNodeType::RestingOrder as u8 }>(
        free_address,
        *resting_order,
    );
    #[cfg(feature = "certora")]
    tree.insert(free_address, *resting_order);

    if is_bid {
        trace!(
            "insert order bid {resting_order:?} root:{}->{} max:{}->{}->{}",
            fixed.bids_root_index,
            tree.get_root_index(),
            fixed.bids_best_index,
            tree.get_max_index(),
            tree.get_next_lower_index::<RestingOrder>(tree.get_max_index()),
        );
        fixed.bids_root_index = tree.get_root_index();
        fixed.bids_best_index = tree.get_max_index();
    } else {
        trace!(
            "insert order ask {resting_order:?} root:{}->{} max:{}->{}->{}",
            fixed.asks_root_index,
            tree.get_root_index(),
            fixed.asks_best_index,
            tree.get_max_index(),
            tree.get_next_lower_index::<RestingOrder>(tree.get_max_index()),
        );
        fixed.asks_root_index = tree.get_root_index();
        fixed.asks_best_index = tree.get_max_index();
    }
    #[cfg(feature = "certora")]
    add_to_orderbook_balance(fixed, dynamic, free_address);
}

fn get_next_candidate_match_index(
    fixed: &MarketFixed,
    dynamic: &[u8],
    current_maker_order_index: DataIndex,
    is_bid: bool,
) -> DataIndex {
    if is_bid {
        let tree: BooksideReadOnly =
            BooksideReadOnly::new(dynamic, fixed.asks_root_index, fixed.asks_best_index);
        let next_order_index: DataIndex =
            tree.get_next_lower_index::<RestingOrder>(current_maker_order_index);
        next_order_index
    } else {
        let tree: BooksideReadOnly =
            BooksideReadOnly::new(dynamic, fixed.bids_root_index, fixed.bids_best_index);
        let next_order_index: DataIndex =
            tree.get_next_lower_index::<RestingOrder>(current_maker_order_index);
        next_order_index
    }
}

fn remove_and_update_balances(
    fixed: &mut MarketFixed,
    dynamic: &mut [u8],
    order_to_remove_index: DataIndex,
    global_trade_accounts_opts: &[Option<GlobalTradeAccounts>; 2],
) -> ProgramResult {
    let resting_order_to_remove: &RestingOrder =
        get_helper_order(dynamic, order_to_remove_index).get_value();
    let order_to_remove_is_bid: bool = resting_order_to_remove.get_is_bid();

    // Global order balances are accounted for on the global accounts, not on the market.
    if resting_order_to_remove.is_global() {
        if order_to_remove_is_bid {
            remove_from_global(&global_trade_accounts_opts[1])?;
        } else {
            remove_from_global(&global_trade_accounts_opts[0])?;
        }
    } else {
        // Return the exact number of atoms if the resting order is an
        // ask. If the resting order is bid, multiply by price and round
        // in favor of the taker which here means up. The maker places
        // the minimum number of atoms required.
        let amount_atoms_to_return: u64 = if order_to_remove_is_bid {
            resting_order_to_remove
                .get_price()
                .checked_quote_for_base(resting_order_to_remove.get_num_base_atoms(), true)?
                .as_u64()
        } else {
            resting_order_to_remove.get_num_base_atoms().as_u64()
        };
        update_balance(
            fixed,
            dynamic,
            resting_order_to_remove.get_trader_index(),
            !order_to_remove_is_bid,
            true,
            amount_atoms_to_return,
        )?;
    }
    remove_order_from_tree_and_free(
        fixed,
        dynamic,
        order_to_remove_index,
        order_to_remove_is_bid,
    )?;
    Ok(())
}

#[cfg(any(test, feature = "no-clock"))]
pub fn create_empty_market(
    base_mint: &str,
    quote_mint: &str,
    base_decimals: u8,
    quote_decimals: u8,
    // Unused since this stopped building `Mint` structs, but kept in the
    // signature: the benchmarking harness in manifest-private calls this, and
    // it has to compile against more than one revision of this crate.
    _mint_authority: &Pubkey,
    market_key: &Pubkey,
) -> MarketFixed {
    // Values on the mints are not important, and the runtime's account type
    // cannot be built off chain, so this describes the mints by what a market
    // records of them: their addresses and decimals.
    use std::str::FromStr;
    let base_mint: Pubkey = Pubkey::from_str(base_mint).expect("Valid base mint");
    let quote_mint: Pubkey = Pubkey::from_str(quote_mint).expect("Valid quote mint");
    let (base_vault, base_vault_bump) = get_vault_address(market_key, &base_mint);
    let (quote_vault, quote_vault_bump) = get_vault_address(market_key, &quote_mint);
    MarketFixed::new_empty_from_mint_parts(
        &base_mint,
        base_decimals,
        &quote_mint,
        quote_decimals,
        base_vault,
        base_vault_bump,
        quote_vault,
        quote_vault_bump,
    )
}

#[path = "market_defrag.rs"]
mod defrag;
