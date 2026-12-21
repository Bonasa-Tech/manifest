// Database query constants

// ========== INSERT QUERIES ==========

export const INSERT_FILL_COMPLETE = `
  INSERT INTO fills_complete (
    slot, market, signature, taker, maker,
    taker_sequence_number, maker_sequence_number, fill_data
  )
  VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
  ON CONFLICT (signature, market, taker_sequence_number, maker_sequence_number)
  DO NOTHING
`;

export const INSERT_STATE_CHECKPOINT =
  'INSERT INTO state_checkpoints (last_fill_slot) VALUES ($1) RETURNING id';

export const INSERT_MARKET_CHECKPOINT =
  'INSERT INTO market_checkpoints (checkpoint_id, market, base_volume_checkpoints, quote_volume_checkpoints, checkpoint_timestamps, last_price) VALUES ($1, $2, $3, $4, $5, $6)';

export const INSERT_TRADER_STATS =
  'INSERT INTO trader_stats (checkpoint_id, trader, num_taker_trades, num_maker_trades, taker_notional_volume, maker_notional_volume) VALUES ($1, $2, $3, $4, $5, $6)';

// ON CONFLICT is a backstop: saveTraderData writes from a snapshot so a
// (checkpoint_id, trader, mint) row should never be inserted twice, but a
// duplicate must not roll back the whole trader checkpoint if it ever is.
export const INSERT_TRADER_POSITION = `
  INSERT INTO trader_positions (checkpoint_id, trader, mint, position, acquisition_value)
  VALUES ($1, $2, $3, $4, $5)
  ON CONFLICT (checkpoint_id, trader, mint) DO NOTHING
`;

// ========== SELECT QUERIES ==========

export const SELECT_ALT_MARKETS =
  'SELECT alt, market FROM alt_markets ORDER BY market, alt LIMIT 5000';

// Select the most recent checkpoint that actually has market data
// This handles cases where a checkpoint was created but market data save failed/was interrupted
export const SELECT_RECENT_CHECKPOINT = `
  SELECT sc.id, sc.last_fill_slot
  FROM state_checkpoints sc
  WHERE EXISTS (SELECT 1 FROM market_checkpoints mc WHERE mc.checkpoint_id = sc.id)
  ORDER BY sc.created_at DESC
  LIMIT 1
`;

export const SELECT_MARKET_CHECKPOINTS =
  'SELECT market, base_volume_checkpoints, quote_volume_checkpoints, checkpoint_timestamps, last_price FROM market_checkpoints WHERE checkpoint_id = $1';

// Select the freshest checkpoint data for each market across ALL checkpoints
// Uses DISTINCT ON to get only the row with the highest checkpoint_id per market
export const SELECT_FRESHEST_MARKET_CHECKPOINTS = `
  SELECT DISTINCT ON (market)
    market,
    base_volume_checkpoints,
    quote_volume_checkpoints,
    checkpoint_timestamps,
    last_price,
    checkpoint_id
  FROM market_checkpoints
  ORDER BY market, checkpoint_id DESC
`;

export const SELECT_FILLS_COMPLETE_COUNT_BASE =
  'SELECT COUNT(*) as total FROM fills_complete';

export const SELECT_FILLS_COMPLETE_DATA_BASE =
  'SELECT fill_data FROM fills_complete';

// Select the first (oldest) fill for a market to determine market creation time
// Uses existing (market, timestamp DESC) index - B-tree allows efficient seek to range end
export const SELECT_FIRST_FILL_FOR_MARKET = `
  SELECT fill_data FROM fills_complete
  WHERE market = $1
  ORDER BY timestamp ASC
  LIMIT 1
`;

// ========== DELETE QUERIES ==========

export const DELETE_OLD_CHECKPOINTS =
  'DELETE FROM state_checkpoints WHERE id != $1';

export const DELETE_OLD_MARKET_VOLUMES =
  'DELETE FROM market_volumes WHERE checkpoint_id != $1';

// ========== TRANSACTION QUERIES ==========

export const BEGIN_TRANSACTION = 'BEGIN';
export const COMMIT_TRANSACTION = 'COMMIT';
export const ROLLBACK_TRANSACTION = 'ROLLBACK';

// ========== CREATE TABLE QUERIES ==========

export const CREATE_STATE_CHECKPOINTS_TABLE = `
  CREATE TABLE IF NOT EXISTS state_checkpoints (
    id SERIAL PRIMARY KEY,
    created_at TIMESTAMP WITH TIME ZONE DEFAULT CURRENT_TIMESTAMP,
    last_fill_slot BIGINT NOT NULL
  )
`;

