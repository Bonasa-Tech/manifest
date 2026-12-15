import 'dotenv/config';

import {
  AccountRole,
  address,
  appendTransactionMessageInstructions,
  blockhash,
  compileTransaction,
  createKeyPairSignerFromBytes,
  createTransactionMessage,
  getBase64EncodedWireTransaction,
  pipe,
  setTransactionMessageConfig,
  setTransactionMessageFeePayer,
  setTransactionMessageFeePayerSigner,
  setTransactionMessageLifetimeUsingBlockhash,
  signTransactionMessageWithSigners,
  type Instruction,
  type KeyPairSigner,
} from '@solana/kit';
import { Connection, PublicKey } from '@solana/web3.js';
import bs58 from 'bs58';
import * as fs from 'fs';
import WebSocket from 'ws';
import {
  closeInstructionDiscriminator,
  PROGRAM_ID as WRAPPER_PROGRAM_ID,
} from '../client/ts/src/wrapper';
import { Wrapper } from '../client/ts/src/wrapperObj';
import {
  DEFAULT_MAX_UNBACKED_SIMS,
  createUnbackedTracker,
  runCoreCollections,
} from './collector-core';

const { RPC_URL, KEYPAIR_PATH } = process.env;

export type FillSnapshot = ReadonlyMap<string, number>;

/**
 * Fills waiting for a confirmed market sweep. The generation is deliberately
 * local rather than a Solana slot: it only prevents a fill that arrives during
 * a sweep from being cleared with the older fill that caused that sweep.
 */
export class PendingFillMarkets {
  private readonly generations = new Map<string, number>();
  private nextGeneration = 1;
  private fillsObserved = 0;
  private marketsAdded = 0;

  record(market: string): void {
    this.fillsObserved += 1;
    if (!this.generations.has(market)) this.marketsAdded += 1;
    this.generations.set(market, this.nextGeneration);
    this.nextGeneration += 1;
  }

  /**
   * Fills recorded and distinct markets added since the previous drain. Lets a
   * pass tell a quiet feed from a dead one: a half-open socket raises no error,
   * so a frozen pending count is ambiguous without this.
   */
  drainObservationStats(): { fills: number; marketsAdded: number } {
    const stats = {
      fills: this.fillsObserved,
      marketsAdded: this.marketsAdded,
    };
    this.fillsObserved = 0;
    this.marketsAdded = 0;
    return stats;
  }

  snapshot(): FillSnapshot {
    return new Map(this.generations);
  }

  acknowledge(markets: readonly string[], snapshot: FillSnapshot): number {
    let cleared = 0;
    for (const market of markets) {
      const observedGeneration = snapshot.get(market);
      if (
        observedGeneration !== undefined &&
        this.generations.get(market) === observedGeneration
      ) {
        this.generations.delete(market);
        cleared += 1;
      }
    }
    return cleared;
  }

  get size(): number {
    return this.generations.size;
  }
}

type FillWatcher = {
  waitUntilConnected: () => Promise<void>;
  snapshot: () => FillSnapshot;
  acknowledge: (markets: readonly string[], snapshot: FillSnapshot) => number;
  pendingCount: () => number;
  /** Fills and new markets observed since the previous call. */
  observationStats: () => { fills: number; marketsAdded: number };
  close: () => void;
};

/** One in-process, reconnecting subscription to the live Manifest fill feed. */
export function createFillWatcher(
  feedUrl = process.env.FILL_FEED_URL ??
    'wss://mfx-feed-mainnet-bonasa.fly.dev',
  keepaliveMs = 30_000,
): FillWatcher {
  const pending = new PendingFillMarkets();
  let activeSocket: WebSocket | undefined;
  let reconnectTimer: ReturnType<typeof setTimeout> | undefined;
  let connected = false;
  let stopped = false;
  let backoffMs = 1_000;
  let waiters: {
    resolve: () => void;
    reject: (error: Error) => void;
  }[] = [];

  const releaseWaiters = () => {
    const ready = waiters;
    waiters = [];
    for (const waiter of ready) waiter.resolve();
  };

  const connect = () => {
    if (stopped || activeSocket !== undefined || reconnectTimer !== undefined)
      return;
    const ws = new WebSocket(feedUrl);
    activeSocket = ws;
    let opened = false;
    let closeReason = 'closed';
    // A half-open socket (NAT timeout, suspended machine) raises neither error
    // nor close; without a keepalive it silently starves the queue while the
    // pending count freezes. Ping on an interval and terminate when a pong
    // fails to arrive before the next ping, which routes through the one
    // reconnect path above.
    let pongReceived = true;
    let keepaliveTimer: ReturnType<typeof setInterval> | undefined;

    ws.on('open', () => {
      if (activeSocket !== ws || stopped) return;
      opened = true;
      connected = true;
      backoffMs = 1_000;
      console.log(`Fill feed connected: ${feedUrl}`);
      keepaliveTimer = setInterval(() => {
        if (!pongReceived) {
          closeReason = 'keepalive timed out (no pong)';
          ws.terminate();
          return;
        }
        pongReceived = false;
        ws.ping();
      }, keepaliveMs);
      releaseWaiters();
    });

    ws.on('pong', () => {
      pongReceived = true;
    });

    ws.on('message', (data) => {
      let fill: unknown;
      try {
        fill = JSON.parse(String(data));
      } catch {
        return;
      }
      const market =
        fill !== null && typeof fill === 'object' && 'market' in fill
          ? (fill as { market?: unknown }).market
          : undefined;
      if (typeof market === 'string') pending.record(market);
    });

    ws.on('error', (error) => {
      closeReason = `error: ${error.message}`;
      // `close` is the sole reconnect path, so one failed socket can create
      // only one replacement even when ws emits both error and close.
      ws.terminate();
    });

    ws.on('close', () => {
      if (keepaliveTimer !== undefined) {
        clearInterval(keepaliveTimer);
        keepaliveTimer = undefined;
      }
      if (activeSocket !== ws) return;
      activeSocket = undefined;
      connected = false;
      if (stopped) return;
      if (!opened) backoffMs = Math.min(backoffMs * 2, 30_000);
      console.warn(`Fill feed ${closeReason}; reconnecting in ${backoffMs}ms`);
      reconnectTimer = setTimeout(() => {
        reconnectTimer = undefined;
        connect();
      }, backoffMs);
    });
  };

  connect();
  return {
    waitUntilConnected() {
      if (connected) return Promise.resolve();
      if (stopped) return Promise.reject(new Error('fill feed stopped'));
      return new Promise<void>((resolve, reject) => {
        waiters.push({ resolve, reject });
      });
    },
    snapshot() {
      if (!connected) throw new Error('fill feed disconnected before pass');
      return pending.snapshot();
    },
    acknowledge(markets, snapshot) {
      return pending.acknowledge(markets, snapshot);
    },
    pendingCount() {
      return pending.size;
    },
    observationStats() {
      return pending.drainObservationStats();
    },
    close() {
      if (stopped) return;
      stopped = true;
      connected = false;
      if (reconnectTimer !== undefined) {
        clearTimeout(reconnectTimer);
        reconnectTimer = undefined;
      }
      const error = new Error('fill feed stopped');
      for (const waiter of waiters) waiter.reject(error);
      waiters = [];
      const ws = activeSocket;
      activeSocket = undefined;
      if (ws !== undefined) ws.close();
    },
  };
}

// One tracker for the whole process, so --loop passes can tell an order that
// has rested unchanged since the last pass from a fast-churning one. Only
// orders seen across passes are cleaned (see collector-core's UnbackedTracker).
// A single (non-loop) invocation has only one pass, so it sets the baseline and
// cleans no unbacked orders; use --loop for unbacked cleaning. Set
// UNBACKED_STATE_PATH to persist the baseline across restarts.
const unbackedTracker = createUnbackedTracker();
const UNBACKED_STATE_PATH = process.env.UNBACKED_STATE_PATH;

// Best effort: a missing or unreadable state file just means a fresh baseline.
// The file is `{streaks, cursor}`; a file written before the cursor existed is
// a bare streak map, and is read as one so a restart keeps its baseline instead
// of silently waiting another pass for every order.
function loadUnbackedState(): void {
  if (UNBACKED_STATE_PATH === undefined) return;
  try {
    const raw = fs.readFileSync(UNBACKED_STATE_PATH, 'utf8');
    const parsed: unknown = JSON.parse(raw);
    if (parsed === null || typeof parsed !== 'object') return;
    const record = parsed as Record<string, unknown>;
    const streaks: unknown =
      typeof record.streaks === 'object' && record.streaks !== null
        ? record.streaks
        : record;
    unbackedTracker.streaks = new Map(
      Object.entries(streaks as Record<string, number>).filter(
        ([, n]) => typeof n === 'number' && Number.isFinite(n),
      ),
    );
    if (typeof record.cursor === 'string')
      unbackedTracker.cursor = record.cursor;
    console.log(
      `Loaded ${unbackedTracker.streaks.size} unbacked-order streaks from ${UNBACKED_STATE_PATH}`,
    );
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== 'ENOENT') {
      console.warn(
        `Could not read ${UNBACKED_STATE_PATH}: ${error instanceof Error ? error.message : error}`,
      );
    }
  }
}

