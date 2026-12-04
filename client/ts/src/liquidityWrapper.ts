import {
  AccountInfo,
  AccountMeta,
  Connection,
  PublicKey,
  SystemProgram,
  TransactionInstruction,
} from '@solana/web3.js';
import { getAssociatedTokenAddressSync } from '@solana/spl-token';
import { PROGRAM_ID as MANIFEST_PROGRAM_ID } from './manifest';
import { getGlobalAddress, getGlobalVaultAddress } from './utils/global';
import { getVaultAddress } from './utils/market';

/**
 * Client for the liquidity-wrapper program, which runs a ladder of reverse
 * orders on one Manifest market as a position with its own seat. Written by
 * hand, not generated: the program's instruction data is raw little-endian
 * bytes, which the IDL cannot describe. See
 * programs/liquidity-wrapper/src/instruction.rs for what each instruction
 * does.
 */

export const LIQUIDITY_WRAPPER_PROGRAM_ID = new PublicKey(
  'LmNFSyRwGNzN8VxzoUXkFr8zr6qDjDJQjGqz9krEEFT',
);

/** POSITION_DISCRIMINANT in state.rs: the bytes "mfxposn0" as a u64. */
export const POSITION_DISCRIMINANT: bigint =
  Buffer.from('mfxposn0').readBigUInt64LE(0);
/** Size of the fixed header of a position account. */
export const POSITION_HEADER_SIZE = 136;

export const LADDER_VERSION = 2;
/** Most orders one ladder may describe. */
export const MAX_TOTAL_ORDERS = 1024;
/** Most bytes an encoded ladder may take. */
export const MAX_LADDER_BYTES = 1024;
/**
 * Most orders one PlaceOrders instruction may place. Mirrors the program's
 * MAX_ORDERS_PER_PLACE: MAX_PERMITTED_DATA_INCREASE (10240) / MARKET_BLOCK_SIZE
 * (80) less 5 spare blocks and 2 for a seat claim. The program splits them
 * into Manifest batches of up to 85; fewer may be needed to fit compute.
 */
export const MAX_ORDERS_PER_PLACE = 121;
/** Most orders one band may hold. */
export const MAX_BAND_LEVELS = 255;
/** Band flag: spreads in 1e-8, placed as ReverseTight. */
export const BAND_TIGHT = 1;
/** Band flag: edges in hundredths of a basis point. */
export const BAND_FINE = 2;
const LADDER_HEADER_BYTES = 4;
const BAND_BYTES = 26;
const PRICE_BYTES = 5;

enum PositionInstruction {
  CreatePosition = 0,
  PlaceOrders = 1,
  ClosePosition = 2,
  CancelOrders = 3,
}

/**
 * A price in quote tokens per base token, `mantissa * 10^exponent`. It does
 * not depend on either mint's decimals.
 */
export interface PositionPrice {
  /** u32, nonzero when set. */
  mantissa: number;
  /** i8, between -40 and 20. */
  exponent: number;
}

/**
 * One band of a ladder: `levels` orders spread evenly over [lo, hi] around
 * the opening price. The reverse spread and the size each run in a straight
 * line from the band's lowest level to its highest; a flat band gives both
 * ends the same, see `flatBand`.
 *
 * To make sizes taper away from the price, a band of bids rises towards its
 * high end and a band of asks falls; to make spreads widen away from the
 * price, the other way round. Several bands give any other curve.
 */
export interface LadderBand {
  /**
   * Lower edge from the opening price (i16): basis points, or hundredths of one
   * when `fine`. Above -100%.
   */
  lo: number;
  /** Upper edge from the opening price, in the same unit (i16, above lo). */
  hi: number;
  /** Number of orders in the band (u8, nonzero). */
  levels: number;
  /**
   * Spreads in 1e-8 (up to 6.5535 bps), placed as ReverseTight. Otherwise
   * in tenths of a basis point, placed as ReverseTight below 6.6 bps and as
   * Reverse from there.
   */
  tight: boolean;
  /** Edges in hundredths of a basis point (up to ±327.67 bps). */
  fine: boolean;
  /** Reverse spread of the lowest level (u16, nonzero), see `tight`. */
  spreadLo: number;
  /** Reverse spread of the highest level (u16, nonzero), see `tight`. */
  spreadHi: number;
  /** Size of the lowest level's order in quote atoms. */
  sizeLoQuoteAtoms: bigint;
  /** Size of the highest level's order in quote atoms. */
  sizeHiQuoteAtoms: bigint;
}

