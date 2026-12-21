import type {
  Base64EncodedWireTransaction,
  BlockhashLifetimeConstraint,
  Transaction,
  TransactionWithBlockhashLifetime,
} from '@solana/kit';
import {
  ComputeBudgetProgram,
  PublicKey,
  TransactionInstruction,
} from '@solana/web3.js';

const MAX_COMPUTE_UNITS = 1_400_000;
const MAX_LOADED_ACCOUNTS_DATA_SIZE = 64 * 1024 * 1024;

export interface V1TransactionOptions {
  payer: PublicKey;
  lifetime: BlockhashLifetimeConstraint;
  /** Total lamports for this transaction, independent of the unit limit. */
  priorityFeeLamports?: bigint;
  /** Ceiling for both simulation and execution. Defaults to 1,400,000. */
  computeUnitLimit?: number;
  /** Maximum loaded account data in bytes. Defaults to 16 MiB. */
  loadedAccountsDataSizeLimit?: number;
  /** Simulate the unsigned transaction without checking signatures. */
  simulate: (wire: Base64EncodedWireTransaction) => Promise<{
    value: { err: unknown; unitsConsumed?: bigint };
  }>;
}

/**
 * Prepare Manifest instructions for a V1-capable wallet. Simulate once and
 * reserve 10% above measured usage without exceeding the caller's ceiling.
 * No signing or submission takes place here.
 */
export async function buildV1Transaction(
  instructions: readonly TransactionInstruction[],
  {
    payer,
    lifetime,
    priorityFeeLamports,
    computeUnitLimit = MAX_COMPUTE_UNITS,
    loadedAccountsDataSizeLimit = 16 * 1024 * 1024,
    simulate,
  }: V1TransactionOptions,
): Promise<Transaction & TransactionWithBlockhashLifetime> {
  if (!instructions.length)
    throw new Error('Expected at least one instruction');
  if (
    !Number.isInteger(computeUnitLimit) ||
    computeUnitLimit < 1 ||
    computeUnitLimit > MAX_COMPUTE_UNITS
  ) {
    throw new RangeError('computeUnitLimit must be between 1 and 1,400,000');
  }
  if (
    !Number.isInteger(loadedAccountsDataSizeLimit) ||
    loadedAccountsDataSizeLimit < 1 ||
    loadedAccountsDataSizeLimit > MAX_LOADED_ACCOUNTS_DATA_SIZE
  ) {
    throw new RangeError(
      'loadedAccountsDataSizeLimit must be an integer from 1 byte to 64 MiB',
    );
  }
  if (
    priorityFeeLamports !== undefined &&
    (priorityFeeLamports < 0n || priorityFeeLamports > 0xffff_ffff_ffff_ffffn)
  ) {
    throw new RangeError('priorityFeeLamports must fit in a u64');
  }

  const kit: typeof import('@solana/kit') = await import('@solana/kit');
  const { AccountRole, address } = kit;
  const converted = instructions.map(({ programId, keys, data }) => {
    if (programId.equals(ComputeBudgetProgram.programId)) {
      throw new Error('Set the V1 budget in the options, not in instructions');
    }
    return {
      programAddress: address(programId.toBase58()),
      accounts: keys.map(({ pubkey, isSigner, isWritable }) => ({
        address: address(pubkey.toBase58()),
        role: isSigner
          ? isWritable
            ? AccountRole.WRITABLE_SIGNER
            : AccountRole.READONLY_SIGNER
          : isWritable
            ? AccountRole.WRITABLE
            : AccountRole.READONLY,
      })),
      data: new Uint8Array(data),
    };
  });

  const message = kit.pipe(
    kit.createTransactionMessage({ version: 1 }),
    (tx) => kit.setTransactionMessageFeePayer(address(payer.toBase58()), tx),
    (tx) => kit.setTransactionMessageLifetimeUsingBlockhash(lifetime, tx),
    (tx) => kit.appendTransactionMessageInstructions(converted, tx),
    (tx) =>
      kit.setTransactionMessageLoadedAccountsDataSizeLimit(
        loadedAccountsDataSizeLimit,
        tx,
      ),
    (tx) =>
      kit.setTransactionMessagePriorityFeeLamports(priorityFeeLamports, tx),
  );
  const probe = kit.setTransactionMessageComputeUnitLimit(
    computeUnitLimit,
    message,
  );
  kit.assertIsTransactionMessageWithinSizeLimit(probe);
  const { value } = await simulate(
    kit.getBase64EncodedWireTransaction(kit.compileTransaction(probe)),
  );
  if (value.err !== null) {
    throw new Error('V1 transaction simulation failed', { cause: value.err });
  }
  const consumed = Number(value.unitsConsumed);
  if (
    !Number.isSafeInteger(consumed) ||
    consumed <= 0 ||
    consumed > computeUnitLimit
  ) {
    throw new Error('Invalid simulation unitsConsumed');
  }
  const units = Math.min(computeUnitLimit, Math.ceil((consumed * 11) / 10));
  return kit.compileTransaction(
    kit.setTransactionMessageComputeUnitLimit(units, message),
  );
}
