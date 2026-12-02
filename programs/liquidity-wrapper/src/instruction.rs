use manifest::validation::{get_global_address, get_global_vault_address, get_vault_address};
use num_enum::TryFromPrimitive;
use shank::ShankInstruction;
use solana_program::{
    instruction::{AccountMeta, Instruction},
    pubkey::Pubkey,
};

use crate::state::{get_position_address, get_trader_address, Price, PRICE_BYTES};

/// Instructions available for the Manifest liquidity-wrapper program
///
/// Instruction data is the tag byte followed by raw little-endian bytes, not
/// Borsh, so each variant documents its own data.
#[repr(u8)]
#[derive(TryFromPrimitive, Debug, Copy, Clone, ShankInstruction, PartialEq, Eq)]
#[rustfmt::skip]
pub enum PositionInstruction {
    /// Data: created_at u32 (unix seconds), opening price (see [`Price`]: mantissa u32,
    /// exponent i8), then the ladder bytes to the end, all little-endian.
    ///
    /// Creates the position and its trader, funds the trader to the rent
    /// minimum and claims the trader's seat on the market (the owner pays
    /// for the market's growth). Refused on a Token-2022 mint with a
    /// transfer fee config, a transfer hook program, accounts frozen by
    /// default or non-transferable tokens (`ERROR_UNSUPPORTED_MINT`).
    #[account(0, writable, signer, name = "owner", desc = "Owner of the position, pays rent")]
    #[account(1, writable, name = "position", desc = "Position PDA, seeds are [b'position', owner, market, created_at as u32 le bytes]")]
    #[account(2, writable, name = "trader", desc = "Trader PDA, seeds are [b'trader', position]")]
    #[account(3, writable, name = "market", desc = "Account holding all market state")]
    #[account(4, name = "system_program", desc = "System program")]
    #[account(5, name = "manifest_program", desc = "Manifest program")]
    #[account(6, name = "base_mint", desc = "Base mint")]
    #[account(7, name = "quote_mint", desc = "Quote mint")]
    CreatePosition = 0,

    /// Data: u16 order indices, little-endian, to the end.
    ///
    /// Places these orders of the ladder: pulls exactly what they need from
    /// the owner's token accounts into the seat and lays them as reverse
    /// orders, nearest the opening price first. An order already placed
    /// fails the whole instruction, and so does one that traded more than 1%
    /// of its size against the book on the way in (`ERROR_ORDER_CROSSED`),
    /// and a batch after which some order is out while a nearer one of its
    /// side is not (`ERROR_NOT_NEAREST_FIRST`): the ladder goes out from the
    /// opening price outwards, so its own flipped orders never stand in the
    /// way. Refused once closing began (a CancelOrders recorded the closing
    /// price). Claims the seat again if a Manifest defrag reclaimed it while
    /// it was empty.
    ///
    /// Accounts 0 to 15 are the ones [`TradingAccounts`] builds. Manifest's
    /// global accounts of each mint may not exist, but are still passed.
    #[account(0, writable, signer, name = "owner", desc = "Owner of the position")]
    #[account(1, writable, name = "position", desc = "Position PDA")]
    #[account(2, writable, name = "trader", desc = "Trader PDA, seeds are [b'trader', position]")]
    #[account(3, writable, name = "market", desc = "Account holding all market state")]
    #[account(4, name = "system_program", desc = "System program")]
    #[account(5, name = "manifest_program", desc = "Manifest program")]
    #[account(6, name = "base_mint", desc = "Base mint")]
    #[account(7, name = "quote_mint", desc = "Quote mint")]
    #[account(8, writable, name = "owner_base", desc = "Owner base token account")]
    #[account(9, writable, name = "owner_quote", desc = "Owner quote token account")]
    #[account(10, writable, name = "trader_base", desc = "Base token account the trader PDA owns")]
    #[account(11, writable, name = "trader_quote", desc = "Quote token account the trader PDA owns")]
    #[account(12, writable, name = "base_vault", desc = "Base vault PDA, seeds are [b'vault', market, base_mint]")]
    #[account(13, writable, name = "quote_vault", desc = "Quote vault PDA, seeds are [b'vault', market, quote_mint]")]
    #[account(14, name = "base_token_program", desc = "Token program(22) base")]
    #[account(15, name = "quote_token_program", desc = "Token program(22) quote")]
    #[account(16, writable, name = "base_global", desc = "Base global account")]
    #[account(17, writable, name = "base_global_vault", desc = "Base global vault")]
    #[account(18, writable, name = "quote_global", desc = "Quote global account")]
    #[account(19, writable, name = "quote_global_vault", desc = "Quote global vault")]
    PlaceOrders = 1,

