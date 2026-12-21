import { rejects } from 'node:assert/strict';
import { assert } from 'chai';
import {
  type TransactionMessageBytes,
  AccountRole,
  blockhash,
  decompileTransactionMessage,
  getCompiledTransactionMessageDecoder,
  getTransactionDecoder,
} from '@solana/kit';
import {
  ComputeBudgetProgram,
  PublicKey,
  TransactionInstruction,
} from '@solana/web3.js';
import { buildV1Transaction } from '../src/utils/buildV1Transaction';

const key = (n: number) => new PublicKey(new Uint8Array(32).fill(n));
const payer = key(1);
const lifetime = {
  blockhash: blockhash(key(2).toBase58()),
  lastValidBlockHeight: 123n,
};
const instruction = new TransactionInstruction({
  programId: key(3),
  keys: [
    { pubkey: key(4), isSigner: true, isWritable: false },
    { pubkey: key(5), isSigner: false, isWritable: true },
  ],
  data: Buffer.from([7, 8, 9]),
});

function decode(bytes: TransactionMessageBytes) {
  const message = getCompiledTransactionMessageDecoder().decode(bytes);
  if (message.version !== 1) throw new Error('Expected V1');
  return decompileTransactionMessage(message);
}

describe('buildV1Transaction', () => {
  it('only adjusts the unit limit between simulation and signing', async () => {
    const second = new TransactionInstruction({
      programId: key(6),
      keys: [],
      data: Buffer.from([10]),
    });
    let wire = '';
    const tx = await buildV1Transaction([instruction, second], {
      payer,
      lifetime,
      priorityFeeLamports: 1234n,
      simulate: async (encoded) => {
        wire = encoded;
        return { value: { err: null, unitsConsumed: 100001n } };
      },
    });
    const probe = decode(
      getTransactionDecoder().decode(
        Uint8Array.from(Buffer.from(wire, 'base64')),
      ).messageBytes,
    );
    const output = decode(tx.messageBytes);
    assert.deepEqual(probe.config, {
      priorityFeeLamports: 1234n,
      computeUnitLimit: 1_400_000,
      loadedAccountsDataSizeLimit: 16 * 1024 * 1024,
    });
    assert.deepEqual(output, {
      ...probe,
      config: { ...probe.config, computeUnitLimit: 110002 },
    });
    assert.deepEqual(
      output.instructions.map((ix) => ix.programAddress),
      [key(3).toBase58(), key(6).toBase58()],
    );
    assert.deepEqual(
      output.instructions[0].accounts?.map((a) => a.role),
      [AccountRole.READONLY_SIGNER, AccountRole.WRITABLE],
    );
    assert.deepEqual(Array.from(output.instructions[0].data!), [7, 8, 9]);
    assert.deepEqual(tx.lifetimeConstraint, lifetime);
    assert.deepEqual(tx.signatures, {
      [payer.toBase58()]: null,
      [key(4).toBase58()]: null,
    });
  });

  it('keeps the requested account data limit in both V1 messages', async () => {
    for (const loadedAccountsDataSizeLimit of [
      1,
      2_500_000,
      64 * 1024 * 1024,
    ]) {
      const tx = await buildV1Transaction([instruction], {
        payer,
        lifetime,
        loadedAccountsDataSizeLimit,
        simulate: async (wire) => {
          const probe = getTransactionDecoder().decode(
            Uint8Array.from(Buffer.from(wire, 'base64')),
          );
          assert.equal(
            decode(probe.messageBytes).config?.loadedAccountsDataSizeLimit,
            loadedAccountsDataSizeLimit,
          );
          return { value: { err: null, unitsConsumed: 100n } };
        },
      });
      assert.equal(
        decode(tx.messageBytes).config?.loadedAccountsDataSizeLimit,
        loadedAccountsDataSizeLimit,
      );
    }
  });

  it('caps headroom at the supplied ceiling', async () => {
    const tx = await buildV1Transaction([instruction], {
      payer,
      lifetime,
      computeUnitLimit: 500000,
      simulate: async () => ({ value: { err: null, unitsConsumed: 499999n } }),
    });
    assert.equal(decode(tx.messageBytes).config?.computeUnitLimit, 500000);
  });

  it('rejects invalid budgets and instructions before simulation', async () => {
    const options = {
      payer,
      lifetime,
      simulate: async (): Promise<never> => {
        throw new Error('Unexpected simulation');
      },
    };
    await rejects(buildV1Transaction([], options), /at least one instruction/);
    await rejects(
      buildV1Transaction(
        [ComputeBudgetProgram.setComputeUnitLimit({ units: 10 })],
        options,
      ),
      /budget in the options/,
    );
    for (const computeUnitLimit of [0, -1, 1400001, 1.5]) {
      await rejects(
        buildV1Transaction([instruction], { ...options, computeUnitLimit }),
        /computeUnitLimit/,
      );
    }
    for (const loadedAccountsDataSizeLimit of [
      0,
      -1,
      1.5,
      NaN,
      Infinity,
      64 * 1024 * 1024 + 1,
    ]) {
      await rejects(
        buildV1Transaction([instruction], {
          ...options,
          loadedAccountsDataSizeLimit,
        }),
        /loadedAccountsDataSizeLimit/,
      );
    }
    for (const priorityFeeLamports of [-1n, 1n << 64n]) {
      await rejects(
        buildV1Transaction([instruction], { ...options, priorityFeeLamports }),
        /priorityFeeLamports/,
      );
    }
  });

  it('rejects failed simulations and unusable estimates', async () => {
    for (const unitsConsumed of [undefined, 0n, 1400001n]) {
      await rejects(
        buildV1Transaction([instruction], {
          payer,
          lifetime,
          simulate: async () => ({ value: { err: null, unitsConsumed } }),
        }),
        /Invalid simulation unitsConsumed/,
      );
    }
    await rejects(
      buildV1Transaction([instruction], {
        payer,
        lifetime,
        simulate: async () => ({
          value: { err: 'BlockhashNotFound', unitsConsumed: 20n },
        }),
      }),
      /simulation failed/,
    );
  });
});
