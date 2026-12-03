import { assert } from 'chai';
import { PublicKey } from '@solana/web3.js';
import {
  isAnchorQuote,
  parseLlamaPrices,
  scaledUiMultiplier,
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
    assert.equal(scaledUiMultiplier(mint, 99), 1);
    assert.equal(scaledUiMultiplier(mint, 100), 8);
    assert.equal(scaledUiMultiplier({ info: {} }, 100), 1);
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
