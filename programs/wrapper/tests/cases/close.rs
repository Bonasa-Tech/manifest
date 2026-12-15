use std::rc::Rc;

use hypertree::{HyperTreeValueIteratorTrait, NIL};
use manifest::{
    program::{
        batch_update::PlaceOrderParams, batch_update_instruction, create_market_instructions,
        defrag_instruction_configured, get_dynamic_value_or,
    },
    state::{MarketValue, OrderType, RestingOrder, NO_EXPIRATION_LAST_VALID_SLOT},
};
use solana_account::Account;
use solana_keypair::Keypair;
use solana_program::{instruction::Instruction, pubkey::Pubkey};
use solana_program_test::{tokio, BanksClientError};
use solana_signer::Signer;
use solana_transaction::{InstructionError, TransactionError};
use wrapper::{
    instruction_builders::{
        claim_seat_instruction, close_instruction, create_wrapper_instructions,
    },
    processors::batch_upate::WrapperCancelOrderParams,
};

use super::sync::{ask, wrapper_account, wrapper_batch};
use crate::{send_tx_with_retry, TestFixture, Token, SOL_UNIT_SIZE};

async fn close_as(
    fixture: &TestFixture,
    authority: &Keypair,
    markets: &[Pubkey],
) -> Result<(), BanksClientError> {
    let fee_payer: &Keypair = &fixture.second_keypair;
    let mut instruction: Instruction = close_instruction(&fixture.wrapper.key, markets);
    instruction.accounts[1].pubkey = authority.pubkey();
    send_tx_with_retry(
        Rc::clone(&fixture.context),
        &[instruction],
        Some(&fee_payer.pubkey()),
        &[fee_payer, authority],
    )
    .await
}

