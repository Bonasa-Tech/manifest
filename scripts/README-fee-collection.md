# Fee collection

`scripts/collect-wrapper-fees.ts` is the fee collector's entry point. It covers
four distinct jobs, all signed by the authorized collector
(`B6dmr2UAn2wgjdm3T4N1Vjd8oPYRRTguByW7AEngkeL6`):

| Job                    | Flag                          | What it recovers                                                           |
| ---------------------- | ----------------------------- | -------------------------------------------------------------------------- |
| Wrapper fee collection | `--all-public` / `--wrapper=` | Fees accrued on wrapper state accounts                                     |
| Wrapper compaction     | `--defrag`                    | Rent freed by packing a wrapper account                                    |
| Core market sweep      | `--markets`                   | Advanced-order fees accrued on market accounts, plus freed blocks: interior holes are relocated into the tail and truncated by default (`--sweep-only` restores the zero-relocation sweep); seats are never reclaimed |
| Expired order cleaning | `--global-clean`              | One gas deposit (5,000 lamports) per expired order                         |

Everything is read-only without `--execute`. Every transaction is simulated
before submission, and transactions are batched as v1 (4,096-byte, 64-address)
messages.

```
yarn collect:wrapper-fees --help
yarn test:collect-wrapper-fees      # wrapper batching/CU unit tests
yarn test:collector-core            # core sweep + clean unit tests
```

## What each job is actually worth

Measured on mainnet, 2026-10-22. These numbers drive the defaults, so they are
worth knowing before choosing flags.

**Accrued fees: ~0.7 SOL/day program-wide.** Sampled four times over 1.5 hours
from a freshly zeroed baseline: 0.029, 0.030, 0.031 SOL/hour. This accrues
whether or not anyone sweeps, so **running more often does not earn more** — it
only shortens the lag between accrual and collection.

**Tail rent: scales with frequency, but mostly comes from traders.** Truncating
a market's free tail returns rent, and running hourly harvests more than
running daily. However, of 80 markets truncated in one sweep, **69 regrew
within two hours and traders re-paid 87% of the rent taken**: `batch_update`
replenishes the free reserve at one block per placement batch, funded by
whoever is placing the order. On an active market this is closer to a transfer
from traders than to recovered waste. It is unambiguously good on abandoned
markets, where the space never regrows.

That asymmetry is why `--markets` collects fees by default and tail tightening
is a separate opt-in via `--tail-tighten`.

**Expired order cleaning: tiny but free.** Each clean pays 5,000 lamports and a
transaction costs 5,000 in signature fees, so a single clean nets nothing and
`--global-clean` is only permitted alongside `--markets`, where the signature is
already paid for. A typical pass finds ~180 cleanable orders, worth ~0.0009 SOL.

## Flags

### Target selection

- `--wrapper=ADDRESS` — exactly one wrapper. Use this before any public sweep.
- `--all-public` — every initialized public wrapper with collectible fees.
- `--markets` — core market sweep. Can run alone (no wrapper target needed).
  Relocates by default: live blocks above the `keep_count + 2` floor are moved
  down into interior holes (with an exact per-market budget, so no node moves
  unless rent comes back for it) and the gathered space truncates with the
  tail. Relocation moves resting-order indices that third-party clients may
  hold as hints; the 2026-10-26 retest passed every known client. Seats are
  never reclaimed: the deployed wrapper cannot yet self-heal a reclaimed seat.
- `--sweep-only` — with `--markets`, relocate nothing: collect fees and
  truncate the existing free tail only. This is the mode that cannot
  invalidate a client's cached index.
- `--global-clean` — also clean expired orders. **Requires `--markets`**; a
  clean-only run barely covers its own signature.

One of `--wrapper`, `--all-public`, or `--markets` is required.

### Scope and filtering

- `--defrag` — prepend a wrapper Defrag to each Collect in the same
  transaction, so freed rent is swept with the fees. Requires the wrapper
  program at v3.0.25 or later.
- `--close-wrappers` — with `--defrag`, simulate closing each selected wrapper
  and collect its full balance if the close succeeds. Each close is sent
  individually. Other wrappers continue through defrag and collection.
  Requires a deployed wrapper program with Close support. Run without
  `--execute` to preview eligibility.
- `--tail-tighten` — include markets whose free tail can be truncated, not just
  those holding fees. Implies a minimum shrink of 1 block; see `--min-shrink`.
  Safe to run hourly — a sweep relocates nothing — but read the note above
  about who funds the regrowth.
- `--min-shrink=N` (env `MIN_SHRINK_BLOCKS`) — with `--tail-tighten`, require
  the sweep to truncate at least N blocks. Higher values target fewer, more
  worthwhile markets. `--min-shrink=3` typically selects ~90 markets.
- `--max-markets=N` (env `MAX_MARKETS`) — process at most N markets, highest
  recovery first. Useful for a paced first run.
- `--filled-since-defrag` — with `--markets --loop=SECONDS`, sweep markets
  observed on the live fill feed since their last confirmed sweep, plus any
  market whose accrued fees already clear the recovery floor. The fee
  admission is not optional within this mode: advanced-order fees are paid
  when orders are placed, which emits no fill, so a fills-only filter would
  never sweep the markets where fees accumulate. This flag is an explicit
  opt-in; wrapper collection and global cleaning remain unfiltered.

### Batching and pacing

- `--max-wrappers-per-tx=N` (env `MAX_WRAPPERS_PER_TX`) — safety cap below the
  v1 maximum of 61 wrappers (32 with `--defrag`, where the 64-instruction limit
  binds first).
