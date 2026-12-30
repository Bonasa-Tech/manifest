/**
 * Known aggregator program IDs and their names.
 * Used to identify which aggregator routed a transaction.
 */
export const AGGREGATOR_PROGRAM_IDS = {
  MEXkeo4BPUCZuEJ4idUUwMPu4qvc9nkqtLn3yAyZLxg: 'Swissborg',
  T1TANpTeScyeqVzzgNViGDNrkQ6qHz9KrSBS4aNXvGT: 'Titan',
  '6m2CDdhRgxpH4WjvdzxAYbGxwdGUz5MziiL5jek2kBma': 'OKX',
  proVF4pMXVaYqmy4NjniPh4pqKNfMmsihgd4wdkCX3u: 'OKX',
  va1t8sdGkReA6XFgAeZGXmdQoiEtMirwy4ifLv7yGdH: 'OKX',
  DF1ow4tspfHX9JwWJsAb9epbkA8hmpSEAtxXy1V27QBH: 'DFlow',
  JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4: 'Jupiter',
  SPURp82qAR9nvzy8j1gP31zmzGytrgDBKcpGzeGkka8: 'Spur',
  s7SunwrPG5SbViEKiViaDThPRJxkkTrNx2iRPN3exNC: 'Bitget',
  '2UUgGySTVXmKFatH7pGQo84ZrzdSYF5zw9iqrGwBMuuj': 'Bitget',
  HuTkmnrv4zPnArMqpbMbFhfwzTR7xfWQZHH1aQKzDKFZ: 'Liquid Mesh',
  FqGg2Y1FNxMiGd51Q6UETixQWkF5fB92MysbYogRJb3P: 'HawkFi',
  Sett1erwx2eqT5A8uvu8GBxDFT2W5TNnhirL7hLmb8m: '0x',
  bung5E8oYryGA7d2ivgoe1spoZRS88cvcwoK23TtExg: 'Bungee',
  '2DAtv2URAcb9ZHVMHEB8E3TFBTk9PoNSYknjq8DVr69c': 'Magpie',
  BLXJD1miMgFTjCNR9B9KRPnhXMQZQaANvC7EGRVeTphD: 'bloXroute',
  cqXpiki8fwAWY72xtzqPLmstzf3MZ4kjJBhRatZrWMs: 'Carbium',
} as const;

/**
 * Known originating protocol program IDs and their names.
 * Used to identify which protocol initiated a transaction (for dual attribution
 * scenarios like Kamino using Spur aggregator).
 */