function saveUnbackedState(): void {
  if (UNBACKED_STATE_PATH === undefined) return;
  try {
    fs.writeFileSync(
      UNBACKED_STATE_PATH,
      JSON.stringify({
        streaks: Object.fromEntries(unbackedTracker.streaks),
        cursor: unbackedTracker.cursor,
      }),
    );
  } catch (error) {
    console.warn(
      `Could not write ${UNBACKED_STATE_PATH}: ${error instanceof Error ? error.message : error}`,
    );
  }
}

const AUTHORIZED_COLLECTOR = new PublicKey(
  'B6dmr2UAn2wgjdm3T4N1Vjd8oPYRRTguByW7AEngkeL6',
);
const SYSTEM_PROGRAM = '11111111111111111111111111111111';
const COLLECT_DISCRIMINANT = 7;
const DEFRAG_DISCRIMINANT = 8;
// Wrapper state layout: fixed header then 96-byte blocks. Free-list nodes
// store their next index in the first four bytes of the block.
const WRAPPER_FIXED_SIZE = 64;
const WRAPPER_BLOCK_SIZE = 96;
const NIL = 0xffffffff;
// Full-defrag compute scales with account size: the mark walk, the relocation
// scan and the free-list rebuild each touch every block once, and relocations
// are bounded by the program's own per-run clamp. The per-byte term carries
// the whole estimate; the base only covers per-instruction overhead.
//
// Calibrated against the 2026-10-22 mainnet sweep (421 wrappers, 28 txs, every
// batch simulated). Worst observed cost was 1.46 CU/byte, on the 3-wrapper
// batch of 30,144 total bytes; the 618,304-byte wrapper came in at 0.92
// CU/byte, and the smallest already-packed wrappers at 1,155 CU each. 2.5/byte
// keeps a 1.7x margin over the worst case, and because the estimate is at
// least DEFRAG_CU_PER_BYTE per byte while real cost stays below it, a batch
// that fits CU_BUDGET_PER_TRANSACTION cannot exceed the MAX_COMPUTE_UNITS the
// transaction requests.
//
// The base was 60,000 through the 2026-10-22 sweep, which is 50x the measured
// cost of an already-packed wrapper. Since 1_300_000/60_000 = 21, it capped
// every batch of small wrappers at 21 regardless of real cost, short of the 32
// the 64-instruction limit allows in --defrag mode. 2,500 covers the measured
// 1,155 floor with margin and lets the per-byte term decide the batch size.
const DEFRAG_CU_BASE = 2_500;
const DEFRAG_CU_PER_BYTE = 2.5;
const CU_BUDGET_PER_TRANSACTION = 1_300_000;
// Wrapper state discriminator: little-endian u64 value 1.
const WRAPPER_STATE_DISCRIMINATOR_BASE58 = 'Ahg1opVcGX';
const SIZE_CHECK_BLOCKHASH = '11111111111111111111111111111111';
const V1_MAX_TRANSACTION_SIZE = 4096;
const V1_MAX_ACCOUNT_ADDRESSES = 64;
// collector + System Program + wrapper program are shared by every instruction.
const V1_MAX_WRAPPERS = V1_MAX_ACCOUNT_ADDRESSES - 3;
const MAX_COMPUTE_UNITS = 1_400_000;
const MAX_LOADED_ACCOUNTS_DATA_SIZE = 64 * 1024 * 1024;
const DEFAULT_DELAY_MS = 1_000;
// How many fresh-blockhash attempts a batch gets when its transaction expires
// without landing, or when preflight rejects it with BlockhashNotFound because
// the simulating node lags the node that served the hash. Expiry means the
// transaction can never land and a preflight rejection means it never entered
// the network, so resending the batch is safe; a landed-check runs before each
// expiry retry to catch the last-valid-block race. No priority fee: landing is
// best effort, retried.
const MAX_SEND_ATTEMPTS = 3;
// How many wrappers may fail alone, back to back, before the run treats the
// cause as systemic rather than per-wrapper and stops. One bad wrapper must not
// end a sweep; a program upgrade or a wrong collector key should not be
// simulated against all 400 of them one at a time.
const MAX_CONSECUTIVE_WRAPPER_FAILURES = 5;

/**
 * Halve a batch that failed simulation, preserving order.
 *
 * A batch can fail for a reason that belongs to one wrapper (its state raced,
 * or defrag rejects it) or to the batch as a whole (the compute estimate was
 * too low for what it actually costs). Halving resolves both without knowing
 * which: repeated halving isolates a bad wrapper down to a batch of one, and
 * shrinks an over-budget batch until it fits.
 */
export function splitBatch(
  batch: CollectableWrapper[],
): [CollectableWrapper[], CollectableWrapper[]] {
  const half = Math.ceil(batch.length / 2);
  return [batch.slice(0, half), batch.slice(half)];
}

type CollectableWrapper = {
  pubkey: PublicKey;
  trader: PublicKey;
  amount: bigint;
  space: number;
  // Set in --defrag mode: the size defrag packs the account down to
  // (live blocks only), and the compute estimate for the defrag run.
  predictedSpace?: number;
  defragCu?: number;
  close?: { markets: PublicKey[]; fallbackAmount: bigint };
};

type RpcResponse<T> = {
  id: number;
  result?: T;
  error?: unknown;
};

type SimulationResult = {
  value: {
    err: unknown;
    logs?: string[] | null;
    unitsConsumed?: number;
    loadedAccountsDataSize?: number;
  };
};

/** undici collapses every transport failure into a bare `fetch failed`; the
 * real reason (EAI_AGAIN, ECONNRESET, UND_ERR_BODY_TIMEOUT) lives only on the
 * wrapped `cause`, so a pass that dies on the network is undiagnosable from
 * the message alone. Walk the chain and name the codes. */
export function describeError(error: unknown): string {
  if (!(error instanceof Error)) return String(error);
  const parts: string[] = [error.message];
  for (
    let cause: unknown = error.cause;
    cause instanceof Error;
    cause = cause.cause
  ) {
    const code: string | undefined = (cause as NodeJS.ErrnoException).code;
    parts.push(
      code === undefined ? cause.message : `${cause.message} (${code})`,
    );
  }
  return parts.join(' <- ');
}

// A transient network failure gets this many attempts before it is treated as
// a real outage and allowed to end the pass. The backoff doubles from
// TRANSIENT_RETRY_BASE_DELAY_MS, so five attempts ride out ~15 seconds of
// provider or DNS flap - the observed failure mode is a single dropped fetch
// in an otherwise healthy pass, which used to forfeit the whole pass.
const TRANSIENT_RETRY_ATTEMPTS = 5;
const TRANSIENT_RETRY_BASE_DELAY_MS = 1_000;

/** True for failures of the transport rather than of the request: undici's
 * bare `fetch failed` (DNS, reset, timeout - the real code is on the cause
 * chain), the same codes when a library surfaces them directly, and HTTP
 * 429/5xx from the provider. web3.js stringifies the cause into its own
 * message (`failed to get recent blockhash: TypeError: fetch failed`), so the
 * message text is checked at every level of the chain, not just the codes. */
export function isTransientNetworkError(error: unknown): boolean {
  const transientCodes = new Set([
    'EAI_AGAIN',
    'ECONNREFUSED',
    'ECONNRESET',
    'EHOSTUNREACH',
    'ENETUNREACH',
    'EPIPE',
    'ETIMEDOUT',
    'UND_ERR_BODY_TIMEOUT',
    'UND_ERR_CONNECT_TIMEOUT',
    'UND_ERR_HEADERS_TIMEOUT',
    'UND_ERR_SOCKET',
  ]);
  for (
    let current: unknown = error;
    current instanceof Error;
    current = current.cause
  ) {
    const code: string | undefined = (current as NodeJS.ErrnoException).code;
    if (code !== undefined && transientCodes.has(code)) return true;
    if (
      current.message.includes('fetch failed') ||
      current.message.includes('socket hang up') ||
      // undici aborts a response whose connection died mid-body with
      // `TypeError: terminated` (the socket error is on the cause chain, but
      // web3.js can stringify it away).
      current.message === 'terminated' ||
      /RPC failed with HTTP (429|5\d\d)/.test(current.message) ||
      // web3.js surfaces HTTP failures as `${status} ${statusText}: ${body}`
      // ("429 Too Many Requests: ...", "504 Gateway Timeout: <html>"), either
      // as the whole message or stringified after ": " by a wrapping error.
      /(^|: )(429|5\d\d) [A-Z]/.test(current.message)
    ) {
      return true;
    }
  }
  return false;
}

/** Retry `operation` through transient network failures with doubling backoff,
 * rethrowing immediately on anything else. Only safe for operations that are
 * idempotent to repeat verbatim: reads trivially, and sendTransaction because
 * a byte-identical resend carries the same signature, which the network
 * executes at most once. */
export async function withTransientRetry<T>(
  label: string,
  operation: () => Promise<T>,
  delay: (ms: number) => Promise<void> = (ms) => sleep(ms, () => false),
): Promise<T> {
  for (let attempt = 1; ; attempt++) {
    try {
      return await operation();
    } catch (error) {
      if (
        !isTransientNetworkError(error) ||
        attempt >= TRANSIENT_RETRY_ATTEMPTS
      ) {
        throw error;
      }
      const backoffMs = TRANSIENT_RETRY_BASE_DELAY_MS * 2 ** (attempt - 1);
      console.warn(
        `  ${label} hit a transient network failure (${describeError(error)}); ` +
          `retrying in ${backoffMs}ms (attempt ${attempt}/${TRANSIENT_RETRY_ATTEMPTS})...`,
      );
      await delay(backoffMs);
    }
  }
}