// Deprecated: volume since last checkpoint is now handled by market_checkpoints table
export const CREATE_MARKET_VOLUMES_TABLE = `
  CREATE TABLE IF NOT EXISTS market_volumes (
    checkpoint_id INTEGER REFERENCES state_checkpoints(id) ON DELETE CASCADE,
    market TEXT NOT NULL,
    base_volume_since_last_checkpoint NUMERIC,
    quote_volume_since_last_checkpoint NUMERIC,
    PRIMARY KEY (checkpoint_id, market)
  )
`;

export const CREATE_MARKET_CHECKPOINTS_TABLE = `
  CREATE TABLE IF NOT EXISTS market_checkpoints (
    checkpoint_id INTEGER REFERENCES state_checkpoints(id) ON DELETE CASCADE,
    market TEXT NOT NULL,
    base_volume_checkpoints JSONB NOT NULL,
    quote_volume_checkpoints JSONB NOT NULL,
    checkpoint_timestamps JSONB NOT NULL,
    last_price NUMERIC,
    PRIMARY KEY (checkpoint_id, market)
  )
`;

export const CREATE_TRADER_STATS_TABLE = `
  CREATE TABLE IF NOT EXISTS trader_stats (
    checkpoint_id INTEGER REFERENCES state_checkpoints(id) ON DELETE CASCADE,
    trader TEXT NOT NULL,
    num_taker_trades INTEGER DEFAULT 0,
    num_maker_trades INTEGER DEFAULT 0,
    taker_notional_volume NUMERIC DEFAULT 0,
    maker_notional_volume NUMERIC DEFAULT 0,
    PRIMARY KEY (checkpoint_id, trader)
  )
`;

// TODO: Remove. No longer used.
export const CREATE_FILL_LOG_RESULTS_TABLE = `
  CREATE TABLE IF NOT EXISTS fill_log_results (
    checkpoint_id INTEGER REFERENCES state_checkpoints(id) ON DELETE CASCADE,
    market TEXT NOT NULL,
    fill_data JSONB NOT NULL,
    PRIMARY KEY (checkpoint_id, market)
  )
`;

export const CREATE_TRADER_POSITIONS_TABLE = `
  CREATE TABLE IF NOT EXISTS trader_positions (
    checkpoint_id INTEGER REFERENCES state_checkpoints(id) ON DELETE CASCADE,
    trader TEXT NOT NULL,
    mint TEXT NOT NULL,
    position NUMERIC NOT NULL,
    acquisition_value NUMERIC NOT NULL,
    PRIMARY KEY (checkpoint_id, trader, mint)
  )
`;

export const CREATE_FILLS_COMPLETE_TABLE = `
  CREATE TABLE IF NOT EXISTS fills_complete (
    id BIGSERIAL PRIMARY KEY,
    slot BIGINT NOT NULL,
    market TEXT NOT NULL,
    signature TEXT NOT NULL,
    taker TEXT NOT NULL,
    maker TEXT NOT NULL,
    taker_sequence_number BIGINT NOT NULL,
    maker_sequence_number BIGINT NOT NULL,
    fill_data JSONB NOT NULL,
    timestamp TIMESTAMP WITH TIME ZONE DEFAULT CURRENT_TIMESTAMP,

    -- Deduplication key. Market must be part of it: sequence numbers are
    -- per-market, so one transaction routing through two markets can emit two
    -- fills with identical (taker_sequence_number, maker_sequence_number), and
    -- a key without market silently dropped the second leg (ON CONFLICT DO
    -- NOTHING). The constraint name doubles as the backing index name, which
    -- MIGRATE_FILLS_COMPLETE_UNIQUE_ADD_MARKET relies on for idempotence.
    CONSTRAINT unique_complete_fill_market UNIQUE (signature, market, taker_sequence_number, maker_sequence_number)
  )
`;

export const CREATE_FILLS_COMPLETE_INDEXES = `
  CREATE INDEX IF NOT EXISTS idx_fills_complete_market_timestamp ON fills_complete (market, timestamp DESC);
  CREATE INDEX IF NOT EXISTS idx_fills_complete_slot ON fills_complete (slot);
  CREATE INDEX IF NOT EXISTS idx_fills_complete_signature ON fills_complete (signature);
  CREATE INDEX IF NOT EXISTS idx_fills_complete_taker ON fills_complete (taker);
  CREATE INDEX IF NOT EXISTS idx_fills_complete_maker ON fills_complete (maker);
  -- Composite indexes that back getCompleteFills' "WHERE <filter> = $1 ORDER BY <col> DESC
  -- LIMIT/OFFSET": the leading column matches the filter and the next column matches the
  -- sort, so the planner range-scans the index and stops at LIMIT+OFFSET with no sort.
  -- getCompleteFillsFromDatabase picks the ORDER BY column to match these: maker/taker
  -- queries sort by slot (these lead with slot); market queries sort by timestamp and use
  -- idx_fills_complete_market_timestamp above.
  -- These already exist in the mainnet DB; definitions mirror what is live there. IF NOT
  -- EXISTS makes them no-ops in prod (matched by name) and only builds them on a fresh DB,
  -- where fills_complete is small so the plain (non-CONCURRENTLY) build is instant.
  CREATE INDEX IF NOT EXISTS idx_fills_complete_maker_slot ON fills_complete (maker, slot DESC, timestamp DESC);
  CREATE INDEX IF NOT EXISTS idx_fills_complete_taker_slot ON fills_complete (taker, slot DESC, timestamp DESC);
  CREATE INDEX IF NOT EXISTS idx_fills_complete_market_slot ON fills_complete (market, slot DESC);
`;

