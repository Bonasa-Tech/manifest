import Manifest.Results

/-! # Established properties

Each property combines the complete applicable cases.
Every component retains its own quantified inputs,
conditions and execution outcome in the
[supporting catalog][catalog].

[catalog]: Results.lean
-/

namespace Manifest

/--
Insertion and removal preserve the represented order book
under their execution and storage conditions. Admission
establishes the bid bounds, including global bids: the
price-times-quantity product is below 2^128 and the rounded
quote amount is below 2^64. Cancellation can calculate the
quote amount of an admitted bid. These bid bounds do not
impose a full-notional bound on every global ask.

[Detailed statements][catalog].
-/
def Properties.orderBook : Prop :=
  -- Insertion preserves the represented book.
  Claims.Representation.insert ∧
  -- Removal preserves the represented book.
  Claims.Representation.remove ∧
  -- Bid admission establishes the integer bounds.
  Claims.Market.bidAdmission ∧
  -- The admission bounds include global bids.
  Claims.Market.globalBidAdmission ∧
  -- Cancellation can quote an admitted bid.
  Claims.Cancellation.quoteAmount

/--
The covered deposit, withdrawal, global funding and batch
settlement operations preserve their stated account and
balance relations under the corresponding authorization,
funding and execution conditions. Refund accounting returns
the specified refund once. The recovery results construct
the covered withdrawal and executions of cancellation
followed by withdrawal; external responses retain their
explicit conditions.

[Detailed statements][catalog].
-/
def Properties.custodyAndRecovery : Prop :=
  -- Local deposits satisfy their account contract.
  Claims.Local.deposit ∧
  -- Local withdrawals satisfy their account contract.
  Claims.Local.withdraw ∧
  -- Global funding satisfies its backing contract.
  Claims.Global.funding ∧
  -- The covered global withdrawal can complete.
  Claims.Global.withdraw ∧
  -- Batch settlement preserves its accounting.
  Claims.Settlement.batch ∧
  -- The specified refund is returned once.
  Claims.Refunds.once ∧
  -- Cancellation and withdrawal provide recovery.
  Claims.Recovery.sourceSequence

/--
Cancellation through a supplied order hint respects the
stored trader identity and order sequence under the stated
lookup and execution conditions. A valid hint selects the
authorized operation. The cases for the wrong trader or
sequence follow the rejection behavior stated in their
respective contracts.

[Detailed statements][catalog].
-/
def Properties.cancellationAuthorization : Prop :=
  -- A valid hint selects the authorized operation.
  Claims.Authorization.validHint ∧
  -- The wrong trader follows the rejection path.
  Claims.Authorization.wrongTrader ∧
  -- The wrong sequence follows the rejection path.
  Claims.Authorization.wrongSequence

/--
The covered finite matching executions preserve the order
and account identities described by the matching contract
and obey the stated order policy gates. The initial
represented market, actual execution observations, funding
and policy conditions remain those of the individual
statements. The finite histories describe program execution,
not runtime storage.

[Detailed statements][catalog].
-/
def Properties.matching : Prop :=
  -- Matching preserves the stated identities.
  Claims.Matching.identity ∧
  -- Matching obeys the stated order policy gates.
  Claims.Matching.orderPolicies

/--
Reverse placement, fresh sizing, coalescing and ask sizing
satisfy their funded quantity and integer range conditions.
Capped sizing bounds the complete stored quantity and
reservation and charges only the funded addition. The fresh
order and coalescing histories cover upstream corrections
included in the assessed code. They start from a
represented, funded market supplied as a premise; they do
not construct that market through initialization and
deposits.