/** A band whose orders all have the same spread and the same size. */
export function flatBand(band: {
  lo: number;
  hi: number;
  levels: number;
  spread: number;
  sizeQuoteAtoms: bigint;
  tight?: boolean;
  fine?: boolean;
}): LadderBand {
  return {
    lo: band.lo,
    hi: band.hi,
    levels: band.levels,
    tight: band.tight ?? false,
    fine: band.fine ?? false,
    spreadLo: band.spread,
    spreadHi: band.spread,
    sizeLoQuoteAtoms: band.sizeQuoteAtoms,
    sizeHiQuoteAtoms: band.sizeQuoteAtoms,
  };
}

/**
 * The reverse spread (in the band's unit, see `LadderBand.tight`) and size
 * (quote atoms) of level `level` of a band, counted from its low edge, with
 * the program's integer arithmetic.
 */
export function bandLevelShape(
  band: LadderBand,
  level: number,
): { spread: number; sizeQuoteAtoms: bigint } {
  const lerp = (lo: bigint, hi: bigint): bigint => {
    if (band.levels <= 1) {
      return lo;
    }
    const last = BigInt(band.levels - 1);
    return hi >= lo
      ? lo + ((hi - lo) * BigInt(level)) / last
      : lo - ((lo - hi) * BigInt(level)) / last;
  };
  return {
    spread: Number(lerp(BigInt(band.spreadLo), BigInt(band.spreadHi))),
    sizeQuoteAtoms: lerp(band.sizeLoQuoteAtoms, band.sizeHiQuoteAtoms),
  };
}

/** One balance snapshot of a position. */
export interface PositionSnapshot {
  baseAtoms: bigint;
  quoteAtoms: bigint;
  price: PositionPrice;
}

/** A position account, parsed. */
export interface PositionData {
  owner: PublicKey;
  market: PublicKey;
  /** Unix seconds, also part of the position's PDA seeds. */
  createdAt: number;
  /** Unix seconds, 0 while the position is open. */
  closedAt: number;
  /** What placing the ladder took from the owner so far. */
  createdWith: PositionSnapshot;
  /** What closing handed back to the owner so far. */
  closedWith: PositionSnapshot;
  totalOrders: number;
  bands: LadderBand[];
  /** One entry per order of the ladder, true once that order was placed. */
  placed: boolean[];
}

export function getPositionAddress(
  owner: PublicKey,
  market: PublicKey,
  createdAt: number,
): PublicKey {
  const createdAtBytes = Buffer.alloc(4);
  createdAtBytes.writeUInt32LE(createdAt);
  return PublicKey.findProgramAddressSync(
    [
      Buffer.from('position'),
      owner.toBuffer(),
      market.toBuffer(),
      createdAtBytes,
    ],
    LIQUIDITY_WRAPPER_PROGRAM_ID,
  )[0];
}

/**
 * The system account that holds the position's seat on the market and owns
 * its two token accounts.
 */
export function getTraderAddress(position: PublicKey): PublicKey {
  return PublicKey.findProgramAddressSync(
    [Buffer.from('trader'), position.toBuffer()],
    LIQUIDITY_WRAPPER_PROGRAM_ID,
  )[0];
}

function encodePrice(price: PositionPrice): Buffer {
  const out = Buffer.alloc(PRICE_BYTES);
  out.writeUInt32LE(price.mantissa, 0);
  out.writeInt8(price.exponent, 4);
  return out;
}

function decodePrice(data: Buffer, offset: number): PositionPrice {
  return {
    mantissa: data.readUInt32LE(offset),
    exponent: data.readInt8(offset + 4),
  };
}

/**
 * Encodes a ladder, refusing what the program would refuse at creation.
 *
 * The program accepts up to MAX_LADDER_BYTES, but a ladder also has to fit
 * the transaction that creates the position: about 31 bands when
 * CreatePosition is the transaction's only instruction.
 */