export const ORIGINATING_PROTOCOL_IDS = {
  LiMoM9rMhrdYrfzUCxQppvxCSG1FcrUK9G8uLq4A1GF: 'kamino',
  KLend2g3cP87fffoy8q1mQqGKjrxjC8boSyAYavgmjD: 'kamino', // Kamino Lend
  UMnFStVeG1ecZFc2gc5K3vFy3sMpotq8C91mXBQDGwh: 'cabana',
  BQ72nSv9f3PRyRKCBnHLVrerrv37CYTHm5h3s9VSGQDV: 'jupiter', // JUP 1
  '2MFoS3MPtvyQ4Wh4M9pdfPjz6UhVoNbFbGJAskCPCj3h': 'jupiter', // JUP 2
  HU23r7UoZbqTUuh3vA7emAGztFtqwTeVips789vqxxBw: 'jupiter', // JUP 3
  '6LXutJvKUw8Q5ue2gCgKHQdAN4suWW8awzFVC6XCguFx': 'jupiter', // JUP 5
  CapuXNQoDviLvU1PxFiizLgPNQCxrsag1uMeyk6zLVps: 'jupiter', // JUP 6
  GGztQqQ6pCPaJQnNpXBgELr5cs3WwDakRbh1iEMzjgSJ: 'jupiter', // JUP 7
  '9nnLbotNTcUhvbrsA6Mdkx45Sm82G35zo28AqUvjExn8': 'jupiter', // JUP 8
  '6U91aKa8pmMxkJwBCfPTmUEfZi6dHe7DcFq2ALvB2tbB': 'jupiter', // JUP 12
  '4xDsmeTWPNjgSVSS1VTfzFq3iHZhp77ffPkAmkZkdu71': 'jupiter', // JUP 14
  GP8StUXNYSZjPikyRsvkTbvRV1GBxMErb59cpeCJnDf1: 'jupiter', // JUP 15
  HFqp6ErWHY6Uzhj8rFyjYuDya2mXUpYEk8VW75K9PSiY: 'jupiter', // JUP 16
  '9yj3zvLS3fDMqi1F8zhkaWfq8TZpZWHe6cz1Sgt7djXf': 'phantom',
  '8psNvWTrdNTiVRNzAgsou9kETXNJm2SXZyaKuJraVRtf': 'phantom',
  B3111yJCeHBcA1bizdJjUFPALfhAfSRnAbJzGUtnt56A: 'binance',
  BN111JnbLtbmQqqiCh7h2pDKhAhMx4wi77Mj7jJFbyp8: 'binance',
  BN111AnCthcdPVNJ6jkir9TDaS7xqXT8EhetAmYpNqFt: 'binance',
  '7JCe3GHwkEr3feHgtLXnmuJ1yB3A7coSeyynxTBgdG8k': 'coinbase',
  F7p3dFrjRTbtRp8FRF6qHLomXbKRBzpvBLjtQcfcgmNe: 'relay',
  AgmLJBMDCqWynYnQiPCuj9ewsNNsBJXyzoUhD9LJzN51: 'fomo',
  '6Vo3245eszAb5wuqEMw8mGdbfRUdKbHhDHP5LcaGuTAB': 'pump',
  D8C8iW6zmoKg5TRr8nQ7h14TMWqQX8FiBdj2ju5MF3wa: 'mayan',
  JTXJTXfr1wVRMEzqiPhXUr69zJtfGuLh5qEiXG772Zj: 'jtx',
  sighWH8KaiT7QhtV4w29ReVF8kG6D5yG3EQP1KYyGVF: 'jupui',
  A2rCQdCqQB4wu72x9Q7iq1QugtdZmcyWsiSPfgfZzu2u: 'jupiter', // perps keeper
  AJooF3xRkSx1PUC5Y9dNZHy9LMHcx5xKhPxj4iW4jepf: 'jupiter', // perps keeper
  HAWK3BVnwptKRFYfVoVGhBc2TYxpyG9jmAbkHeW9tyKE: 'hawkfi', // LP management signer
  Moook87DzJ25dELx3LXJ3dnu5a4ERVFwKo1PWWF4p7Y: 'cow',
  MfDuWeqSHEqTFVYZ7LoexgAK9dxk7cy4DFJWjWMGVWa: 'wintermute', // automated liquidity signer
  // DiversiFi index vault: github.com/SolutioFi-io/diversifi-integration-guide
  '3vyr9DRfMZb2KvUQdnps7YG3PY38XdguLBQaJ2DFkSxk': 'diversifi',
  // DiabloArb executor: github.com/cryptodiablo/diabloarb/blob/main/AI_GUIDE.md
  DiabLokxisGR8P4Qqp2QL6PmBhhVsdzPstCE4WoLxc5z: 'diabloarb',
  // SatRush game and buybacks: satrush.io/tokenomics
  satRushGBRY2vgapeTAkoxz26vL2cYqyPi6CnBj7Tco: 'satrush',
} as const;

/**
 * Non-signing accounts whose use identifies an originating protocol. Keep
 * these separate from program and signer ids: these accounts are expected to
 * appear in the transaction account list rather than in an invocation log.
 */
export const ORIGINATING_PROTOCOL_ACCOUNT_IDS = {
  '2rbMgYvzAb3xDk6vXrzKkY3VwsmyDZsJTkvB3JJYsRzA': 'solflare', // swap fee vault
} as const;

/**
 * Signer addresses that act on behalf of the real taker. When one of these
 * appears as a transaction signer, the other signer is the actual taker and
 * should be substituted in place of it.
 */
export const DELEGATING_SIGNERS: Set<string> = new Set<string>([
  'sighWH8KaiT7QhtV4w29ReVF8kG6D5yG3EQP1KYyGVF', // Jupiter frontend retail flow (jupui)
  'A2rCQdCqQB4wu72x9Q7iq1QugtdZmcyWsiSPfgfZzu2u', // Jupiter perps keeper
  'AJooF3xRkSx1PUC5Y9dNZHy9LMHcx5xKhPxj4iW4jepf', // Jupiter perps keeper
  'LanderCPY8SMqLtqft8QHJSWe1efUTo8BSsqyGM6jXA', // DFlow landing service
  'E9BzZER9vhBTPjBpT9QC1NaiinSXonZWgF89HkpKJxGF', // DFlow
  'F7vdaX8SxZ8zZsmqKV1p7E8ZbMEpLrgjjUp5mrCapFVX', // Titan
  'BaGgQui6Ght7i9U8P9EoHaBy9M16B9iQ1qSTwZ1Lphvy', // Bitget
  'dche7M2764e8AxNihBdn7uffVzZvTBNeL8x4LZg5E2c', // HawkFi
]);

