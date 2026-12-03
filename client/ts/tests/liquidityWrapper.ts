import { assert } from 'chai';
import {
  Keypair,
  PACKET_DATA_SIZE,
  PublicKey,
  SystemProgram,
  TransactionMessage,
} from '@solana/web3.js';
import {
  TOKEN_PROGRAM_ID,
  getAssociatedTokenAddressSync,
} from '@solana/spl-token';
import { PROGRAM_ID as MANIFEST_PROGRAM_ID } from '../src/manifest';
import { getGlobalAddress, getGlobalVaultAddress } from '../src/utils/global';
import { getVaultAddress } from '../src/utils/market';
import {
  BAND_FINE,
  BAND_TIGHT,
  LIQUIDITY_WRAPPER_PROGRAM_ID,
  LadderBand,
  MAX_BAND_LEVELS,
  MAX_ORDERS_PER_PLACE,
  MAX_TOTAL_ORDERS,
  POSITION_HEADER_SIZE,
  Position,
  TradingAccounts,
  bandLevelShape,
  createCancelOrdersInstruction,
  createClosePositionInstruction,
  createCreatePositionInstruction,
  createPlaceOrdersInstruction,
  decodeLadder,
  encodeLadder,
  flatBand,
  getPositionAddress,
  getTraderAddress,
} from '../src/liquidityWrapper';

// Checked against client/idl/liquidity_wrapper.json, which shank generates
// from the program's instruction enum.
// eslint-disable-next-line @typescript-eslint/no-var-requires
const idl = require('../../idl/liquidity_wrapper.json');

const BANDS: LadderBand[] = [
  flatBand({
    lo: -500,
    hi: -10,
    levels: 5,
    spread: 25,
    sizeQuoteAtoms: 1_000n,
  }),
  // Asks whose sizes taper and whose spreads widen away from the price.
  {
    lo: 10,
    hi: 500,
    levels: 10,
    tight: false,
    fine: false,
    spreadLo: 40,
    spreadHi: 200,
    sizeLoQuoteAtoms: 2n ** 40n,
    sizeHiQuoteAtoms: 2_000_000n,
  },
];

function assertMatchesIdl(
  name: string,
  keys: { isSigner: boolean; isWritable: boolean }[],
  data: Buffer,
): void {
  const instruction = idl.instructions.find(
    (ix: { name: string }) => ix.name === name,
  );
  assert.equal(data[0], instruction.discriminant.value);
  assert.deepEqual(
    keys.map((key) => [key.isWritable, key.isSigner]),
    instruction.accounts.map((a: { isMut: boolean; isSigner: boolean }) => [
      a.isMut,
      a.isSigner,
    ]),
  );
}

