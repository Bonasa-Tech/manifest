import { PublicKey } from '@solana/web3.js';
import { assert } from 'chai';
import { STABLECOIN_MINTS } from '../../../scripts/stats_utils/constants';
import { fetchBtcPriceFromCoinGecko } from '../../../scripts/stats_utils/utils';

describe('Stats server pricing', () => {
  const originalFetch = globalThis.fetch;
  const mockFetch = (respond: () => Promise<unknown>): void => {
    globalThis.fetch = respond as unknown as typeof fetch;
  };

  afterEach(() => {
    globalThis.fetch = originalFetch;
  });

  it('lists only valid stablecoin mints', () => {
    for (const mint of STABLECOIN_MINTS) {
      assert.equal(new PublicKey(mint).toBase58(), mint);
    }
  });

  it('reads the BTC price', async () => {
    mockFetch(async () => ({
      json: async () => ({ bitcoin: { usd: 50_000 } }),
    }));
    assert.equal(await fetchBtcPriceFromCoinGecko(), 50_000);
  });

  it('returns 0 when the BTC price is not available', async () => {
    mockFetch(async () => ({ json: async () => ({ status: 'rate limited' }) }));
    assert.equal(await fetchBtcPriceFromCoinGecko(), 0);
    mockFetch(async () => {
      throw new Error('timeout');
    });
    assert.equal(await fetchBtcPriceFromCoinGecko(), 0);
  });
});