async function rpc<T>(method: string, params: unknown[]): Promise<T> {
  // Retrying sendTransaction here is safe because the params - and therefore
  // the signed transaction and its signature - are identical on every attempt.
  return withTransientRetry(method, async () => {
    const response = await fetch(RPC_URL!, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }),
    });
    if (!response.ok) {
      throw new Error(
        `${method} RPC failed with HTTP ${response.status}: ${await response.text()}`,
      );
    }
    const json = (await response.json()) as RpcResponse<T>;
    if (json.error !== undefined || json.result === undefined) {
      throw new Error(`${method} RPC failed: ${JSON.stringify(json.error)}`);
    }
    return json.result;
  });
}

/** The latest confirmed blockhash via the retrying `rpc` helper. The web3.js
 * `connection.getLatestBlockhash` equivalent has no transport retry, and a
 * single dropped fetch there used to end the entire pass ("failed to get
 * recent blockhash: TypeError: fetch failed") with the remaining batches
 * unsent. */
async function fetchLatestBlockhash(): Promise<{
  blockhash: string;
  lastValidBlockHeight: number;
}> {
  const { value } = await rpc<{
    value: { blockhash: string; lastValidBlockHeight: number };
  }>('getLatestBlockhash', [{ commitment: 'confirmed' }]);
  return value;
}

/** True when sendTransaction's preflight rejected the transaction because the
 * simulating node has not yet seen the (freshly fetched) blockhash — a lag
 * between load-balanced RPC nodes, not a stale hash on our side. The
 * transaction never entered the network, so resending the same batch on a
 * fresh blockhash is unconditionally safe. */
function isBlockhashNotFound(error: unknown): boolean {
  return error instanceof Error && error.message.includes('BlockhashNotFound');
}

async function getRentExemptBalances(
  accountLengths: number[],
): Promise<Map<number, bigint>> {
  const requests = accountLengths.map((length, index) => ({
    jsonrpc: '2.0',
    id: index + 1,
    method: 'getMinimumBalanceForRentExemption',
    params: [length, { commitment: 'confirmed' }],
  }));
  const json = await withTransientRetry(
    'getMinimumBalanceForRentExemption',
    async () => {
      const response = await fetch(RPC_URL!, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify(requests),
      });
      if (!response.ok) {
        throw new Error(
          `Rent-exemption RPC failed with HTTP ${response.status}: ${await response.text()}`,
        );
      }
      return (await response.json()) as RpcResponse<number>[];
    },
  );
  if (!Array.isArray(json)) {
    throw new Error('Rent-exemption RPC returned a non-batch response');
  }
  const rentById = new Map<number, bigint>();
  for (const item of json) {
    if (item.error !== undefined || item.result === undefined) {
      throw new Error(
        `Rent-exemption RPC item ${item.id} failed: ${JSON.stringify(item.error)}`,
      );
    }
    rentById.set(item.id, BigInt(item.result));
  }
  return new Map(
    accountLengths.map((length, index) => {
      const rent = rentById.get(index + 1);
      if (rent === undefined) {
        throw new Error(`Rent-exemption RPC omitted account length ${length}`);
      }
      return [length, rent];
    }),
  );
}

function createCollectInstruction(
  wrapperState: PublicKey,
  collector: PublicKey,
): Instruction {
  return {
    accounts: [
      {
        address: address(wrapperState.toBase58()),
        role: AccountRole.WRITABLE,
      },
      { address: address(SYSTEM_PROGRAM), role: AccountRole.READONLY },
      {
        address: address(collector.toBase58()),
        role: AccountRole.WRITABLE_SIGNER,
      },
    ],
    programAddress: address(WRAPPER_PROGRAM_ID.toBase58()),
    data: new Uint8Array([COLLECT_DISCRIMINANT]),
  };
}

function createDefragInstruction(
  wrapperState: PublicKey,
  collector: PublicKey,
): Instruction {
  return {
    accounts: [
      {
        address: address(wrapperState.toBase58()),
        role: AccountRole.WRITABLE,
      },
      {
        address: address(collector.toBase58()),
        role: AccountRole.READONLY_SIGNER,
      },
    ],
    programAddress: address(WRAPPER_PROGRAM_ID.toBase58()),
    data: new Uint8Array([DEFRAG_DISCRIMINANT]),
  };
}

/** Count the wrapper's free-list blocks; null if the list is malformed. */
function freeListLength(data: Buffer): number | null {
  if (data.length < WRAPPER_FIXED_SIZE) return null;
  const allocated: number = data.readUInt32LE(40);
  const blocks: number = Math.floor(allocated / WRAPPER_BLOCK_SIZE);
  let next: number = data.readUInt32LE(44);
  let count: number = 0;
  while (next !== NIL) {
    if (
      next % WRAPPER_BLOCK_SIZE !== 0 ||
      next + WRAPPER_BLOCK_SIZE > allocated ||
      WRAPPER_FIXED_SIZE + next + 4 > data.length ||
      count > blocks
    ) {
      return null;
    }
    count += 1;
    next = data.readUInt32LE(WRAPPER_FIXED_SIZE + next);
  }
  return count;
}

/** The size a full defrag packs the wrapper down to, or null when the
 *  free list cannot be walked (defrag itself validates and would reject
 *  deeper corruption; a leaked block only makes this an overestimate). */
function predictDefraggedSpace(data: Buffer): number | null {
  const freeBlocks: number | null = freeListLength(data);
  if (freeBlocks === null) return null;
  const allocated: number = data.readUInt32LE(40);
  const liveBlocks: number =
    Math.floor(allocated / WRAPPER_BLOCK_SIZE) - freeBlocks;
  if (liveBlocks < 0) return null;
  return WRAPPER_FIXED_SIZE + liveBlocks * WRAPPER_BLOCK_SIZE;
}

export function estimateDefragCu(space: number): number {
  return Math.min(
    CU_BUDGET_PER_TRANSACTION,
    Math.ceil(DEFRAG_CU_BASE + DEFRAG_CU_PER_BYTE * space),
  );
}

/** What the batcher budgeted for a batch, so simulation can be compared
 *  against it. The estimate drives packing, so a run that reports both keeps
 *  DEFRAG_CU_BASE and DEFRAG_CU_PER_BYTE honest against mainnet state. */
export function estimateBatchDefragCu(
  batch: CollectableWrapper[],
  withDefrag: boolean,
): number {
  if (!withDefrag) return 0;
  return batch.reduce(
    (total, wrapper) =>
      total +
      (wrapper.close
        ? 0
        : (wrapper.defragCu ?? estimateDefragCu(wrapper.space))),
    0,
  );
}

export function createCollectMessage(
  batch: CollectableWrapper[],
  collector: PublicKey,
  recentBlockhash: string,
  lastValidBlockHeight: bigint,
  withDefrag: boolean = false,
) {
  const instructions = batch.flatMap(({ pubkey, close }) =>
    close
      ? [
          {
            accounts: [
              {
                address: address(pubkey.toBase58()),
                role: AccountRole.WRITABLE,
              },
              {
                address: address(collector.toBase58()),
                role: AccountRole.WRITABLE_SIGNER,
              },
              ...close.markets.map((market) => ({
                address: address(market.toBase58()),
                role: AccountRole.READONLY,
              })),
            ],
            programAddress: address(WRAPPER_PROGRAM_ID.toBase58()),
            data: new Uint8Array([closeInstructionDiscriminator]),
          },
        ]
      : withDefrag
        ? [
            createDefragInstruction(pubkey, collector),
            createCollectInstruction(pubkey, collector),
          ]
        : [createCollectInstruction(pubkey, collector)],
  );
  return pipe(
    createTransactionMessage({ version: 1 }),
    (message) =>
      setTransactionMessageFeePayer(address(collector.toBase58()), message),
    (message) =>
      setTransactionMessageLifetimeUsingBlockhash(
        {
          blockhash: blockhash(recentBlockhash),
          lastValidBlockHeight,
        },
        message,
      ),
    (message) => appendTransactionMessageInstructions(instructions, message),
    (message) =>
      setTransactionMessageConfig(
        {
          computeUnitLimit: MAX_COMPUTE_UNITS,
          loadedAccountsDataSizeLimit: MAX_LOADED_ACCOUNTS_DATA_SIZE,
        },
        message,
      ),
  );
}

function serializedSize(
  batch: CollectableWrapper[],
  collector: PublicKey,
  withDefrag: boolean = false,
): number | null {
  if (batch.length > V1_MAX_WRAPPERS) return null;
  try {
    const message = createCollectMessage(
      batch,
      collector,
      SIZE_CHECK_BLOCKHASH,
      0n,
      withDefrag,
    );
    const transaction = compileTransaction(message);
    return Buffer.from(getBase64EncodedWireTransaction(transaction), 'base64')
      .length;
  } catch (error) {
    // Every way a batch can fail to compile is "this batch does not fit", and
    // the caller's job is to close the batch and start a new one. Besides the
    // wire size and the 64-address limit, --defrag mode runs into the
    // 64-instruction limit first: at two instructions per wrapper that caps a
    // defrag batch at 32 wrappers, half the 61 addresses a v1 transaction can
    // name and the reason --defrag cannot reach collect-only's batch size.
    if (
      error instanceof Error &&
      (error.message.includes('too large') ||
        error.message.includes('64 account') ||
        (error.message.includes('instructions') &&
          error.message.includes('maximum')))
    ) {
      return null;
    }
    throw error;
  }
}