describe('Liquidity wrapper client', () => {
  const owner = Keypair.generate().publicKey;
  const market = Keypair.generate().publicKey;
  const baseMint = Keypair.generate().publicKey;
  const quoteMint = Keypair.generate().publicKey;
  const createdAt = 1_800_000_000;
  const position = getPositionAddress(owner, market, createdAt);
  const trader = getTraderAddress(position);
  const tradingAccounts: TradingAccounts = {
    owner,
    position,
    market,
    baseMint,
    quoteMint,
    baseTokenProgram: TOKEN_PROGRAM_ID,
    quoteTokenProgram: TOKEN_PROGRAM_ID,
  };

  it('Ladder round trips', () => {
    const bytes = encodeLadder(BANDS);
    assert.equal(bytes.length, 4 + 2 * 26);
    assert.deepEqual(decodeLadder(bytes), BANDS);
    // version, band count, flags, reserved.
    assert.deepEqual([...bytes.subarray(0, 4)], [2, 2, 0, 0]);
    // lo i16, hi i16, levels u8, flags u8, spread lo and hi u16, size lo and
    // hi u64. Without flags, as a u16 level count read before there were any.
    assert.deepEqual(
      [...bytes.subarray(4 + 26, 4 + 26 + 10)],
      [10, 0, 244, 1, 10, 0, 40, 0, 200, 0],
    );
    assert.equal(bytes.readBigUInt64LE(4 + 26 + 10), 2n ** 40n);
    assert.equal(bytes.readBigUInt64LE(4 + 26 + 18), 2_000_000n);
  });

  it('Band flags round trip', () => {
    const bands: LadderBand[] = [
      { ...BANDS[0], tight: true },
      { ...BANDS[1], fine: true },
      { ...BANDS[1], tight: true, fine: true },
    ];
    const bytes = encodeLadder(bands);
    assert.equal(bytes.length, 4 + 3 * 26);
    assert.deepEqual([...bytes.subarray(0, 4)], [2, 3, 0, 0]);
    assert.deepEqual(
      [0, 1, 2].map((i) => bytes[4 + i * 26 + 5]),
      [BAND_TIGHT, BAND_FINE, BAND_TIGHT | BAND_FINE],
    );
    assert.deepEqual(decodeLadder(bytes), bands);
    // Reserved bytes and flags this client does not know are refused, not
    // misread.
    for (const [at, value] of [
      [2, 1],
      [3, 1],
      [4 + 5, 4],
    ]) {
      const odd = Buffer.from(bytes);
      odd[at] = value;
      assert.throws(() => decodeLadder(odd));
    }
  });

  it('Band levels run in a straight line between the ends', () => {
    const [flat, shaped] = BANDS;
    assert.deepEqual(bandLevelShape(flat, 3), {
      spread: 25,
      sizeQuoteAtoms: 1_000n,
    });
    assert.deepEqual(bandLevelShape(shaped, 0), {
      spread: 40,
      sizeQuoteAtoms: 2n ** 40n,
    });
    assert.deepEqual(bandLevelShape(shaped, 9), {
      spread: 200,
      sizeQuoteAtoms: 2_000_000n,
    });
    // Rounded towards the low end, as the program does.
    assert.deepEqual(bandLevelShape(shaped, 4), {
      spread: 40 + Math.floor((160 * 4) / 9),
      sizeQuoteAtoms: 2n ** 40n - ((2n ** 40n - 2_000_000n) * 4n) / 9n,
    });
    assert.deepEqual(bandLevelShape({ ...shaped, levels: 1 }, 0), {
      spread: 40,
      sizeQuoteAtoms: 2n ** 40n,
    });
  });

  it('Ladders the program would refuse are not encoded', () => {
    const [flat, shaped] = BANDS;
    const refused: LadderBand[][] = [
      [],
      [{ ...flat, levels: 0 }],
      [{ ...flat, levels: MAX_BAND_LEVELS + 1 }],
      [{ ...flat, hi: flat.lo }],
      [{ ...flat, lo: -10_000 }],
      [{ ...shaped, spreadLo: 0 }],
      [{ ...shaped, spreadHi: 0 }],
      [
        ...Array(4).fill({ ...flat, levels: MAX_BAND_LEVELS }),
        { ...flat, levels: 5 },
      ],
      Array(40).fill(flat),
    ];
    for (const bands of refused) {
      assert.throws(() => encodeLadder(bands));
    }
    // A fine band's edges, in hundredths, are always above -100%.
    encodeLadder([{ ...flat, lo: -32_768, hi: -1, fine: true }]);
    encodeLadder([
      ...Array(4).fill({ ...flat, levels: MAX_BAND_LEVELS }),
      { ...flat, levels: MAX_TOTAL_ORDERS - 4 * MAX_BAND_LEVELS },
    ]);
    assert.equal(encodeLadder(Array(39).fill(flat)).length, 1018);
  });

  it('A creation alone in its transaction holds 31 bands', () => {
    const size = (bandCount: number): number => {
      const ix = createCreatePositionInstruction({
        owner,
        market,
        baseMint,
        quoteMint,
        createdAt,
        price: { mantissa: 123_456, exponent: -3 },
        bands: Array(bandCount).fill(BANDS[1]),
      });
      const message = new TransactionMessage({
        payerKey: owner,
        recentBlockhash: PublicKey.default.toBase58(),
        instructions: [ix],
      }).compileToLegacyMessage();
      return 1 + 64 + message.serialize().length;
    };
    assert.isAtMost(size(31), PACKET_DATA_SIZE);
    assert.isAbove(size(32), PACKET_DATA_SIZE);
  });

  it('CreatePosition', () => {
    const ix = createCreatePositionInstruction({
      owner,
      market,
      baseMint,
      quoteMint,
      createdAt,
      price: { mantissa: 123_456, exponent: -3 },
      bands: BANDS,
    });
    assert.ok(ix.programId.equals(LIQUIDITY_WRAPPER_PROGRAM_ID));
    assertMatchesIdl('CreatePosition', ix.keys, ix.data);
    assert.deepEqual(
      ix.keys.map((key) => key.pubkey.toBase58()),
      [
        owner,
        position,
        trader,
        market,
        SystemProgram.programId,
        MANIFEST_PROGRAM_ID,
        baseMint,
        quoteMint,
      ].map((key) => key.toBase58()),
    );
    assert.equal(ix.data.readUInt32LE(1), createdAt);
    assert.equal(ix.data.readUInt32LE(5), 123_456);
    assert.equal(ix.data.readInt8(9), -3);
    assert.deepEqual(ix.data.subarray(10), encodeLadder(BANDS));
  });

  it('PlaceOrders', () => {
    const ix = createPlaceOrdersInstruction(tradingAccounts, [4, 5, 300]);
    assertMatchesIdl('PlaceOrders', ix.keys, ix.data);
    assert.deepEqual(
      ix.keys.slice(8).map((key) => key.pubkey.toBase58()),
      [
        getAssociatedTokenAddressSync(baseMint, owner),
        getAssociatedTokenAddressSync(quoteMint, owner),
        getAssociatedTokenAddressSync(baseMint, trader, true),
        getAssociatedTokenAddressSync(quoteMint, trader, true),
        getVaultAddress(market, baseMint),
        getVaultAddress(market, quoteMint),
        TOKEN_PROGRAM_ID,
        TOKEN_PROGRAM_ID,
        getGlobalAddress(baseMint),
        getGlobalVaultAddress(baseMint),
        getGlobalAddress(quoteMint),
        getGlobalVaultAddress(quoteMint),
      ].map((key) => key.toBase58()),
    );
    assert.deepEqual([...ix.data], [1, 4, 0, 5, 0, 44, 1]);

    const indices = (count: number): number[] =>
      Array.from({ length: count }, (_, i) => i);
    createPlaceOrdersInstruction(tradingAccounts, indices(121));
    assert.equal(MAX_ORDERS_PER_PLACE, 121);
    assert.throws(() =>
      createPlaceOrdersInstruction(tradingAccounts, indices(122)),
    );
    assert.throws(() => createPlaceOrdersInstruction(tradingAccounts, []));
  });

  it('ClosePosition and CancelOrders', () => {
    const price = { mantissa: 7, exponent: 2 };
    const close = createClosePositionInstruction(tradingAccounts, price, [9]);
    assertMatchesIdl('ClosePosition', close.keys, close.data);
    assert.deepEqual([...close.data], [2, 7, 0, 0, 0, 2, 9, 0, 0, 0]);
    const unsorted = createClosePositionInstruction(
      tradingAccounts,
      price,
      [1040, 240, 560, 240],
    );
    assert.deepEqual(
      [0, 1, 2].map((i) => unsorted.data.readUInt32LE(6 + i * 4)),
      [240, 560, 1040],
    );
    assert.equal(unsorted.data.length, 6 + 3 * 4);

    // The program takes the indices strictly increasing, whatever order
    // the caller found them in.
    const cancel = createCancelOrdersInstruction(
      { owner, position, market },
      price,
      [70_000, 9, 70_000],
    );
    assertMatchesIdl('CancelOrders', cancel.keys, cancel.data);
    assert.deepEqual(
      [...cancel.data],
      [3, 7, 0, 0, 0, 2, 9, 0, 0, 0, 112, 17, 1, 0],
    );
  });

  it('Position deserializes', () => {
    const ladder = encodeLadder(BANDS);
    const data = Buffer.alloc(POSITION_HEADER_SIZE + ladder.length + 2);
    data.write('mfxposn0', 0);
    owner.toBuffer().copy(data, 8);
    market.toBuffer().copy(data, 40);
    data.writeUInt32LE(createdAt, 72);
    data.writeBigUInt64LE(11n, 80);
    data.writeBigUInt64LE(2n ** 63n, 88);
    data.writeUInt32LE(123_456, 96);
    data.writeInt8(-3, 100);
    data.writeUInt16LE(15, 128);
    data.writeUInt16LE(ladder.length, 132);
    ladder.copy(data, POSITION_HEADER_SIZE);
    // Orders 0, 1 and 9 are placed.
    data[POSITION_HEADER_SIZE + ladder.length] = 0b11;
    data[POSITION_HEADER_SIZE + ladder.length + 1] = 0b10;

    const parsed = Position.loadFromBuffer({ address: position, buffer: data });
    const state = parsed.getData();
    assert.ok(state.owner.equals(owner));
    assert.ok(state.market.equals(market));
    assert.equal(state.createdAt, createdAt);
    assert.deepEqual(state.createdWith, {
      baseAtoms: 11n,
      quoteAtoms: 2n ** 63n,
      price: { mantissa: 123_456, exponent: -3 },
    });
    assert.deepEqual(state.bands, BANDS);
    assert.deepEqual(
      parsed.unplacedOrderIndices(),
      [2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14],
    );
    assert.isFalse(parsed.isClosed());
    assert.isFalse(parsed.isClosing());
    assert.ok(parsed.trader().equals(trader));

    assert.throws(() =>
      Position.loadFromBuffer({
        address: position,
        buffer: data.subarray(0, data.length - 1),
      }),
    );
    data.write('mfxposn4', 0);
    assert.throws(() =>
      Position.loadFromBuffer({ address: position, buffer: data }),
    );
  });

  it('Addresses are program derived', () => {
    assert.isFalse(PublicKey.isOnCurve(position.toBuffer()));
    assert.isFalse(PublicKey.isOnCurve(trader.toBuffer()));
  });
});