export function encodeLadder(bands: LadderBand[]): Buffer {
  const length = LADDER_HEADER_BYTES + bands.length * BAND_BYTES;
  if (bands.length === 0 || length > MAX_LADDER_BYTES) {
    throw new Error(`A ladder cannot have ${bands.length} bands`);
  }
  let totalOrders = 0;
  bands.forEach((band, i) => {
    const edgeE8 = band.fine ? 100 : 10_000;
    if (
      !Number.isInteger(band.levels) ||
      band.levels <= 0 ||
      band.levels > MAX_BAND_LEVELS ||
      band.hi <= band.lo ||
      band.lo * edgeE8 <= -100_000_000 ||
      band.spreadLo <= 0 ||
      band.spreadHi <= 0
    ) {
      throw new Error(`Band ${i} is not one the program accepts`);
    }
    totalOrders += band.levels;
  });
  if (totalOrders > MAX_TOTAL_ORDERS) {
    throw new Error(`A ladder cannot describe ${totalOrders} orders`);
  }
  const out = Buffer.alloc(length);
  out.writeUInt8(LADDER_VERSION, 0);
  out.writeUInt8(bands.length, 1);
  bands.forEach((band, i) => {
    const offset = LADDER_HEADER_BYTES + i * BAND_BYTES;
    out.writeInt16LE(band.lo, offset);
    out.writeInt16LE(band.hi, offset + 2);
    out.writeUInt8(band.levels, offset + 4);
    out.writeUInt8(
      (band.tight ? BAND_TIGHT : 0) | (band.fine ? BAND_FINE : 0),
      offset + 5,
    );
    out.writeUInt16LE(band.spreadLo, offset + 6);
    out.writeUInt16LE(band.spreadHi, offset + 8);
    out.writeBigUInt64LE(band.sizeLoQuoteAtoms, offset + 10);
    out.writeBigUInt64LE(band.sizeHiQuoteAtoms, offset + 18);
  });
  return out;
}

export function decodeLadder(data: Buffer): LadderBand[] {
  if (data.length < LADDER_HEADER_BYTES || data[0] !== LADDER_VERSION) {
    throw new Error('Unsupported ladder version');
  }
  if (data[2] !== 0 || data[3] !== 0) {
    throw new Error('Unsupported ladder header');
  }
  const bandCount = data[1];
  if (data.length !== LADDER_HEADER_BYTES + bandCount * BAND_BYTES) {
    throw new Error('Ladder length does not match its band count');
  }
  const bands: LadderBand[] = [];
  for (let i = 0; i < bandCount; i++) {
    const offset = LADDER_HEADER_BYTES + i * BAND_BYTES;
    const flags = data.readUInt8(offset + 5);
    if ((flags & ~(BAND_TIGHT | BAND_FINE)) !== 0) {
      throw new Error(`Unsupported flags on band ${i}`);
    }
    bands.push({
      lo: data.readInt16LE(offset),
      hi: data.readInt16LE(offset + 2),
      levels: data.readUInt8(offset + 4),
      tight: (flags & BAND_TIGHT) !== 0,
      fine: (flags & BAND_FINE) !== 0,
      spreadLo: data.readUInt16LE(offset + 6),
      spreadHi: data.readUInt16LE(offset + 8),
      sizeLoQuoteAtoms: data.readBigUInt64LE(offset + 10),
      sizeHiQuoteAtoms: data.readBigUInt64LE(offset + 18),
    });
  }
  return bands;
}

function decodeSnapshot(data: Buffer, offset: number): PositionSnapshot {
  return {
    baseAtoms: data.readBigUInt64LE(offset),
    quoteAtoms: data.readBigUInt64LE(offset + 8),
    price: decodePrice(data, offset + 16),
  };
}

/**
 * Accounts of PlaceOrders and ClosePosition. The trader's token accounts
 * default to its associated token accounts, which the caller must create
 * before placing orders; the owner's default to the owner's associated ones.
 */
export interface TradingAccounts {
  owner: PublicKey;
  position: PublicKey;
  market: PublicKey;
  baseMint: PublicKey;
  quoteMint: PublicKey;
  baseTokenProgram: PublicKey;
  quoteTokenProgram: PublicKey;
  ownerBase?: PublicKey;
  ownerQuote?: PublicKey;
  traderBase?: PublicKey;
  traderQuote?: PublicKey;
}

function readonly(pubkey: PublicKey): AccountMeta {
  return { pubkey, isSigner: false, isWritable: false };
}

function writable(pubkey: PublicKey): AccountMeta {
  return { pubkey, isSigner: false, isWritable: true };
}