[Detailed statements][catalog].
-/
def Properties.reverseOrders : Prop :=
  -- Reverse placement satisfies its full contract.
  Claims.Reverse.placement ∧
  -- Fresh bid sizing respects the funding cap.
  Claims.Reverse.freshSizing ∧
  -- Coalescing caps the complete stored quantity.
  Claims.Reverse.coalescing ∧
  -- Ask sizing respects its quantity bound.
  Claims.Reverse.askSizing ∧
  -- The fixed fresh order history can complete.
  Claims.Regressions.freshReverse ∧
  -- The fixed coalescing history can complete.
  Claims.Regressions.reverseCoalescing

/--
The complete quote estimator satisfies its local and global
contracts and agrees with the covered matching histories
under the stated book, slot, funding and external response
conditions. Quote-input sizing respects the input budget.
Quote-output sizing retains the liquidity exhaustion
alternative. Reaching or exceeding the remaining target
returns the selected base amount within the explicit
accumulator bounds: one base atom at price 1.5 can charge
two quote atoms for a target of one. The dust history covers
a fixed upstream regression from a represented, funded
initial market.

[Detailed statements][catalog].
-/
def Properties.quotation : Prop :=
  -- The local estimator satisfies its contract.
  Claims.Quotation.localBook ∧
  -- The global estimator satisfies its contract.
  Claims.Quotation.globalBook ∧
  -- Local quotation agrees with matching.
  Claims.Quotation.localMatching ∧
  -- Global quotation agrees with matching.
  Claims.Quotation.globalMatching ∧
  -- Quote-input sizing respects the input budget.
  Claims.Quotation.inputBudget ∧
  -- Quote-output sizing records liquidity limits.
  Claims.Quotation.outputTarget ∧
  -- A reached target stops further subtraction.
  Claims.Quotation.reachedTarget ∧
  -- The rounding example reaches its quote target.
  Claims.Quotation.roundingCase ∧
  -- The fixed dust history can complete.
  Claims.Regressions.dustQuotation

/--
The complete process_swap_core call succeeds for the covered
local and global requests under its stated initial
conditions. Request sizing and seat preparation establish
the entry conditions and preserve the validated mint header.
The conditions include crossing liquidity, funding, a
positive computed output, integer bounds, supported reverse
prices, owner separation, valid seat and storage resources,
fees, request limits and eligible funded global accounts.
Clock, diagnostic and event observations and successful
external calls retain their explicit conditions and
requirements for preserving market data. The result gives
the constructed transfer requests, restored seat and
represented final market; recipient token balances depend on
the invoked token program.

[Detailed statements][catalog].
-/
def Properties.tradingProgress : Prop :=
  -- Direct requests select the specified base amount.
  Claims.Requests.directAmount ∧
  -- Direct selection establishes the entry state.
  Claims.Requests.directPreparation ∧
  -- Local quotation establishes the entry state.
  Claims.Requests.localQuotation ∧
  -- Global quotation establishes the entry state.
  Claims.Requests.globalQuotation ∧
  -- Transfer requests follow the matching amounts.
  Claims.Requests.transferAmounts ∧
  -- Existing-seat preparation preserves the header.
  Claims.Preparation.existingSeat ∧
  -- Temporary-seat preparation preserves the header.
  Claims.Preparation.temporarySeat ∧
  -- The covered local swap succeeds.
  Claims.Trading.localProgress ∧
  -- The covered global swap succeeds.
  Claims.Trading.globalProgress

/--
Every returned swap error is classified by the phase and
operation that produced it. Under the stated initial local
or global conditions, the restricted classifications retain
the specified request checks, fee-mint operations and
external token transfers as possible error sources. Numeric
codes alone do not determine the origin: an external call
may return an internal arithmetic code. A classification of
returned errors does not by itself establish successful
termination.

[Detailed statements][catalog].
-/
def Properties.errorOrigins : Prop :=
  -- Returned errors have the stated phase origin.
  Claims.Errors.origin ∧
  -- Local conditions exclude the specified errors.
  Claims.Errors.localExclusions ∧
  -- Global conditions exclude the specified errors.
  Claims.Errors.globalExclusions

end Manifest
