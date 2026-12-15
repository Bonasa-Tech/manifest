use crate::ManifestWrapperInstruction;
use solana_program::{
    instruction::{AccountMeta, Instruction},
    pubkey::Pubkey,
};

/// Close the wrapper and send its lamports to the signing fee collector. Supply every
/// tracked market, including any retired markets, in any order.
pub fn close_instruction(wrapper_state: &Pubkey, markets: &[Pubkey]) -> Instruction {
    let mut accounts: Vec<AccountMeta> = vec![
        AccountMeta::new(*wrapper_state, false),
        AccountMeta::new(crate::COLLECTOR, true),
    ];
    accounts.extend(
        markets
            .iter()
            .map(|market| AccountMeta::new_readonly(*market, false)),
    );
    Instruction {
        program_id: crate::id(),
        accounts,
        data: ManifestWrapperInstruction::Close.to_vec(),
    }
}