const PROGRAM_INVOKE_PATTERN =
  /^Program ([1-9A-HJ-NP-Za-km-z]+) invoke \[\d+\]$/;

/**
 * Extract programs that Solana's runtime says were actually invoked. Merely
 * appearing in the transaction account list is not execution evidence because
 * callers may append arbitrary unused readonly accounts.
 */
export function getInvokedProgramIds(transaction: {
  meta?: { logMessages?: string[] | null } | null;
}): string[] {
  const invoked = new Set<string>();
  for (const message of transaction.meta?.logMessages ?? []) {
    const match = message.match(PROGRAM_INVOKE_PATTERN);
    if (match) invoked.add(match[1]);
  }
  return [...invoked];
}

/**
 * If a known delegating signer signed the transaction, return the real taker:
 * the fee payer (original signer) when it isn't itself the delegating signer,
 * otherwise the other signer.
 * @param signers - Array of base58-encoded signer public key strings
 * @param originalSigner - The fee payer / first signer, if known
 * @returns The address to use as the taker, or undefined if there is no
 *   delegating signer or no distinct other signer to substitute.
 */
export function resolveTakerFromSigners(
  signers: string[] | undefined,
  originalSigner?: string,
): string | undefined {
  const hasDelegatingSigner: boolean =
    (signers?.some((signer) => DELEGATING_SIGNERS.has(signer)) ?? false) ||
    (originalSigner !== undefined && DELEGATING_SIGNERS.has(originalSigner));
  if (!hasDelegatingSigner) {
    return undefined;
  }
  // Prefer the fee payer (original signer) when it is the real taker, then fall
  // back to any other non-delegating signer.
  if (originalSigner && !DELEGATING_SIGNERS.has(originalSigner)) {
    return originalSigner;
  }
  return signers?.find((signer) => !DELEGATING_SIGNERS.has(signer));
}

/**
 * Detect aggregator from a list of account key strings.
 * @param accountKeys - Array of base58-encoded public key strings
 * @returns The name of the detected aggregator, or undefined if none found
 */
export function detectAggregatorFromKeys(
  accountKeys: string[],
): string | undefined {
  for (const account of accountKeys) {
    const aggregator =
      AGGREGATOR_PROGRAM_IDS[account as keyof typeof AGGREGATOR_PROGRAM_IDS];
    if (aggregator) {
      return aggregator;
    }
  }
  return undefined;
}

/**
 * Detect the originating protocol of a transaction. Entries in
 * ORIGINATING_PROTOCOL_IDS are a mix of programs and of wallets that sign on
 * the protocol's behalf: relay's solver, the Jupiter frontend signers, phantom
 * and coinbase all sign directly and never show up as an invoked program, so
 * matching invoked programs alone silently drops them. Signers are execution
 * evidence just like an invoke log is, unlike the arbitrary readonly account
 * keys a caller can append, so they are safe to match against.
 * @param invokedProgramIds - Programs the runtime reported as invoked
 * @param signers - Base58-encoded signers of the transaction
 * @returns The name of the detected originating protocol, or undefined
 */
export function resolveOriginatingProtocol(
  invokedProgramIds: string[],
  signers?: string[],
  accountKeys?: string[],
): string | undefined {
  return (
    detectOriginatingProtocolFromKeys(invokedProgramIds) ??
    detectOriginatingProtocolFromKeys(signers ?? []) ??
    detectOriginatingProtocolAccountFromKeys(accountKeys ?? [])
  );
}

function detectOriginatingProtocolAccountFromKeys(
  accountKeys: string[],
): string | undefined {
  for (const accountKey of accountKeys) {
    const protocol =
      ORIGINATING_PROTOCOL_ACCOUNT_IDS[
        accountKey as keyof typeof ORIGINATING_PROTOCOL_ACCOUNT_IDS
      ];
    if (protocol) return protocol;
  }
  return undefined;
}

/**
 * Detect originating protocol from a list of account key strings.
 * @param accountKeys - Array of base58-encoded public key strings
 * @returns The name of the detected originating protocol, or undefined if none found
 */
export function detectOriginatingProtocolFromKeys(
  accountKeys: string[],
): string | undefined {
  for (const accountKey of accountKeys) {
    const protocol =
      ORIGINATING_PROTOCOL_IDS[
        accountKey as keyof typeof ORIGINATING_PROTOCOL_IDS
      ];
    if (protocol) {
      return protocol;
    }
  }
  return undefined;
}
