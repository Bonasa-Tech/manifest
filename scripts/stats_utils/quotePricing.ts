import { Connection, PublicKey } from '@solana/web3.js';
import { CBBTC_MINT, SOL_MINT, STABLECOIN_MINTS, WBTC_MINT } from './constants';

const PRICE_API: string = 'https://coins.llama.fi/prices/current/';
const PRICE_BATCH_SIZE: number = 50;
const MINT_BATCH_SIZE: number = 100;
const PRICE_TIMEOUT_MS: number = 10_000;
// Cap on a whole refresh, including RPC calls, which have no timeout.
export const PRICE_REFRESH_TIMEOUT_MS: number = 30_000;
// DefiLlama scores thin or disagreeing sources lower. Anyone can create a
// market, so low-confidence prices are treated as unknown.
const MIN_PRICE_CONFIDENCE: number = 0.9;

/** Reject if the promise has not settled within timeoutMs. */
export async function withTimeout<T>(
  promise: Promise<T>,
  timeoutMs: number,
): Promise<T> {
  let timer: NodeJS.Timeout | undefined;
  try {
    return await Promise.race([
      promise,
      new Promise<never>((_, reject) => {
        timer = setTimeout(
          () => reject(new Error(`Timed out after ${timeoutMs}ms`)),
          timeoutMs,
        );
      }),
    ]);
  } finally {
    clearTimeout(timer);
  }
}

export interface LlamaPrices {
  coins?: Record<string, { price?: number; confidence?: number }>;
}

/** Quotes the stats server already converts to USD from Manifest prices. */
export function isAnchorQuote(mint: string): boolean {
  return (
    STABLECOIN_MINTS.has(mint) ||
    mint === SOL_MINT ||
    mint === CBBTC_MINT ||
    mint === WBTC_MINT
  );
}

export function parseLlamaPrices(response: LlamaPrices): Map<string, number> {
  const prices: Map<string, number> = new Map();
  for (const [key, coin] of Object.entries(response.coins ?? {})) {
    if (
      typeof coin.price === 'number' &&
      Number.isFinite(coin.price) &&
      coin.price > 0 &&
      (coin.confidence ?? 0) >= MIN_PRICE_CONFIDENCE
    ) {
      prices.set(key.replace('solana:', ''), coin.price);
    }
  }
  return prices;
}

/** Active Token-2022 scaled-UI multiplier of a jsonParsed mint; 1 if none. */
export function scaledUiMultiplier(parsedMint: any, nowSec: number): number {
  const state = parsedMint?.info?.extensions?.find(
    (e: any) => e.extension === 'scaledUiAmountConfig',
  )?.state;
  if (!state) {
    return 1;
  }
  const multiplier: number = Number(
    nowSec >= Number(state.newMultiplierEffectiveTimestamp)
      ? state.newMultiplier
      : state.multiplier,
  );
  return Number.isFinite(multiplier) && multiplier > 0 ? multiplier : 1;
}

/**
 * USD prices per whole raw token. The API quotes scaled tokens (xStocks after a
 * split, for example) per UI unit while Manifest volume is in raw units, so
 * each price is multiplied by the mint's multiplier. Unpriced mints are absent.
 */
export async function fetchUsdPrices(
  connection: Connection,
  mints: string[],
): Promise<Map<string, number>> {
  const uiPrices: Map<string, number> = new Map();
  for (let i = 0; i < mints.length; i += PRICE_BATCH_SIZE) {
    const keys: string = mints
      .slice(i, i + PRICE_BATCH_SIZE)
      .map((mint: string) => `solana:${mint}`)
      .join(',');
    const response = await fetch(PRICE_API + keys, {
      signal: AbortSignal.timeout(PRICE_TIMEOUT_MS),
    });
    if (!response.ok) {
      throw new Error(`Price API HTTP ${response.status}`);
    }
    parseLlamaPrices((await response.json()) as LlamaPrices).forEach(
      (price: number, mint: string) => uiPrices.set(mint, price),
    );
  }

  const priced: string[] = [...uiPrices.keys()];
  const prices: Map<string, number> = new Map();
  const nowSec: number = Math.floor(Date.now() / 1000);
  for (let i = 0; i < priced.length; i += MINT_BATCH_SIZE) {
    const batch: string[] = priced.slice(i, i + MINT_BATCH_SIZE);
    const { value } = await connection.getMultipleParsedAccounts(
      batch.map((mint: string) => new PublicKey(mint)),
    );
    batch.forEach((mint: string, j: number) => {
      const data = value[j]?.data;
      if (data && 'parsed' in data) {
        prices.set(
          mint,
          uiPrices.get(mint)! * scaledUiMultiplier(data.parsed, nowSec),
        );
      }
    });
  }
  return prices;
}