export const CREATE_ALT_MARKETS_TABLE = `
  CREATE TABLE IF NOT EXISTS alt_markets (
    alt TEXT NOT NULL,
    market TEXT NOT NULL,
    PRIMARY KEY (alt, market)
  )
`;

// ========== ALTER TABLE QUERIES ==========

export const ALTER_MARKET_CHECKPOINTS_ADD_TIMESTAMPS = `
  ALTER TABLE market_checkpoints
  ADD COLUMN IF NOT EXISTS checkpoint_timestamps JSONB;
`;

// ONE-OFF MIGRATION (together with MIGRATE_FILLS_COMPLETE_DROP_OLD_UNIQUE and
// dropOldFillsCompleteUnique in manifestStatsServer.ts): both statements are
// no-ops once the production database is migrated - confirmed when
// \d fills_complete shows unique_complete_fill_market and no
// unique_complete_fill - and all three can be deleted then. Kept until no
// pre-migration database might still boot this code.
//
// Replaces the old (signature, taker_sequence_number, maker_sequence_number)
// dedup key with one that includes market - see the comment on
// CREATE_FILLS_COMPLETE_TABLE. Two steps, run in this order by initDatabase:
// build the new unique index first so there is no window where the table has
// no dedup key, then drop the old market-less constraint. While the old
// constraint exists it keeps rejecting the second leg of a multi-market
// transaction; once INSERT_FILL_COMPLETE's ON CONFLICT target names the new
// column set, that rejection surfaces as a unique-violation error (caught and
// alerted per fill) instead of a silent no-op, so a failed or deferred drop
// degrades loudly, not silently.
//
// On the production database the index MUST be pre-built by hand with zero
// write blocking before deploying this code (a plain CREATE INDEX at startup
// would hold a SHARE lock that blocks the still-running old instance's
// inserts for the whole build):
//
//   CREATE UNIQUE INDEX CONCURRENTLY IF NOT EXISTS unique_complete_fill_market
//     ON fills_complete (signature, market, taker_sequence_number, maker_sequence_number);
//
// then confirm indisvalid is true in pg_index before deploying (a failed
// CONCURRENTLY build leaves an INVALID index behind; DROP INDEX CONCURRENTLY
// and retry, because ON CONFLICT cannot use an invalid index as its arbiter
// and IF NOT EXISTS here would skip rebuilding it). With the index in place
// this statement is an instant catalog lookup. On a fresh database the
// CREATE TABLE constraint already owns this index name, so it is a no-op
// there too; the build only actually runs on an existing database that was
// deployed without the manual step, where fills_complete is assumed small.
export const MIGRATE_FILLS_COMPLETE_ADD_MARKET_INDEX = `
  CREATE UNIQUE INDEX IF NOT EXISTS unique_complete_fill_market
    ON fills_complete (signature, market, taker_sequence_number, maker_sequence_number);
`;

// The drop is metadata-only but needs an ACCESS EXCLUSIVE lock, and while the
// ALTER waits for in-flight statements on fills_complete, every new query on
// the table queues behind it - the classic ALTER TABLE pile-up. The old
// instance is still serving during a deploy's startup, so cap the wait: if
// the lock isn't granted within lock_timeout, the ALTER cancels and nothing
// stays queued. Both statements travel in one simple-query message, so they
// share one implicit transaction: SET LOCAL is valid there and expires with
// it, on commit or rollback, leaving the pooled connection's lock_timeout at
// its default either way. initDatabase retries a few times
// and continues startup on failure rather than crash-looping the deploy; the
// migration is idempotent, so a later restart finishes it. Do NOT drop the
// old unique_complete_fill constraint by hand while the pre-migration server
// is still running: its INSERT's ON CONFLICT target stops matching any index
// the moment the constraint is gone and every live fill insert errors until
// the new code is deployed.
export const MIGRATE_FILLS_COMPLETE_DROP_OLD_UNIQUE = `
  SET LOCAL lock_timeout = '2s';
  ALTER TABLE fills_complete DROP CONSTRAINT IF EXISTS unique_complete_fill;
`;