/**
 * Packs Collect instructions into the fewest v1 transactions.
 *
 * Each wrapper goes into the earliest transaction that still has room for it,
 * not merely the one being filled. With --defrag the per-wrapper compute cost
 * spans three orders of magnitude (an already-packed wrapper measured 1,155 CU,
 * the 618KB outlier 566,509), and the caller orders wrappers by lamports
 * recovered, which is uncorrelated with that cost. A single forward pass
 * therefore closed a transaction every time a large wrapper came up and
 * stranded whatever small ones happened to sit in front of it: a 2026-11-10
 * mainnet pass sent 20 wrappers as 12 + 5 + 1 + 2, and three of those four
 * transactions used under 6% of the compute budget they were given.
 *
 * Trying earliest-first keeps the highest-value wrappers in the earliest
 * transactions, which is what the amount ordering is for - a run that stops on
 * an error has still collected the most it could.
 */
export function packCollectTransactions(
  wrappers: CollectableWrapper[],
  collector: PublicKey,
  maxWrappersPerTransaction?: number,
  withDefrag: boolean = false,
): CollectableWrapper[][] {
  if (
    maxWrappersPerTransaction !== undefined &&
    (!Number.isInteger(maxWrappersPerTransaction) ||
      maxWrappersPerTransaction <= 0)
  ) {
    throw new Error('max wrappers per transaction must be a positive integer');
  }

  const configuredCap = Math.min(
    maxWrappersPerTransaction ?? V1_MAX_WRAPPERS,
    V1_MAX_WRAPPERS,
  );
  // Compute budget is carried per batch so the cheap checks can reject a batch
  // before paying to compile a candidate message for it.
  const batches: { items: CollectableWrapper[]; cu: number }[] = [];

  for (const wrapper of wrappers) {
    const wrapperCu: number = withDefrag
      ? (wrapper.defragCu ?? estimateDefragCu(wrapper.space))
      : 0;
    const batch = batches.find(
      (candidate) =>
        candidate.items.length < configuredCap &&
        (!withDefrag ||
          candidate.cu + wrapperCu <= CU_BUDGET_PER_TRANSACTION) &&
        (serializedSize([...candidate.items, wrapper], collector, withDefrag) ??
          Infinity) <= V1_MAX_TRANSACTION_SIZE,
    );
    if (batch !== undefined) {
      batch.items.push(wrapper);
      batch.cu += wrapperCu;
      continue;
    }

    // Nothing open can take it, so it opens a transaction of its own. One that
    // does not fit even alone is a real error rather than a full batch.
    if (
      (serializedSize([wrapper], collector, withDefrag) ?? Infinity) >
      V1_MAX_TRANSACTION_SIZE
    ) {
      throw new Error(
        `A single Collect instruction exceeds ${V1_MAX_TRANSACTION_SIZE} bytes`,
      );
    }
    batches.push({ items: [wrapper], cu: wrapperCu });
  }

  return batches.map(({ items }) => items);
}

function optionValue(name: string): string | undefined {
  const prefix = `--${name}=`;
  return process.argv
    .find((value) => value.startsWith(prefix))
    ?.slice(prefix.length);
}

function parsePositiveInteger(
  optionName: string,
  environmentName: string,
): number | undefined {
  const raw = optionValue(optionName) ?? process.env[environmentName];
  if (raw === undefined) return undefined;
  const parsed = Number(raw);
  if (!Number.isInteger(parsed) || parsed <= 0) {
    throw new Error(`Invalid --${optionName}: ${JSON.stringify(raw)}`);
  }
  return parsed;
}

async function loadCollector(): Promise<{
  publicKey: PublicKey;
  signer: KeyPairSigner;
}> {
  const keypairPath =
    KEYPAIR_PATH ?? `${process.env.HOME}/.config/solana/id.json`;
  if (!fs.existsSync(keypairPath)) {
    throw new Error(
      `Keypair file not found at ${keypairPath}. Set KEYPAIR_PATH or install the authorized keypair there.`,
    );
  }
  const keypairBytes = Uint8Array.from(
    JSON.parse(fs.readFileSync(keypairPath, 'utf8')),
  );
  const signer = await createKeyPairSignerFromBytes(keypairBytes);
  const publicKey = new PublicKey(signer.address);
  if (!publicKey.equals(AUTHORIZED_COLLECTOR)) {
    throw new Error(
      `Only ${AUTHORIZED_COLLECTOR.toBase58()} can collect fees; loaded ${publicKey.toBase58()}`,
    );
  }
  return { publicKey, signer };
}

function formatSOL(lamports: bigint): string {
  return `${lamports / 1_000_000_000n}.${(lamports % 1_000_000_000n)
    .toString()
    .padStart(9, '0')}`;
}

function sleep(ms: number, shouldStop: () => boolean): Promise<void> {
  return new Promise((resolve) => {
    const deadline = Date.now() + ms;
    const check = () => {
      if (shouldStop() || Date.now() >= deadline) {
        resolve();
      } else {
        setTimeout(check, Math.min(250, deadline - Date.now()));
      }
    };
    check();
  });
}

async function buildSignedTransaction(
  batch: CollectableWrapper[],
  collector: { publicKey: PublicKey; signer: KeyPairSigner },
  recentBlockhash: string,
  lastValidBlockHeight: number,
  withDefrag: boolean = false,
) {
  const unsignedMessage = createCollectMessage(
    batch,
    collector.publicKey,
    recentBlockhash,
    BigInt(lastValidBlockHeight),
    withDefrag,
  );
  const message = setTransactionMessageFeePayerSigner(
    collector.signer,
    unsignedMessage,
  );
  return signTransactionMessageWithSigners(message);
}

/**
 * A v1 message carrying arbitrary instructions. The wrapper path has its own
 * builder shaped around Collect/Defrag pairs; the core phases need the generic
 * form, and both must set loadedAccountsDataSizeLimit or a multi-leg batch
 * fails MaxLoadedAccountsDataSizeExceeded before executing anything.
 */
function createGenericMessage(
  instructions: Instruction[],
  feePayer: PublicKey,
  recentBlockhash: string,
  lastValidBlockHeight: bigint,
  computeUnitLimit: number,
  loadedAccountsDataSizeLimit: number,
) {
  return pipe(
    createTransactionMessage({ version: 1 }),
    (message) =>
      setTransactionMessageFeePayer(address(feePayer.toBase58()), message),
    (message) =>
      setTransactionMessageLifetimeUsingBlockhash(
        { blockhash: blockhash(recentBlockhash), lastValidBlockHeight },
        message,
      ),
    (message) => appendTransactionMessageInstructions(instructions, message),
    (message) =>
      setTransactionMessageConfig(
        { computeUnitLimit, loadedAccountsDataSizeLimit },
        message,
      ),
  );
}

/** Wire size of an instruction list, or null when it cannot be built at all. */
function genericSerializedSize(
  instructions: Instruction[],
  feePayer: PublicKey,
): number | null {
  try {
    const message = createGenericMessage(
      instructions,
      feePayer,
      SIZE_CHECK_BLOCKHASH,
      0n,
      MAX_COMPUTE_UNITS,
      MAX_LOADED_ACCOUNTS_DATA_SIZE,
    );
    return Buffer.from(
      getBase64EncodedWireTransaction(compileTransaction(message)),
      'base64',
    ).length;
  } catch (error) {
    if (
      error instanceof Error &&
      (error.message.includes('too large') ||
        error.message.includes('account addresses'))
    ) {
      return null;
    }
    throw error;
  }
}

async function simulateTransaction(
  encodedTransaction: string,
  sigVerify: boolean,
  replaceRecentBlockhash = false,
): Promise<SimulationResult['value']> {
  const simulation = await rpc<SimulationResult>('simulateTransaction', [
    encodedTransaction,
    {
      commitment: 'confirmed',
      encoding: 'base64',
      replaceRecentBlockhash,
      sigVerify,
    },
  ]);
  return simulation.value;
}