function tradingKeys(accounts: TradingAccounts): AccountMeta[] {
  const trader = getTraderAddress(accounts.position);
  const ata = (
    mint: PublicKey,
    owner: PublicKey,
    tokenProgram: PublicKey,
  ): PublicKey =>
    getAssociatedTokenAddressSync(mint, owner, true, tokenProgram);
  return [
    { pubkey: accounts.owner, isSigner: true, isWritable: true },
    writable(accounts.position),
    writable(trader),
    writable(accounts.market),
    readonly(SystemProgram.programId),
    readonly(MANIFEST_PROGRAM_ID),
    readonly(accounts.baseMint),
    readonly(accounts.quoteMint),
    writable(
      accounts.ownerBase ??
        ata(accounts.baseMint, accounts.owner, accounts.baseTokenProgram),
    ),
    writable(
      accounts.ownerQuote ??
        ata(accounts.quoteMint, accounts.owner, accounts.quoteTokenProgram),
    ),
    writable(
      accounts.traderBase ??
        ata(accounts.baseMint, trader, accounts.baseTokenProgram),
    ),
    writable(
      accounts.traderQuote ??
        ata(accounts.quoteMint, trader, accounts.quoteTokenProgram),
    ),
    writable(getVaultAddress(accounts.market, accounts.baseMint)),
    writable(getVaultAddress(accounts.market, accounts.quoteMint)),
    readonly(accounts.baseTokenProgram),
    readonly(accounts.quoteTokenProgram),
  ];
}

/**
 * Market data indices as the program takes them: u32, strictly increasing.
 * Sorted and deduplicated here, since which orders are cancelled does not
 * depend on the order they are named in.
 */
function marketIndexList(indices: number[]): Buffer {
  const sorted = [...new Set(indices)].sort((a, b) => a - b);
  const out = Buffer.alloc(sorted.length * 4);
  sorted.forEach((value, i) => out.writeUInt32LE(value, i * 4));
  return out;
}

/**
 * Creates the position and its trader, and claims the trader's seat on the
 * market. The position's address is `getPositionAddress(owner, market,
 * createdAt)`; `createdAt` must be within five minutes of the cluster clock.
 */
export function createCreatePositionInstruction(params: {
  owner: PublicKey;
  market: PublicKey;
  baseMint: PublicKey;
  quoteMint: PublicKey;
  /** Unix seconds. */
  createdAt: number;
  /** The opening price the ladder is laid around. */
  price: PositionPrice;
  bands: LadderBand[];
}): TransactionInstruction {
  const position = getPositionAddress(
    params.owner,
    params.market,
    params.createdAt,
  );
  const head = Buffer.alloc(5);
  head.writeUInt8(PositionInstruction.CreatePosition, 0);
  head.writeUInt32LE(params.createdAt, 1);
  return new TransactionInstruction({
    programId: LIQUIDITY_WRAPPER_PROGRAM_ID,
    keys: [
      { pubkey: params.owner, isSigner: true, isWritable: true },
      writable(position),
      writable(getTraderAddress(position)),
      writable(params.market),
      readonly(SystemProgram.programId),
      readonly(MANIFEST_PROGRAM_ID),
      readonly(params.baseMint),
      readonly(params.quoteMint),
    ],
    data: Buffer.concat([
      head,
      encodePrice(params.price),
      encodeLadder(params.bands),
    ]),
  });
}

/**
 * Places the orders of the ladder at these indices, nearest the opening
 * price first on each side.
 */
export function createPlaceOrdersInstruction(
  accounts: TradingAccounts,
  orderIndices: number[],
): TransactionInstruction {
  if (orderIndices.length === 0 || orderIndices.length > MAX_ORDERS_PER_PLACE) {
    throw new Error(
      `PlaceOrders takes 1 to ${MAX_ORDERS_PER_PLACE} orders, not ${orderIndices.length}`,
    );
  }
  const data = Buffer.alloc(1 + orderIndices.length * 2);
  data.writeUInt8(PositionInstruction.PlaceOrders, 0);
  orderIndices.forEach((index, i) => data.writeUInt16LE(index, 1 + i * 2));
  const keys = tradingKeys(accounts);
  for (const mint of [accounts.baseMint, accounts.quoteMint]) {
    keys.push(writable(getGlobalAddress(mint)));
    keys.push(writable(getGlobalVaultAddress(mint)));
  }
  return new TransactionInstruction({
    programId: LIQUIDITY_WRAPPER_PROGRAM_ID,
    keys,
    data,
  });
}

/**
 * Cancels the seat's orders at these market data indices, in any order,
 * withdraws the seat's balances to the owner and writes the closing snapshot.
 */