    /// Data: closing price (mantissa u32, exponent i8), set, unless a
    /// CancelOrders or ClosePosition recorded one already, when it is ignored
    /// and may be left zero; then u32 market indices
    /// of the seat's orders, as for CancelOrders.
    ///
    /// Cancels the seat's orders at these indices, withdraws the seat's
    /// balances to the owner, closes the trader's token accounts and returns
    /// the trader's lamports, then writes the closing snapshot. A trader
    /// token account that does not exist is fine when the seat holds nothing
    /// on its side. Its cost follows the list, not the book, so it cannot
    /// tell whether the seat still holds orders it was not given: one that
    /// flipped in after the client read the book, or that a Manifest defrag
    /// moved. A position therefore stays sweepable after closing:
    /// CancelOrders and ClosePosition still work on it, and a later
    /// ClosePosition adds what it withdraws to the closing snapshot, keeping
    /// its time and price.
    ///
    /// The accounts are the ones [`TradingAccounts`] builds.
    #[account(0, writable, signer, name = "owner", desc = "Owner of the position")]
    #[account(1, writable, name = "position", desc = "Position PDA")]
    #[account(2, writable, name = "trader", desc = "Trader PDA, seeds are [b'trader', position]")]
    #[account(3, writable, name = "market", desc = "Account holding all market state")]
    #[account(4, name = "system_program", desc = "System program")]
    #[account(5, name = "manifest_program", desc = "Manifest program")]
    #[account(6, name = "base_mint", desc = "Base mint")]
    #[account(7, name = "quote_mint", desc = "Quote mint")]
    #[account(8, writable, name = "owner_base", desc = "Owner base token account")]
    #[account(9, writable, name = "owner_quote", desc = "Owner quote token account")]
    #[account(10, writable, name = "trader_base", desc = "Base token account the trader PDA owns")]
    #[account(11, writable, name = "trader_quote", desc = "Quote token account the trader PDA owns")]
    #[account(12, writable, name = "base_vault", desc = "Base vault PDA, seeds are [b'vault', market, base_mint]")]
    #[account(13, writable, name = "quote_vault", desc = "Quote vault PDA, seeds are [b'vault', market, quote_mint]")]
    #[account(14, name = "base_token_program", desc = "Token program(22) base")]
    #[account(15, name = "quote_token_program", desc = "Token program(22) quote")]
    ClosePosition = 2,

    /// Data: closing price (mantissa u32, exponent i8), set, unless a
    /// CancelOrders or ClosePosition recorded one already, when it is ignored
    /// and may be left zero; then u32 market indices of the seat's orders,
    /// strictly increasing, little-endian, to the end.
    ///
    /// Cancels the seat's orders at these indices, for ladders too long to
    /// cancel inside one ClosePosition. Its cost follows the list, not the
    /// book; indices that no longer hold an order of the seat are skipped.
    /// The first one records the closing price, which later CancelOrders and
    /// ClosePosition keep.
    #[account(0, signer, name = "owner", desc = "Owner of the position")]
    #[account(1, writable, name = "position", desc = "Position PDA")]
    #[account(2, writable, name = "trader", desc = "Trader PDA, seeds are [b'trader', position]")]
    #[account(3, writable, name = "market", desc = "Account holding all market state")]
    #[account(4, name = "system_program", desc = "System program")]
    #[account(5, name = "manifest_program", desc = "Manifest program")]
    CancelOrders = 3,
}

/// created_at + price, before the ladder.
pub const CREATE_FIXED_DATA_LEN: usize = 4 + PRICE_BYTES;