async function run(fillWatcher?: FillWatcher): Promise<void> {
  if (process.argv.includes('--help')) {
    console.log(`Usage:
  yarn collect:wrapper-fees --wrapper=ADDRESS
      Dry-run exactly one wrapper. Use this before any public sweep.

  yarn collect:wrapper-fees --wrapper=ADDRESS --execute
      Simulate, submit, and confirm exactly one wrapper Collect.

  yarn collect:wrapper-fees --all-public
      Dry-run all initialized public wrappers with collectible fees.

  yarn collect:wrapper-fees --all-public --execute
      Collect all public wrappers in v1 batches, stopping on the first error.

  yarn collect:wrapper-fees --defrag --all-public
      Dry-run defrag + collect: predicts each wrapper's packed size from its
      free list and reports the cumulative SOL a full defrag + sweep recovers.

  yarn collect:wrapper-fees --defrag --wrapper=ADDRESS --execute
      Defrag then collect one wrapper in a single transaction.

  yarn collect:wrapper-fees --defrag --all-public --execute
      Defrag + collect every wrapper with anything to recover.

Core-program phases (see scripts/README-fee-collection.md):
  yarn collect:wrapper-fees --markets
      Dry-run the core market sweep: accrued advanced-order fees plus any
      already-free tail. Relocates nothing.

  yarn collect:wrapper-fees --markets --global-clean --execute
      Sweep markets and clean expired orders in the same pass.

  yarn collect:wrapper-fees --markets --tail-tighten --min-shrink=3 --execute
      Also truncate free tails of at least 3 blocks. Safe hourly, but note
      traders re-pay most of that rent on their next placement.

Options:
  --wrapper=ADDRESS           Select exactly one test wrapper.
  --all-public               Explicitly select all fee-bearing public wrappers.
  --defrag                   Prepend a Defrag to each Collect (same transaction),
                             so freed rent is swept with the fees. Requires the
                             wrapper program to be at v3.0.25 or later.
  --close-wrappers            With --defrag, close eligible wrappers and collect
                             their full balance. Requires wrapper Close support.
  --max-wrappers-per-tx=N    Safety cap below the v1 maximum of ${V1_MAX_WRAPPERS}.
  --delay-ms=N               Delay between transactions (default ${DEFAULT_DELAY_MS}ms).
  --execute                  Submit; without this flag the command is read-only.
  --markets                  Sweep core markets for accrued fees. Needs no
                             wrapper target; relocates nothing.
  --global-clean             Clean expired orders for their gas deposits.
                             Requires --markets: one clean exactly cancels one
                             signature fee, so it must ride along.
  --clean-unbacked           Also clean unbacked global orders (extends
                             --global-clean). Only orders that have rested
                             UNCHANGED since the previous pass are cleaned, so
                             fast-churning slots are left alone; use --loop (a
                             single run just sets the baseline). Each is
                             confirmed by simulation first; a dry run previews
                             which traders have unbacked orders.
                             CLEAN_SKIP_TRADERS whitelists makers to leave alone.
  --max-unbacked-sims=N      Cap unbacked confirmation simulations per pass
                             (default ${DEFAULT_MAX_UNBACKED_SIMS}); if more are
                             eligible, the next pass resumes where this one
                             stopped.
  --tail-tighten             Also take markets whose free tail can truncate.
  --min-shrink=N             With --tail-tighten, require N blocks of shrink.
  --sweep-only               Relocate nothing: collect fees and truncate the
                             existing free tail only. The market sweep
                             relocates by default, gathering interior holes so
                             they truncate with the tail; sweep-only is the
                             mode that cannot move an order index a client may
                             hold as a hint. Seats are never reclaimed in
                             either mode.
  --max-markets=N            Cap markets per run, highest recovery first.
  --loop=SECONDS             Run continuously until Ctrl-C, starting a pass every
                             SECONDS measured from the previous pass's START (so
                             run time does not stack on top of the interval). A
                             pass that overruns the interval is followed
                             immediately by the next - never concurrently - and
                             a pass that errors is logged and the loop continues.
  --filled-since-defrag      With --markets and --loop, keep one fill-feed socket
                             in this process and sweep markets filled since their
                             last confirmed sweep, plus any market whose accrued
                             fees clear the recovery floor (fees are paid on
                             order placement, which emits no fill). No state
                             directory or separate watcher process is used.

Execution safety:
  Every transaction is simulated before submission. A batch that fails
  simulation is halved and retried, down to single wrappers, so one bad wrapper
  is reported and left for a later pass instead of ending the sweep; ${MAX_CONSECUTIVE_WRAPPER_FAILURES}
  wrappers failing alone in a row is treated as systemic and does stop. A send
  or confirmation failure still stops the run. Ctrl-C stops before the next
  transaction; a second Ctrl-C exits immediately (in --loop mode a stopped pass
  ends only that pass; the loop continues to the next).

Environment:
  RPC_URL                    Required Solana RPC URL.
  KEYPAIR_PATH               Authorized collector keypair; required with --execute.
  MAX_WRAPPERS_PER_TX        Alternative batch-size safety cap.
  COLLECT_DELAY_MS           Alternative delay between transactions (default 1000ms).
  CLEAN_SKIP_TRADERS         Maker pubkeys (comma/space separated) never cleaned.
  MAX_UNBACKED_SIMS          Alternative unbacked-sim cap (default ${DEFAULT_MAX_UNBACKED_SIMS}).
  UNBACKED_STATE_PATH        If set, persist the unbacked-order baseline here so
                             a restart keeps "unchanged since last run" state.
  FILL_FEED_URL              Fill feed override for --filled-since-defrag
                             (default wss://mfx-feed-mainnet-bonasa.fly.dev).`);
    return;
  }

  if (!RPC_URL) throw new Error('RPC_URL missing from env');

  const execute = process.argv.includes('--execute');
  const allPublic = process.argv.includes('--all-public');
  const withDefrag = process.argv.includes('--defrag');
  const closeWrappers = process.argv.includes('--close-wrappers');
  // Core-program phases. Opt-in, so every existing invocation is unchanged.
  const sweepMarkets = process.argv.includes('--markets');
  const filledSinceDefrag = process.argv.includes('--filled-since-defrag');
  const globalClean = process.argv.includes('--global-clean');
  const cleanUnbacked = process.argv.includes('--clean-unbacked');
  const maxUnbackedSims =
    parsePositiveInteger('max-unbacked-sims', 'MAX_UNBACKED_SIMS') ??
    DEFAULT_MAX_UNBACKED_SIMS;
  // Maker pubkeys whose orders must never be cleaned, from CLEAN_SKIP_TRADERS
  // (comma- or whitespace-separated). A safety whitelist for traders we do not
  // want to disturb even when their global orders are technically cleanable.
  const skipTraders = new Set(
    (process.env.CLEAN_SKIP_TRADERS ?? '')
      .split(/[\s,]+/)
      .map((s) => s.trim())
      .filter((s) => s.length > 0),
  );
  const tailTighten = process.argv.includes('--tail-tighten');
  const minShrinkBlocks = tailTighten
    ? (parsePositiveInteger('min-shrink', 'MIN_SHRINK_BLOCKS') ?? 1)
    : 0;
  // Relocation is the default since the 2026-10-26 client retest; --sweep-only
  // restores the zero-relocation sweep that cannot move an order index.
  const sweepOnly = process.argv.includes('--sweep-only');
  const maxMarkets = parsePositiveInteger('max-markets', 'MAX_MARKETS');
  const wrapperOption = optionValue('wrapper');
  const coreOnly =
    (sweepMarkets || globalClean) && !allPublic && wrapperOption === undefined;
  if (closeWrappers && (!withDefrag || coreOnly)) {
    throw new Error('--close-wrappers requires --defrag and a wrapper target');
  }
  if (tailTighten && !sweepMarkets) {
    throw new Error(
      '--tail-tighten applies to the market sweep; pass --markets as well',
    );
  }
  if (sweepOnly && !sweepMarkets) {
    throw new Error(
      '--sweep-only applies to the market sweep; pass --markets as well',
    );
  }
  if (filledSinceDefrag && !sweepMarkets) {
    throw new Error(
      '--filled-since-defrag filters the market sweep; pass --markets as well',
    );
  }
  if (filledSinceDefrag && fillWatcher === undefined) {
    throw new Error(
      '--filled-since-defrag requires --loop=SECONDS so fills can be observed between passes',
    );
  }
  // GlobalClean pays one gas deposit per order and a transaction costs one
  // signature, so cleaning alone barely covers itself. Requiring it to ride
  // with another phase is the operator's instruction and the economics agree.
  if (globalClean && !sweepMarkets) {
    throw new Error(
      '--global-clean must ride along with --markets: a clean-only run barely pays for its own signature',
    );
  }
  if (cleanUnbacked && !globalClean) {
    throw new Error(
      '--clean-unbacked extends --global-clean; pass --global-clean as well',
    );
  }
  if (!coreOnly && allPublic === (wrapperOption !== undefined)) {
    throw new Error(
      'Choose exactly one target: --wrapper=ADDRESS or --all-public (or use --markets for the core-only phases)',
    );
  }
  const selectedWrapper = wrapperOption
    ? new PublicKey(wrapperOption)
    : undefined;
  const maxWrappersPerTransaction = parsePositiveInteger(
    'max-wrappers-per-tx',
    'MAX_WRAPPERS_PER_TX',
  );
  const delayMs =
    parsePositiveInteger('delay-ms', 'COLLECT_DELAY_MS') ?? DEFAULT_DELAY_MS;
  const collector = execute ? await loadCollector() : undefined;
  const collectorPublicKey = collector?.publicKey ?? AUTHORIZED_COLLECTOR;
  const connection = new Connection(RPC_URL, 'confirmed');

  // Declared before the core phase because that phase's shouldStop/sleep
  // closures capture it; a `let` referenced before this point throws a
  // temporal-dead-zone error the moment the core send loop calls shouldStop().
  let stopRequested = false;
  let interruptCount = 0;
  const onInterrupt = () => {
    interruptCount += 1;
    if (interruptCount > 1) {
      console.error('\nSecond interrupt received; exiting immediately.');
      process.exit(130);
    }
    stopRequested = true;
    console.error(
      '\nStop requested. The current transaction may finish; no next transaction will be submitted.',
    );
  };
  process.on('SIGINT', onInterrupt);

  if (sweepMarkets || globalClean) {
    const fillSnapshot = filledSinceDefrag
      ? fillWatcher!.snapshot()
      : undefined;
    let acknowledgedFills = 0;
    let clearedUnsweepable = 0;
    console.log(
      `Mode: ${execute ? 'EXECUTE' : 'DRY RUN'} (core phases, ${sweepOnly ? 'sweep-only' : 'relocation on'})`,
    );
    if (fillSnapshot !== undefined) {
      const observed = fillWatcher!.observationStats();
      console.log(
        `Filled-since-defrag: ${fillSnapshot.size} markets pending from the live feed ` +
          `(${observed.fills} fills, ${observed.marketsAdded} new markets since last pass)`,
      );
    }
    const coreResult = await runCoreCollections(
      {
        rpc,
        bs58encode: (buffer: Buffer) => bs58.encode(buffer),
        collector: collectorPublicKey,
        measure: (instructions) =>
          genericSerializedSize(instructions, collectorPublicKey),
        sleep: (ms: number) => sleep(ms, () => stopRequested),
        simulate: async (instructions, units, dataSize) => {
          const { value } = await rpc<{
            value: { blockhash: string; lastValidBlockHeight: number };
          }>('getLatestBlockhash', [{ commitment: 'confirmed' }]);
          const message = createGenericMessage(
            instructions,
            collectorPublicKey,
            value.blockhash,
            BigInt(value.lastValidBlockHeight),
            units,
            dataSize,
          );
          const encoded = getBase64EncodedWireTransaction(
            compileTransaction(message),
          );
          const simulation = await simulateTransaction(encoded, false);
          // Logs included: a failed sweep is diagnosed from the per-leg
          // "consumed N of M compute units" lines (see describeSweepFailure).
          return {
            err: simulation.err,
            unitsConsumed: simulation.unitsConsumed,
            logs: simulation.logs,
          };
        },
        buildAndSend: async (instructions, units, dataSize) => {
          if (collector === undefined)
            throw new Error('collector keypair required to execute');
          for (let attempt = 1; ; attempt++) {
            const { value } = await rpc<{
              value: { blockhash: string; lastValidBlockHeight: number };
            }>('getLatestBlockhash', [{ commitment: 'confirmed' }]);
            const unsigned = createGenericMessage(
              instructions,
              collectorPublicKey,
              value.blockhash,
              BigInt(value.lastValidBlockHeight),
              units,
              dataSize,
            );
            const signed = await signTransactionMessageWithSigners(
              setTransactionMessageFeePayerSigner(collector.signer, unsigned),
            );
            const encoded = getBase64EncodedWireTransaction(signed);
            let signature: string | undefined;
            try {
              signature = await rpc<string>('sendTransaction', [
                encoded,
                {
                  encoding: 'base64',
                  preflightCommitment: 'confirmed',
                  maxRetries: 3,
                },
              ]);
              // Confirmation is a read, so riding out a transport blip here
              // retries the poll, never the transaction.
              const confirmation = await withTransientRetry(
                'confirmTransaction',
                () =>
                  connection.confirmTransaction(
                    {
                      signature: signature!,
                      blockhash: value.blockhash,
                      lastValidBlockHeight: value.lastValidBlockHeight,
                    },
                    'confirmed',
                  ),
              );
              if (confirmation.value.err !== null) {
                throw new Error(
                  `confirmation failed: ${JSON.stringify(confirmation.value.err)}`,
                );
              }
              return signature;
            } catch (error) {
              if (signature === undefined && isBlockhashNotFound(error)) {
                if (attempt >= MAX_SEND_ATTEMPTS) throw error;
                console.warn(
                  `  preflight hit BlockhashNotFound (lagging RPC node); retrying on a fresh blockhash (attempt ${attempt}/${MAX_SEND_ATTEMPTS})...`,
                );
                continue;
              }
              // Expiry without landing mirrors the wrapper send loop below:
              // the transaction can no longer land, so resending is safe once
              // a landed-check rules out the last-valid-block race.
              const expired =
                error instanceof Error &&
                (error.name === 'TransactionExpiredBlockheightExceededError' ||
                  error.message.includes('block height exceeded'));
              if (!expired || signature === undefined) throw error;
              const statuses = await rpc<{
                value: ({ err: unknown } | null)[];
              }>('getSignatureStatuses', [
                [signature],
                { searchTransactionHistory: true },
              ]);
              const status = statuses.value[0];
              if (status !== null && status.err === null) return signature;
              if (status !== null) {
                throw new Error(
                  `transaction landed with an error: ${JSON.stringify(status.err)} (${signature})`,
                );
              }
              if (attempt >= MAX_SEND_ATTEMPTS) throw error;
              console.warn(
                `  transaction expired without landing; retrying on a fresh blockhash (attempt ${attempt}/${MAX_SEND_ATTEMPTS})...`,
              );
            }
          }
        },
      },
      {
        execute,
        sweepMarkets,
        relocate: !sweepOnly,
        sweepMarketPubkeys:
          fillSnapshot === undefined ? undefined : new Set(fillSnapshot.keys()),
        onMarketsSwept:
          fillSnapshot === undefined
            ? undefined
            : (markets) => {
                acknowledgedFills += fillWatcher!.acknowledge(
                  markets,
                  fillSnapshot,
                );
              },
        onMarketsUnsweepable:
          fillSnapshot === undefined
            ? undefined
            : (markets) => {
                clearedUnsweepable += fillWatcher!.acknowledge(
                  markets,
                  fillSnapshot,
                );
              },
        globalClean,
        cleanUnbacked,
        maxUnbackedSims,
        unbackedTracker,
        skipTraders,
        minShrinkBlocks,
        minRecoveryLamports: 100_000n,
        maxMarkets,
        delayMs,
        shouldStop: () => stopRequested,
      },
    );
    console.log(
      `Core phases: ${coreResult.transactionsSent} transactions, ` +
        `${formatSOL(coreResult.recoveredLamports + coreResult.cleanRewardLamports)} recovered ` +
        `(${coreResult.marketsSelected} markets, ${coreResult.cleanableOrders} orders cleaned` +
        (coreResult.sweepsDowngraded.length > 0
          ? `; ${coreResult.sweepsDowngraded.length} swept sweep-only after a relocating sweep would not fit`
          : '') +
        (coreResult.sweepsSkipped.length > 0
          ? `; ${coreResult.sweepsSkipped.length} markets skipped (retry next pass)`
          : '') +
        (coreResult.sweepStoppedEarly
          ? '; the sweep stopped early after repeated failures'
          : '') +
        (coreResult.cleanStoppedEarly
          ? '; global clean stopped early after a failed tx (retries next pass)'
          : '') +
        `)`,
    );
    if (fillSnapshot !== undefined) {
      console.log(
        `Fill queue: ${acknowledgedFills} confirmed markets cleared` +
          (clearedUnsweepable > 0
            ? ` + ${clearedUnsweepable} unsweepable dropped`
            : '') +
          `; ${fillWatcher!.pendingCount()} pending`,
      );
    }
    if (coreOnly) {
      process.off('SIGINT', onInterrupt);
      return;
    }
  }

  console.log(`Mode: ${execute ? 'EXECUTE' : 'DRY RUN'}`);
  console.log(
    `Operation: ${closeWrappers ? 'close or defrag + collect' : withDefrag ? 'defrag + collect' : 'collect only'}`,
  );
  console.log('Transaction version: v1');
  console.log(
    `Target: ${selectedWrapper ? `single wrapper ${selectedWrapper.toBase58()}` : 'all public wrappers'}`,
  );
  console.log(`Collector: ${collectorPublicKey.toBase58()}`);
  console.log('Fetching initialized wrapper state accounts...');

  const wrapperResult = await rpc<{
    context: { slot: number };
    value: {
      pubkey: string;
      account: {
        data: [string, 'base64'];
        lamports: number;
        space: number;
      };
    }[];
  }>('getProgramAccounts', [
    WRAPPER_PROGRAM_ID.toBase58(),
    {
      commitment: 'confirmed',
      encoding: 'base64',
      // Defrag needs the whole account to walk the free list; plain collect
      // only needs the header.
      ...(withDefrag ? {} : { dataSlice: { offset: 0, length: 40 } }),
      filters: [
        {
          memcmp: { offset: 0, bytes: WRAPPER_STATE_DISCRIMINATOR_BASE58 },
        },
      ],
      withContext: true,
    },
  ]);
  const wrapperAccounts = selectedWrapper
    ? wrapperResult.value.filter(({ pubkey }) =>
        new PublicKey(pubkey).equals(selectedWrapper),
      )
    : wrapperResult.value;
  if (selectedWrapper && wrapperAccounts.length === 0) {
    throw new Error(
      `${selectedWrapper.toBase58()} is not an initialized wrapper state account`,
    );
  }
  console.log(
    `Found ${wrapperResult.value.length} initialized wrappers; selected ${wrapperAccounts.length}`,
  );

  // In defrag mode the account keeps only the rent its packed size needs, so
  // the collectible amount is measured against the predicted post-defrag
  // size. Wrappers whose free list cannot be walked are excluded: the
  // program's own validation would reject their defrag and fail the whole
  // batch. Sweep those with plain collect mode instead.
  const unpredictable: string[] = [];
  const annotated = wrapperAccounts.flatMap(({ pubkey, account }) => {
    const data = Buffer.from(account.data[0], 'base64');
    if (data.length < 40) {
      throw new Error(`RPC returned a short wrapper header for ${pubkey}`);
    }
    if (!withDefrag) {
      return [{ pubkey, account, data, predictedSpace: account.space }];
    }
    const predictedSpace = predictDefraggedSpace(data);
    if (predictedSpace === null) {
      unpredictable.push(pubkey);
      return [];
    }
    return [{ pubkey, account, data, predictedSpace }];
  });
  if (unpredictable.length > 0) {
    console.warn(
      `Excluding ${unpredictable.length} wrappers whose free list cannot be walked (defrag would reject them): ${unpredictable.join(', ')}`,
    );
  }
  const accountLengths = [
    ...new Set(annotated.map(({ predictedSpace }) => predictedSpace)),
  ];
  const rentByLength = await getRentExemptBalances(accountLengths);
  const wrappers: CollectableWrapper[] = [];
  let closures = 0;
  if (closeWrappers) console.log('Simulating wrapper closures...');
  for (const { pubkey, account, data, predictedSpace } of annotated) {
    if (stopRequested) break;
    const wrapper: CollectableWrapper = {
      pubkey: new PublicKey(pubkey),
      trader: new PublicKey(data.subarray(8, 40)),
      amount: BigInt(account.lamports) - rentByLength.get(predictedSpace)!,
      space: account.space,
      predictedSpace,
      defragCu: withDefrag ? estimateDefragCu(account.space) : undefined,
    };
    if (closeWrappers) {
      let markets: PublicKey[] | undefined;
      try {
        markets = Wrapper.deserializeWrapperBuffer(data).marketInfos.map(
          ({ market }) => market,
        );
      } catch (error) {
        console.warn(`Cannot read markets for wrapper ${pubkey}:`, error);
      }
      if (markets !== undefined) {
        const candidate: CollectableWrapper = {
          ...wrapper,
          amount: BigInt(account.lamports),
          close: { markets, fallbackAmount: wrapper.amount },
        };
        if (
          markets.length + 3 <= V1_MAX_ACCOUNT_ADDRESSES &&
          (serializedSize([candidate], collectorPublicKey, withDefrag) ??
            Infinity) <= V1_MAX_TRANSACTION_SIZE
        ) {
          // Use the on-chain seat and order checks, including markets whose
          // wrapper-side cache still lists old seats or orders.
          const transaction = compileTransaction(
            createCollectMessage(
              [candidate],
              collectorPublicKey,
              SIZE_CHECK_BLOCKHASH,
              0n,
              withDefrag,
            ),
          );
          const simulation = await simulateTransaction(
            getBase64EncodedWireTransaction(transaction),
            false,
            true,
          );
          if (simulation.err === null) {
            wrappers.push(candidate);
            closures += 1;
            continue;
          }
        }
      }
    }
    wrappers.push(wrapper);
  }
  if (closeWrappers) console.log(`${closures} wrappers eligible for close`);
  const collectableWrappers = wrappers
    .filter(({ amount }) => amount > 0n)
    .sort((a, b) => (a.amount === b.amount ? 0 : a.amount > b.amount ? -1 : 1));

  if (collectableWrappers.length === 0) {
    console.log('Nothing to collect from the selected target.');
    return;
  }

  const totalLamports = collectableWrappers.reduce(
    (sum, { amount }) => sum + amount,
    0n,
  );
  console.log(
    `${collectableWrappers.length} wrappers have ${formatSOL(totalLamports)} SOL recoverable`,
  );
  if (withDefrag) {
    const bytesFreed = collectableWrappers.reduce(
      (sum, { space, predictedSpace, close }) =>
        sum + (close ? 0 : space - (predictedSpace ?? space)),
      0,
    );
    console.log(
      `  defrag shrinks the selected wrappers by ${bytesFreed} bytes in total`,
    );
  }
  const tableLimit = 25;
  console.table(
    collectableWrappers
      .slice(0, tableLimit)
      .map(({ pubkey, trader, amount, space, predictedSpace, close }) => ({
        wrapper: pubkey.toBase58(),
        trader: trader.toBase58(),
        ...(withDefrag
          ? { bytes: space, remainingBytes: close ? 0 : predictedSpace }
          : {}),
        recoverableSOL: formatSOL(amount),
      })),
  );
  if (collectableWrappers.length > tableLimit) {
    console.log(
      `  (table shows the ${tableLimit} largest; ${collectableWrappers.length - tableLimit} more omitted)`,
    );
  }

  // Isolate each close so a change in seat or order state cannot roll back
  // other wrappers' collections in the same transaction.
  const batches = [
    ...collectableWrappers
      .filter(({ close }) => close)
      .map((wrapper) => [wrapper]),
    ...packCollectTransactions(
      collectableWrappers.filter(({ close }) => !close),
      collectorPublicKey,
      maxWrappersPerTransaction,
      withDefrag,
    ),
  ];
  const batchSizes = batches.map((batch) => batch.length);
  const maximumWireSize = Math.max(
    ...batches.map(
      (batch) =>
        serializedSize(batch, collectorPublicKey, withDefrag) ?? Infinity,
    ),
  );
  console.log('\nCollection plan:');
  console.log(`  Transactions: ${batches.length}`);
  console.log(`  Wrappers per full transaction: ${Math.max(...batchSizes)}`);
  console.log(
    `  Largest serialized transaction: ${maximumWireSize}/${V1_MAX_TRANSACTION_SIZE} bytes`,
  );
  console.log(`  Final transaction wrappers: ${batchSizes.at(-1)}`);
  if (batches.length > 1) {
    console.log(`  Delay between transactions: ${delayMs}ms`);
  }

  if (!execute) {
    if (selectedWrapper) {
      const latestBlockhash = await fetchLatestBlockhash();
      const message = createCollectMessage(
        batches[0],
        collectorPublicKey,
        latestBlockhash.blockhash,
        BigInt(latestBlockhash.lastValidBlockHeight),
        withDefrag,
      );
      const encodedTransaction = getBase64EncodedWireTransaction(
        compileTransaction(message),
      );
      console.log('\nSimulating the single-wrapper v1 transaction...');
      const simulation = await simulateTransaction(encodedTransaction, false);
      if (simulation.err !== null) {
        console.error(`Simulation failed: ${JSON.stringify(simulation.err)}`);
        for (const log of simulation.logs ?? []) console.error(`  ${log}`);
        process.exitCode = 1;
        return;
      }
      console.log(
        `Simulation passed: ${simulation.unitsConsumed ?? 'unknown'} CU, ${simulation.loadedAccountsDataSize ?? 'unknown'} loaded-account bytes${
          withDefrag && !batches[0][0].close
            ? ` (budgeted ${estimateBatchDefragCu(batches[0], withDefrag)} CU)`
            : ''
        }`,
      );
    }
    console.log(
      `\nDry run only. Re-run with ${withDefrag ? '--defrag ' : ''}${closeWrappers ? '--close-wrappers ' : ''}${selectedWrapper ? `--wrapper=${selectedWrapper.toBase58()}` : '--all-public'} --execute to submit this exact target class.`,
    );
    return;
  }

  let collected = 0;
  let collectedLamports = 0n;
  let successfulTransactions = 0;
  let failed = false;
  // A failed simulation splits its batch and retries the halves rather than
  // ending the run. Packing puts wrappers in the earliest transaction with
  // room, so a cheap one that always fails would otherwise sit in the first
  // transaction of every pass and block every wrapper behind it forever -
  // including the high-value ones the amount ordering exists to collect first.
  const queue: CollectableWrapper[][] = [...batches];
  const skipped: CollectableWrapper[] = [];
  let consecutiveFailures = 0;
  try {
    for (let index = 0; index < queue.length; index += 1) {
      const batch = queue[index];
      if (stopRequested) break;

      let simulationFailed = false;
      let landed = false;
      let landedSignature: string | undefined;
      for (let attempt = 1; attempt <= MAX_SEND_ATTEMPTS; attempt++) {
        const latestBlockhash = await fetchLatestBlockhash();
        const transaction = await buildSignedTransaction(
          batch,
          collector!,
          latestBlockhash.blockhash,
          latestBlockhash.lastValidBlockHeight,
          withDefrag,
        );
        const encodedTransaction = getBase64EncodedWireTransaction(transaction);
        const wireSize = Buffer.from(encodedTransaction, 'base64').length;

        console.log(
          `\nTx ${index + 1}/${queue.length}${attempt > 1 ? ` (attempt ${attempt}/${MAX_SEND_ATTEMPTS})` : ''}: simulating ${batch.length} wrappers (${wireSize} bytes)...`,
        );
        const simulation = await simulateTransaction(encodedTransaction, true);
        if (simulation.err !== null) {
          simulationFailed = true;
          console.error(`Simulation failed: ${JSON.stringify(simulation.err)}`);
          for (const log of simulation.logs ?? []) console.error(`  ${log}`);
          break;
        }
        const predictedCu: number = estimateBatchDefragCu(batch, withDefrag);
        console.log(
          `Simulation passed: ${simulation.unitsConsumed ?? 'unknown'} CU, ${simulation.loadedAccountsDataSize ?? 'unknown'} loaded-account bytes${
            withDefrag && !batch[0].close ? ` (budgeted ${predictedCu} CU)` : ''
          }`,
        );
        if (stopRequested) break;

        let signature: string | undefined;
        try {
          signature = await rpc<string>('sendTransaction', [
            encodedTransaction,
            {
              encoding: 'base64',
              maxRetries: 3,
              preflightCommitment: 'confirmed',
              skipPreflight: false,
            },
          ]);
          // Confirmation is a read, so riding out a transport blip here
          // retries the poll, never the transaction.
          const confirmation = await withTransientRetry(
            'confirmTransaction',
            () =>
              connection.confirmTransaction(
                { signature: signature!, ...latestBlockhash },
                'confirmed',
              ),
          );
          if (confirmation.value.err !== null) {
            throw new Error(
              `confirmation failed: ${JSON.stringify(confirmation.value.err)}`,
            );
          }
          landed = true;
          landedSignature = signature;
          break;
        } catch (error) {
          if (
            signature === undefined &&
            isBlockhashNotFound(error) &&
            attempt < MAX_SEND_ATTEMPTS
          ) {
            console.warn(
              `Tx ${index + 1}/${queue.length} preflight hit BlockhashNotFound (lagging RPC node); retrying on a fresh blockhash...`,
            );
            continue;
          }
          // An expired blockhash means the transaction can no longer land, so
          // rebuilding the same batch on a fresh blockhash is safe. Check it
          // really did not land first (last-valid-block race), and abort on
          // every other failure.
          const expired =
            error instanceof Error &&
            (error.name === 'TransactionExpiredBlockheightExceededError' ||
              error.message.includes('block height exceeded'));
          if (expired && signature !== undefined) {
            const statuses = await rpc<{
              value: ({ err: unknown } | null)[];
            }>('getSignatureStatuses', [
              [signature],
              { searchTransactionHistory: true },
            ]);
            const status = statuses.value[0];
            if (status !== null && status.err === null) {
              console.log(
                `Tx ${index + 1}/${queue.length} landed despite the expiry report (${signature}).`,
              );
              landed = true;
              landedSignature = signature;
              break;
            }
            if (status !== null) {
              failed = true;
              console.error(
                `Tx ${index + 1}/${queue.length} landed WITH an error: ${JSON.stringify(status.err)} (${signature})`,
              );
              break;
            }
            if (attempt < MAX_SEND_ATTEMPTS) {
              console.warn(
                `Tx ${index + 1}/${queue.length} expired without landing; retrying with a fresh blockhash...`,
              );
              continue;
            }
          }
          failed = true;
          console.error(`Tx ${index + 1}/${queue.length} failed:`, error);
          break;
        }
      }
      // Composition problem: split and retry the halves at this same position,
      // so the second half is still attempted even if the first keeps failing.
      // A lone wrapper that cannot simulate is reported and left for a later
      // pass; the rest of the sweep continues.
      if (simulationFailed && !stopRequested) {
        const wrapper = batch[0];
        if (wrapper.close) {
          const { fallbackAmount } = wrapper.close;
          console.warn(
            `  ${wrapper.pubkey.toBase58()} can no longer close; using normal defrag collection if it has recoverable fees or rent`,
          );
          if (fallbackAmount > 0n) {
            queue[index] = [
              { ...wrapper, amount: fallbackAmount, close: undefined },
            ];
            index -= 1;
          }
          continue;
        }
        if (batch.length > 1) {
          const [first, second] = splitBatch(batch);
          console.warn(
            `  splitting into ${first.length} + ${second.length} wrappers and retrying`,
          );
          queue.splice(index, 1, first, second);
          index -= 1;
          continue;
        }
        skipped.push(batch[0]);
        consecutiveFailures += 1;
        console.warn(
          `  skipping ${batch[0].pubkey.toBase58()} for this pass (${consecutiveFailures} in a row)`,
        );
        if (consecutiveFailures >= MAX_CONSECUTIVE_WRAPPER_FAILURES) {
          failed = true;
          console.error(
            `  ${consecutiveFailures} wrappers failed alone in a row; the cause looks systemic, stopping`,
          );
          break;
        }
        continue;
      }
      // A send or confirmation failure is about the network rather than this
      // batch's contents, and the retries above have already been spent, so it
      // still stops the run.
      if (!landed || failed || stopRequested) {
        if (!landed && !failed && !stopRequested) failed = true;
        break;
      }
      consecutiveFailures = 0;

      const batchLamports = batch.reduce((sum, { amount }) => sum + amount, 0n);
      collected += batch.length;
      collectedLamports += batchLamports;
      successfulTransactions += 1;
      console.log(
        `Confirmed tx ${index + 1}/${queue.length}: ${batch.length} wrappers, ${formatSOL(batchLamports)} SOL, ${landedSignature}`,
      );

      if (index + 1 < queue.length && !stopRequested) {
        console.log(
          `Waiting ${delayMs}ms before the next transaction (Ctrl-C to stop)...`,
        );
        await sleep(delayMs, () => stopRequested);
      }
    }
  } finally {
    process.off('SIGINT', onInterrupt);
  }

  console.log(
    `\nCollected ${formatSOL(collectedLamports)} SOL from ${collected}/${collectableWrappers.length} wrappers in ${successfulTransactions}/${queue.length} transactions.`,
  );
  if (skipped.length > 0) {
    console.warn(
      `${skipped.length} wrapper(s) could not be simulated and were left for a later pass: ` +
        skipped.map(({ pubkey }) => pubkey.toBase58()).join(', '),
    );
  }
  if (stopRequested) console.log('Stopped by operator request.');
  // A skipped wrapper no longer ends the sweep, but it still has to be visible
  // to whatever ran the sweep: before splitting existed, any such failure left
  // a non-zero exit, and a cron that only reads the status would otherwise stop
  // noticing a wrapper that fails on every single pass.
  if (failed || skipped.length > 0) process.exitCode = 1;
}

