use hypertree::{get_helper, DataIndex, HyperTreeValueIteratorTrait, NIL};
use manifest::{
    program::get_dynamic_account,
    quantities::{BaseAtoms, QuoteAtoms},
    require,
    state::{
        claimed_seat::ClaimedSeat, get_helper_seat, BooksideReadOnly, MarketFixed, MarketRef,
        RestingOrder, MARKET_FIXED_SIZE,
    },
    validation::{AccountViewExt, ManifestAccountInfo, Signer},
};
use pinocchio::{
    account::{AccountView, Ref},
    error::ProgramError,
    ProgramResult,
};
use solana_sdk_ids::system_program;

use crate::{
    loader::WrapperStateAccountInfo,
    market_info::MarketInfo,
    wrapper_state::{ManifestWrapperStateFixed, WRAPPER_FIXED_SIZE},
};

use super::shared::MarketInfosTreeReadOnly;

pub(crate) fn process_close(accounts: &[AccountView], data: &[u8]) -> ProgramResult {
    if !data.is_empty() {
        return Err(ProgramError::InvalidInstructionData);
    }
    let [wrapper, collector, markets @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    require!(
        wrapper.is_writable() && wrapper.data_len() >= WRAPPER_FIXED_SIZE,
        ProgramError::InvalidAccountData,
        "Expected a writable wrapper state"
    )?;
    let wrapper: WrapperStateAccountInfo = WrapperStateAccountInfo::new(wrapper)?;
    let collector: Signer = Signer::new_payer(collector)?;
    require!(
        *collector.pubkey() == crate::COLLECTOR && collector.pubkey() != wrapper.pubkey(),
        ProgramError::InvalidArgument,
        "Expected the writable fee collector"
    )?;
    {
        let wrapper_data: Ref<[u8]> = wrapper.try_borrow()?;
        let (header, dynamic): (&[u8], &[u8]) = wrapper_data.split_at(WRAPPER_FIXED_SIZE);
        let fixed: &ManifestWrapperStateFixed = get_helper(header, 0);
        let tracked_markets: MarketInfosTreeReadOnly =
            MarketInfosTreeReadOnly::new(dynamic, fixed.market_infos_root_index, NIL);
        for (_, info) in tracked_markets.iter::<MarketInfo>() {
            let market: &AccountView = markets
                .iter()
                .find(|account| account.pubkey() == &info.market)
                .ok_or(ProgramError::NotEnoughAccountKeys)?;
            // The wrapper recorded this address while it was a Manifest market.
            // A retired market may still have lamports sent to its old address.
            if market.data_len() == 0 && market.owner_pubkey() == system_program::id() {
                continue;
            }
            if market.data_len() < MARKET_FIXED_SIZE {
                return Err(ProgramError::InvalidAccountData);
            }
            let market: ManifestAccountInfo<MarketFixed> = ManifestAccountInfo::new(market)?;
            let market_data: Ref<[u8]> = market.try_borrow()?;
            let state: MarketRef = get_dynamic_account(&market_data);
            // Defrag can reclaim the seat and reuse its cached index.
            let trader_index: DataIndex = state.get_trader_index(&fixed.trader);
            if trader_index == NIL {
                continue;
            }
            let seat: &ClaimedSeat = get_helper_seat(state.dynamic, trader_index).get_value();
            require!(
                seat.base_withdrawable_balance == BaseAtoms::ZERO
                    && seat.quote_withdrawable_balance == QuoteAtoms::ZERO,
                ProgramError::InvalidAccountData,
                "Wrapper owner has a funded seat"
            )?;
            let bids: BooksideReadOnly = state.get_bids();
            let asks: BooksideReadOnly = state.get_asks();
            require!(
                !bids
                    .iter::<RestingOrder>()
                    .chain(asks.iter::<RestingOrder>())
                    .any(|(_, order)| order.get_trader_index() == trader_index),
                ProgramError::InvalidAccountData,
                "Wrapper owner has resting orders"
            )?;
        }
    }

    let collector_balance: u64 = collector
        .lamports()
        .checked_add(wrapper.lamports())
        .ok_or(ProgramError::ArithmeticOverflow)?;
    collector.info.set_lamports(collector_balance);
    wrapper.info.close()
}