- `--delay-ms=N` (env `COLLECT_DELAY_MS`) — delay between transactions,
  default 1,000ms.
- `--loop=SECONDS` — run passes continuously on the existing fixed-rate
  start-to-start interval. Passes never overlap.

Core-side batching is automatic and measured, not estimated: **19 market sweeps
per transaction** (the 64-address limit binds at three addresses per market) and
up to 24 cleans. Candidate batches are serialized to check the real wire size
before being accepted.

Wrapper batching with `--defrag` is bound by the 1.3M compute budget, not by
size or addresses, because per-wrapper defrag cost spans three orders of
magnitude. Each wrapper goes into the earliest transaction that still has room,
so a large wrapper takes a transaction of its own without stranding the small
ones ordered in front of it.

Because that backfills low-value wrappers into earlier transactions, a batch
that fails simulation is **halved and retried** rather than ending the run. A
lone wrapper that still cannot simulate is reported and left for a later pass.
Five wrappers failing alone in a row is treated as a systemic cause and does
stop. Send and confirmation failures still stop the run — those are about the
network, not the batch's contents — but only after a transient-failure budget
is spent: every RPC call (including blockhash fetches and confirmations)
retries dropped connections, DNS flaps, and HTTP 429/5xx up to 5 times with
doubling backoff (~15s of outage) before the failure is treated as real.
Retrying `sendTransaction` is safe because the resend is byte-identical, so it
carries the same signature and executes at most once.

### Execution

- `--execute` — submit. Without it the command is read-only.
- `--help` — usage.

### Filled-since-defrag loop

`--filled-since-defrag` runs the fill watcher inside this collector process.
It owns one reconnecting WebSocket and keeps an in-memory set of markets with
pending fills. A market leaves the set only after its sweep transaction is
confirmed; if another fill arrives while that transaction is in flight, it
stays pending for the next pass.

There are no fill slots, fill-state files, shared state directories, or second
watcher process. Because the feed is live-only, restarting the collector starts
with an empty set and fills broadcast while it is down are not recovered.
Brief WebSocket gaps have the same tradeoff and are accepted. Before each pass,
the loop waits until its one socket is connected again.

The flag requires both `--markets` and `--loop=SECONDS`; it is not available as
a one-shot mode. Without the flag, `--loop` retains the ordinary unfiltered
market behavior.

### Environment

- `RPC_URL` — required.
- `KEYPAIR_PATH` — authorized collector keypair; required with `--execute`.
  Defaults to `~/.config/solana/id.json`.
- `FILL_FEED_URL` — optional fill-feed override for
  `--filled-since-defrag`; defaults to `wss://mfx-feed-mainnet-bonasa.fly.dev`.

## Recipes

```bash
# What is there to collect right now? (read-only)
yarn collect:wrapper-fees --markets --global-clean

# Hourly: fees + expired orders + tail tightening on worthwhile markets
yarn collect:wrapper-fees --markets --global-clean --tail-tighten --min-shrink=3 --execute

# Daily: fees only, every market, no tail disturbance
yarn collect:wrapper-fees --markets --global-clean --execute

# Wrapper side, unchanged
yarn collect:wrapper-fees --defrag --all-public --execute

# Production loop, with core market sweeps gated by fills
yarn collect:wrapper-fees --all-public --defrag --markets --global-clean \
  --clean-unbacked --execute --loop=1200 --filled-since-defrag

# First run on a new deployment: pace it
yarn collect:wrapper-fees --markets --max-markets=50 --execute
```

## Safety properties

**Market sweeps relocate nothing.** Both defrag budgets are zero, which was
verified on mainnet to leave every resting-order and claimed-seat index
byte-identical across 4,148 markets. Clients holding cached indexes are
unaffected.

**Relocation is deliberately not exposed.** Compacting a market by moving live
orders broke two third-party integrators on 2026-10-22 — one stopped quoting
within the same 2,000-slot bucket, another panicked at 737 failures per 1,000
transactions reading a stale block offset. A single relocated order was enough.
That work needs integrator coordination and advance notice, not a flag.

**Markets that would cost money are never selected.** The processor tops a
market up to two free blocks _before_ compacting
(`free_blocks_short_of_n(2)` → `batch_expand_market`), funded by the collector.
On a market with no reclaimable tail that is a pure loss of ~406,400 lamports.
73 such markets cost 0.0385 SOL across three sweeps before this was caught, so
any market with negative net recovery is now excluded.

**Clean failures do not abort a run.** An expired order can be cancelled by
anyone between the read and the send, which invalidates its index. A clean
batch that fails simulation is skipped with a warning; a _sweep_ batch that
fails stops the run, because that indicates a real problem.

**Interrupts are honoured between transactions.** Ctrl-C stops before the next
transaction; a second Ctrl-C exits immediately.

## Why a sweep sometimes leaves exactly 2 free blocks

Defrag sizes an account to `frontier.max(keep_count + 2)` — never fewer than
two spare nodes, which the paths that allocate twice depend on.

- A market with **interior holes** keeps them: `frontier` dominates the floor,
  so only the tail above the highest live block is truncated. This is why
  sweeping a large, churned market is nearly pure fee collection — markets
  holding 78–280 free blocks lose none of them.
- A **densely packed** market with a free tail hits the floor and lands on
  exactly 2 free blocks. A market with 5 free blocks at the tail gives back 3.

Only relocation could gather interior holes, which is exactly the operation
that is not exposed here.