// Optionally run forever on an interval instead of once, so the collector can
// be left running without an external cron. A normal pass is a full collection;
// fill-filtered mode carries only its in-memory pending market set between
// passes. A pass that throws is logged and the loop continues rather than dying.
// run() installs and removes its own SIGINT handler per pass; the loop adds its
// own flag so Ctrl-C stops it between passes and during the interval sleep too.
async function main(): Promise<void> {
  loadUnbackedState();
  if (process.argv.includes('--help')) {
    await run();
    return;
  }
  const loopArg = process.argv.find((a) => a.startsWith('--loop='))?.slice(7);
  const filledSinceDefrag = process.argv.includes('--filled-since-defrag');
  if (filledSinceDefrag && loopArg === undefined) {
    throw new Error(
      '--filled-since-defrag requires --loop=SECONDS so fills can be observed between passes',
    );
  }
  if (filledSinceDefrag && !process.argv.includes('--markets')) {
    throw new Error(
      '--filled-since-defrag filters the market sweep; pass --markets as well',
    );
  }
  if (loopArg === undefined) {
    await run();
    saveUnbackedState();
    return;
  }
  const loopSeconds = Number(loopArg);
  if (!Number.isFinite(loopSeconds) || loopSeconds <= 0) {
    throw new Error(
      `invalid --loop: ${loopArg} (interval in seconds, must be > 0)`,
    );
  }
  const fillWatcher = filledSinceDefrag ? createFillWatcher() : undefined;
  let stopLoop = false;
  const onLoopInterrupt = () => {
    stopLoop = true;
    fillWatcher?.close();
    console.error(
      '\nStop requested; finishing the current pass, then exiting the loop.',
    );
  };
  process.on('SIGINT', onLoopInterrupt);
  // Fixed-rate schedule: a pass starts every `loopSeconds` measured from the
  // PREVIOUS pass's start, not from its end, so run time does not stack on top
  // of the interval. If a pass runs longer than the interval, the next starts
  // immediately after it (never concurrently - passes are strictly
  // sequential, so there is no overlap), and the schedule simply stops drifting
  // further behind rather than trying to catch up with back-to-back passes.
  const intervalMs = loopSeconds * 1000;
  try {
    for (let pass = 1; !stopLoop; pass += 1) {
      if (fillWatcher !== undefined) {
        console.log('Waiting for the fill feed before the next pass...');
        try {
          await fillWatcher.waitUntilConnected();
        } catch (error) {
          if (stopLoop) break;
          throw error;
        }
      }
      const startedAt = Date.now();
      console.log(
        `\n===== collection pass ${pass} @ ${new Date().toISOString()} =====`,
      );
      try {
        await run(fillWatcher);
      } catch (error) {
        console.error(`pass ${pass} failed:`, describeError(error));
      }
      // Persist after every pass (even a failed one), so a restart resumes from
      // the latest unbacked-order baseline. Fill state stays memory-only.
      saveUnbackedState();
      if (stopLoop) break;
      const elapsedMs = Date.now() - startedAt;
      const waitMs = intervalMs - elapsedMs;
      if (waitMs > 0) {
        console.log(
          `pass took ${(elapsedMs / 1000).toFixed(1)}s; sleeping ${(waitMs / 1000).toFixed(1)}s ` +
            `to keep the ${loopSeconds}s interval (Ctrl-C to stop)`,
        );
        await sleep(waitMs, () => stopLoop);
      } else {
        console.log(
          `pass took ${(elapsedMs / 1000).toFixed(1)}s, over the ${loopSeconds}s interval; ` +
            `starting the next pass immediately`,
        );
      }
    }
  } finally {
    fillWatcher?.close();
    process.off('SIGINT', onLoopInterrupt);
  }
  console.log('loop stopped.');
}

if (require.main === module) {
  main().catch((error) => {
    console.error('Error:', error);
    process.exit(1);
  });
}