pub fn create_position_instruction(
    owner: &Pubkey,
    market: &Pubkey,
    base_mint: &Pubkey,
    quote_mint: &Pubkey,
    created_at: u32,
    price: Price,
    ladder: &[u8],
) -> Instruction {
    let (position, _) = get_position_address(owner, market, created_at);
    let (trader, _) = get_trader_address(&position);
    let mut data = vec![PositionInstruction::CreatePosition as u8];
    data.extend_from_slice(&created_at.to_le_bytes());
    data.extend_from_slice(&price.to_bytes());
    data.extend_from_slice(ladder);
    Instruction {
        program_id: crate::ID,
        accounts: vec![
            AccountMeta::new(*owner, true),
            AccountMeta::new(position, false),
            AccountMeta::new(trader, false),
            AccountMeta::new(*market, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
            AccountMeta::new_readonly(manifest::ID, false),
            AccountMeta::new_readonly(*base_mint, false),
            AccountMeta::new_readonly(*quote_mint, false),
        ],
        data,
    }
}

/// The accounts PlaceOrders and ClosePosition take, in this order:
/// 0 owner [signer, writable], 1 position [writable], 2 trader [writable],
/// 3 market [writable], 4 system program, 5 Manifest program, 6 base mint,
/// 7 quote mint, 8 owner base token [writable], 9 owner quote token
/// [writable], 10 trader base token [writable], 11 trader quote token
/// [writable], 12 base vault [writable], 13 quote vault [writable], 14 base
/// token program, 15 quote token program.
///
/// The trader's token accounts are any token accounts the trader owns, in
/// practice its associated ones, created by the client.
pub struct TradingAccounts {
    pub owner: Pubkey,
    pub position: Pubkey,
    pub market: Pubkey,
    pub base_mint: Pubkey,
    pub quote_mint: Pubkey,
    pub owner_base: Pubkey,
    pub owner_quote: Pubkey,
    pub trader_base: Pubkey,
    pub trader_quote: Pubkey,
    pub base_token_program: Pubkey,
    pub quote_token_program: Pubkey,
}

impl TradingAccounts {
    fn metas(&self) -> Vec<AccountMeta> {
        let (trader, _) = get_trader_address(&self.position);
        vec![
            AccountMeta::new(self.owner, true),
            AccountMeta::new(self.position, false),
            AccountMeta::new(trader, false),
            AccountMeta::new(self.market, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
            AccountMeta::new_readonly(manifest::ID, false),
            AccountMeta::new_readonly(self.base_mint, false),
            AccountMeta::new_readonly(self.quote_mint, false),
            AccountMeta::new(self.owner_base, false),
            AccountMeta::new(self.owner_quote, false),
            AccountMeta::new(self.trader_base, false),
            AccountMeta::new(self.trader_quote, false),
            AccountMeta::new(get_vault_address(&self.market, &self.base_mint).0, false),
            AccountMeta::new(get_vault_address(&self.market, &self.quote_mint).0, false),
            AccountMeta::new_readonly(self.base_token_program, false),
            AccountMeta::new_readonly(self.quote_token_program, false),
        ]
    }
}

/// PlaceOrders, with each mint's Manifest global account and global vault
/// after the trading accounts.
pub fn place_orders_instruction(accounts: &TradingAccounts, orders: &[u16]) -> Instruction {
    let mut data = vec![PositionInstruction::PlaceOrders as u8];
    for k in orders {
        data.extend_from_slice(&k.to_le_bytes());
    }
    let mut metas = accounts.metas();
    for mint in [&accounts.base_mint, &accounts.quote_mint] {
        metas.push(AccountMeta::new(get_global_address(mint).0, false));
        metas.push(AccountMeta::new(get_global_vault_address(mint).0, false));
    }
    Instruction {
        program_id: crate::ID,
        accounts: metas,
        data,
    }
}

pub fn close_position_instruction(
    accounts: &TradingAccounts,
    price: Price,
    indices: &[u32],
) -> Instruction {
    let mut data = vec![PositionInstruction::ClosePosition as u8];
    data.extend_from_slice(&price.to_bytes());
    for i in indices {
        data.extend_from_slice(&i.to_le_bytes());
    }
    Instruction {
        program_id: crate::ID,
        accounts: accounts.metas(),
        data,
    }
}

pub fn cancel_orders_instruction(
    owner: &Pubkey,
    position: &Pubkey,
    market: &Pubkey,
    price: Price,
    indices: &[u32],
) -> Instruction {
    let (trader, _) = get_trader_address(position);
    let mut data = vec![PositionInstruction::CancelOrders as u8];
    data.extend_from_slice(&price.to_bytes());
    for i in indices {
        data.extend_from_slice(&i.to_le_bytes());
    }
    Instruction {
        program_id: crate::ID,
        accounts: vec![
            AccountMeta::new_readonly(*owner, true),
            AccountMeta::new(*position, false),
            AccountMeta::new(trader, false),
            AccountMeta::new(*market, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
            AccountMeta::new_readonly(manifest::ID, false),
        ],
        data,
    }
}
