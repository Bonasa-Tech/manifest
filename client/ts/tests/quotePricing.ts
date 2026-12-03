import { assert } from 'chai';
import { PublicKey } from '@solana/web3.js';
import {
  fetchUsdPrices,
  isAnchorQuote,
  MintScaleCache,
  parseLlamaPrices,
  scaledUiMultiplier,
  scaledUiState,
  withTimeout,
} from '../../../scripts/stats_utils/quotePricing';
import { STABLECOIN_MINTS } from '../../../scripts/stats_utils/constants';

describe('Quote pricing', () => {
  it('drops missing, invalid and low-confidence prices', () => {
    const prices = parseLlamaPrices({
      coins: {
        'solana:good': { price: 257.6, confidence: 0.99 },
        'solana:thin': { price: 1e9, confidence: 0.4 },
        'solana:zero': { price: 0, confidence: 0.99 },
        'solana:unscored': { price: 5 },
      },
    });
    assert.deepEqual([...prices], [['good', 257.6]]);
    assert.equal(parseLlamaPrices({}).size, 0);
  });

  it('applies the active scaled-UI multiplier', () => {
    const mint = {
      info: {
        extensions: [
          {
            extension: 'scaledUiAmountConfig',
            state: {
              multiplier: '1',
              newMultiplier: '8',
              newMultiplierEffectiveTimestamp: 100,
            },
          },
        ],
      },
    };
    assert.equal(scaledUiMultiplier(scaledUiState(mint), 99), 1);
    assert.equal(scaledUiMultiplier(scaledUiState(mint), 100), 8);
    assert.isNull(scaledUiState({ info: {} }));
    assert.equal(scaledUiMultiplier(null, 100), 1);
  });

  it('skips scaled mints, reads plain mints once, re-reads scaled hourly', async () => {
    const plain = new PublicKey(1).toBase58();
    const scaled = new PublicKey(2).toBase58();
    const reads: string[][] = [];
    const connection: any = {
      getMultipleParsedAccounts: async (keys: PublicKey[]) => {
        reads.push(keys.map((key) => key.toBase58()));
        return {
          value: keys.map((key) => ({
            data: {
              parsed: {
                info:
                  key.toBase58() === scaled
                    ? {
                        extensions: [
                          {
                            extension: 'scaledUiAmountConfig',
                            state: {
                              multiplier: '8',
                              newMultiplier: '8',
                              newMultiplierEffectiveTimestamp: 0,
                            },
                          },
                        ],
                      }
                    : {},
              },
            },
          })),
        };
      },
    };
    const realFetch = global.fetch;
    global.fetch = (async () => ({
      ok: true,
      json: async () => ({
        coins: {
          [`solana:${plain}`]: { price: 2, confidence: 0.99 },
          [`solana:${scaled}`]: { price: 3, confidence: 0.99 },
        },
      }),
    })) as any;
    try {
      const cache: MintScaleCache = new Map();
      const prices = await fetchUsdPrices(connection, [plain, scaled], cache);
      assert.equal(prices.get(plain), 2);
      assert.isFalse(prices.has(scaled));

      await fetchUsdPrices(connection, [plain, scaled], cache);
      assert.equal(reads.length, 1);

      cache.get(plain)!.fetchedMs -= 2 * 60 * 60 * 1000;
      cache.get(scaled)!.fetchedMs -= 2 * 60 * 60 * 1000;
      await fetchUsdPrices(connection, [plain, scaled], cache);
      assert.deepEqual(reads[1], [scaled]);
    } finally {
      global.fetch = realFetch;
    }
  });

  it('rejects a hung refresh and passes through a settled one', async () => {
    assert.equal(await withTimeout(Promise.resolve(1), 1_000), 1);
    let message = '';
    try {
      await withTimeout(new Promise(() => {}), 10);
    } catch (error) {
      message = (error as Error).message;
    }
    assert.equal(message, 'Timed out after 10ms');
  });

  it('has only valid stablecoin mints', () => {
    STABLECOIN_MINTS.forEach((mint) => {
      assert.equal(new PublicKey(mint).toBase58(), mint);
      assert.isTrue(isAnchorQuote(mint));
    });
  });
});