export function createClosePositionInstruction(
  accounts: TradingAccounts,
  price: PositionPrice,
  marketDataIndices: number[],
): TransactionInstruction {
  return new TransactionInstruction({
    programId: LIQUIDITY_WRAPPER_PROGRAM_ID,
    keys: tradingKeys(accounts),
    data: Buffer.concat([
      Buffer.from([PositionInstruction.ClosePosition]),
      encodePrice(price),
      marketIndexList(marketDataIndices),
    ]),
  });
}

/**
 * Cancels the seat's orders at these market data indices, in any order, for
 * ladders too long to cancel inside one ClosePosition.
 */
export function createCancelOrdersInstruction(
  params: { owner: PublicKey; position: PublicKey; market: PublicKey },
  price: PositionPrice,
  marketDataIndices: number[],
): TransactionInstruction {
  return new TransactionInstruction({
    programId: LIQUIDITY_WRAPPER_PROGRAM_ID,
    keys: [
      { pubkey: params.owner, isSigner: true, isWritable: false },
      writable(params.position),
      writable(getTraderAddress(params.position)),
      writable(params.market),
      readonly(SystemProgram.programId),
      readonly(MANIFEST_PROGRAM_ID),
    ],
    data: Buffer.concat([
      Buffer.from([PositionInstruction.CancelOrders]),
      encodePrice(price),
      marketIndexList(marketDataIndices),
    ]),
  });
}

/**
 * Position object used for reading a liquidity-wrapper position account.
 */
export class Position {
  /** Public key of the position account. */
  address: PublicKey;
  private data: PositionData;

  private constructor(address: PublicKey, data: PositionData) {
    this.address = address;
    this.data = data;
  }

  static async loadFromAddress({
    connection,
    address,
  }: {
    connection: Connection;
    address: PublicKey;
  }): Promise<Position> {
    const accountInfo: AccountInfo<Buffer> | null =
      await connection.getAccountInfo(address);
    if (!accountInfo) {
      throw new Error(`Failed to load ${address}`);
    }
    if (!accountInfo.owner.equals(LIQUIDITY_WRAPPER_PROGRAM_ID)) {
      throw new Error(`${address} is not a liquidity-wrapper account`);
    }
    return Position.loadFromBuffer({ address, buffer: accountInfo.data });
  }

  static loadFromBuffer({
    address,
    buffer,
  }: {
    address: PublicKey;
    buffer: Buffer;
  }): Position {
    return new Position(address, Position.deserializePositionBuffer(buffer));
  }

  static deserializePositionBuffer(data: Buffer): PositionData {
    if (data.length < POSITION_HEADER_SIZE) {
      throw new Error('Position account is truncated');
    }
    if (data.readBigUInt64LE(0) !== POSITION_DISCRIMINANT) {
      throw new Error('Invalid position discriminant');
    }
    const totalOrders = data.readUInt16LE(128);
    const ladderLen = data.readUInt16LE(132);
    const bitmapStart = POSITION_HEADER_SIZE + ladderLen;
    if (data.length !== bitmapStart + Math.ceil(totalOrders / 8)) {
      throw new Error('Position account has an unexpected length');
    }
    const placed: boolean[] = [];
    for (let k = 0; k < totalOrders; k++) {
      placed.push((data[bitmapStart + (k >> 3)] & (1 << (k & 7))) !== 0);
    }
    return {
      owner: new PublicKey(data.subarray(8, 40)),
      market: new PublicKey(data.subarray(40, 72)),
      createdAt: data.readUInt32LE(72),
      closedAt: data.readUInt32LE(76),
      createdWith: decodeSnapshot(data, 80),
      closedWith: decodeSnapshot(data, 104),
      totalOrders,
      bands: decodeLadder(data.subarray(POSITION_HEADER_SIZE, bitmapStart)),
      placed,
    };
  }

  getData(): PositionData {
    return this.data;
  }

  /** The system account holding the position's seat and token accounts. */
  trader(): PublicKey {
    return getTraderAddress(this.address);
  }

  isClosed(): boolean {
    return this.data.closedAt !== 0;
  }

  /** A CancelOrders or ClosePosition recorded the closing price. */
  isClosing(): boolean {
    return this.data.closedWith.price.mantissa !== 0;
  }

  /** Indices of the ladder's orders that have not been placed yet. */
  unplacedOrderIndices(): number[] {
    return this.data.placed.flatMap((placed, k) => (placed ? [] : [k]));
  }
}