#[tokio::test]
#[allow(deprecated)] // ProgramError::NotEnoughAccountKeys maps to the legacy InstructionError.
async fn close_requires_the_collector_and_no_owner_balances_or_orders() -> anyhow::Result<()> {
    let mut fixture: TestFixture = TestFixture::new().await;
    let owner: Keypair = fixture.payer_keypair().insecure_clone();
    let collector: Keypair = Keypair::new_from_array([42; 32]);
    fixture.claim_seat().await?;
    let second_market: Keypair = Keypair::new();
    let mut setup: Vec<Instruction> = create_market_instructions(
        &second_market.pubkey(),
        &fixture.sol_mint.key,
        &fixture.usdc_mint.key,
        &owner.pubkey(),
    )?;
    setup.push(claim_seat_instruction(
        &second_market.pubkey(),
        &owner.pubkey(),
        &fixture.wrapper.key,
    ));
    send_tx_with_retry(
        Rc::clone(&fixture.context),
        &setup,
        Some(&owner.pubkey()),
        &[&owner, &second_market],
    )
    .await?;
    let markets: [Pubkey; 2] = [second_market.pubkey(), fixture.market.key];

    let invalid_closes: [(&Keypair, &[Pubkey], InstructionError); 3] = [
        (
            &owner,
            markets.as_slice(),
            InstructionError::InvalidArgument,
        ),
        (
            &collector,
            &markets[..1],
            InstructionError::NotEnoughAccountKeys,
        ),
        (
            &collector,
            &[markets[0], markets[0]][..],
            InstructionError::NotEnoughAccountKeys,
        ),
    ];
    for (signer, supplied, expected) in invalid_closes {
        assert_eq!(
            close_as(&fixture, signer, supplied)
                .await
                .unwrap_err()
                .unwrap(),
            TransactionError::InstructionError(0, expected)
        );
    }

    fixture.deposit(Token::SOL, SOL_UNIT_SIZE).await?;
    assert_eq!(
        close_as(&fixture, &collector, &markets)
            .await
            .unwrap_err()
            .unwrap(),
        TransactionError::InstructionError(0, InstructionError::InvalidAccountData)
    );
    // The ask locks the whole deposit, leaving zero withdrawable balance.
    wrapper_batch(&fixture, vec![], vec![ask(1, 2)]).await?;
    assert_eq!(
        close_as(&fixture, &collector, &markets)
            .await
            .unwrap_err()
            .unwrap(),
        TransactionError::InstructionError(0, InstructionError::InvalidAccountData)
    );
    wrapper_batch(&fixture, vec![WrapperCancelOrderParams::new(1)], vec![]).await?;
    fixture.withdraw(Token::SOL, SOL_UNIT_SIZE).await?;

    // Reclaim the owner's empty seat while keeping the tracked market live.
    let reclaim: Instruction = defrag_instruction_configured(
        &second_market.pubkey(),
        &collector.pubkey(),
        &fixture.sol_mint.key,
        &fixture.usdc_mint.key,
        spl_token::id(),
        spl_token::id(),
        None,
        None,
        false,
    );
    send_tx_with_retry(
        Rc::clone(&fixture.context),
        &[reclaim],
        Some(&owner.pubkey()),
        &[&owner, &collector],
    )
    .await?;
    let second_account: Account = fixture.try_load(&second_market.pubkey()).await?.unwrap();
    let second_state: MarketValue = get_dynamic_value_or(&second_account.data)?;
    assert_eq!(second_state.get_trader_index(&owner.pubkey()), NIL);

    // Another trader can keep an order on the market where the owner still
    // has a seat. The collector can close the wrapper without cancelling it.
    let other: Keypair = fixture.second_keypair.insecure_clone();
    let other_wrapper: Keypair = Keypair::new();
    let mut setup: Vec<Instruction> =
        create_wrapper_instructions(&other.pubkey(), &other_wrapper.pubkey())?;
    setup.push(claim_seat_instruction(
        &fixture.market.key,
        &other.pubkey(),
        &other_wrapper.pubkey(),
    ));
    send_tx_with_retry(
        Rc::clone(&fixture.context),
        &setup,
        Some(&other.pubkey()),
        &[&other, &other_wrapper],
    )
    .await?;
    fixture
        .deposit_for_keypair_with_wrapper(
            Token::SOL,
            SOL_UNIT_SIZE,
            &other,
            &other_wrapper.pubkey(),
        )
        .await?;
    let place: Instruction = batch_update_instruction(
        &fixture.market.key,
        &other.pubkey(),
        None,
        vec![],
        vec![PlaceOrderParams::new(
            SOL_UNIT_SIZE,
            2,
            -3,
            false,
            OrderType::Limit,
            NO_EXPIRATION_LAST_VALID_SLOT,
        )],
        None,
        None,
        None,
        None,
    );
    send_tx_with_retry(
        Rc::clone(&fixture.context),
        &[place],
        Some(&other.pubkey()),
        &[&other],
    )
    .await?;
    fixture.market.reload().await;
    assert_ne!(fixture.market.market.get_trader_index(&owner.pubkey()), NIL);
    assert_eq!(
        fixture
            .market
            .market
            .get_asks()
            .iter::<RestingOrder>()
            .count(),
        1
    );

    let wrapper: Account = wrapper_account(&fixture).await;
    let owner_before: u64 = fixture.try_load(&owner.pubkey()).await?.unwrap().lamports;
    let collector_before: u64 = fixture
        .try_load(&collector.pubkey())
        .await?
        .unwrap()
        .lamports;
    close_as(&fixture, &collector, &markets).await?;
    assert!(fixture.try_load(&fixture.wrapper.key).await?.is_none());
    let owner_after: u64 = fixture.try_load(&owner.pubkey()).await?.unwrap().lamports;
    assert_eq!(owner_after, owner_before);
    let collector_after: u64 = fixture
        .try_load(&collector.pubkey())
        .await?
        .unwrap()
        .lamports;
    assert_eq!(collector_after - collector_before, wrapper.lamports);
    Ok(())
}
