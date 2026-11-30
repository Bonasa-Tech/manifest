import Manifest.Properties

/-! # Manifest correctness results

The [report](../report.md) presents 28 individual results.
Eight thematic conjunctions summarize their complete
statements under the stated conditions.

[Properties][properties] organizes these sections:

1. Order-book integrity and admission.
2. Custody, settlement and recovery.
3. Cancellation authorization.
4. Matching policies.
5. Funded reverse orders.
6. Quotation and rounding.
7. Trading progress and mint identity.
8. Error classification.

The [supporting catalog][catalog] contains the complete
cases, operation signatures and mathematical
definitions used by these properties. Each conjunction
retains every condition and outcome of its components.
The implementation proofs are checked separately.

## Quotation and rounding

The assessed quotation code stops when a full fill meets
or exceeds the remaining quote target. This matters for
an exact quote-output request: one base atom at price 1.5
can produce two quote atoms for a target of one atom.
Subtracting that charge from the remaining target would
return an arithmetic error. The stopping condition returns
the required base amount once the target has been reached.

The quotation results cover the complete estimator under
their stated book, quantity and external-response
conditions. Their comparison with matching retains the
actual rounding direction. Quote-input sizing respects the
available input budget. Quote-output sizing retains the
alternative that the available liquidity is exhausted.
The request checks of the swap processor remain in force.

The reverse-order and dust histories cover upstream
corrections included in the assessed code. Capped reverse
sizing keeps the complete stored quantity and reservation
within the integer ranges and charges only the funded
addition. The histories derive the later admissions and
fills from a represented, funded initial market. That
initial market is a premise of those history theorems.

## Market conditions and execution results

The bid invariant includes global bids. It bounds the
price-times-quantity product below 2^128 and the rounded
quote reservation below 2^64. Admission establishes these
bounds, and the covered updates preserve them. Global bids
retain zero local reservation. These bid bounds do not
impose a full-notional bound on every global ask.
Cancellation can calculate the quote amount of a stored
bid under this invariant.

The trading results describe successful execution of the
complete swap processor. They relate the selected base
amount and transfer amounts to the initial order book,
preserve the represented market and restore the trader
seat. The positive-output claim concerns the constructed
output transfer request. Its recipient balance effect
depends on the invoked token program.

The conditions include sufficient crossing liquidity,
funding for the selected amount, a positive computed
output, integer bounds for aggregate balances and totals,
supported reverse prices and the stated owner separation.
They also include the required free blocks or successful
growth, a valid saved seat lookup, the fee and request-limit
conditions, eligible global accounts and grouped global
funding. The preparation and amount-selection propositions
construct the entry conditions from the initial state.

The validated token header is preserved through seat
preparation, growth, matching and settlement. Mint identity,
decimals and vault parameters used at settlement follow
from that preserved header.

Error-origin propositions identify the actual phase and
operation that returned an error. Under the stated initial
conditions, the restricted classifications leave the
specified request checks, fee-mint operations and external
token transfers as possible error sources. A numeric code
alone does not identify its origin: an external call can
return the same code as an internal arithmetic operation.

## Reading the statements

Base and quote quantities are integer token atoms. Their
scales depend on the token decimals. Prices use the exact
integer observation and scale defined beside the price
formulas. Products, floor division and ceiling division in
the mathematical definitions use unbounded integers;
explicit bounds connect them to the program quantities.

A condition precedes an implication arrow. Quantified
parameters identify the initial values and observations.
An existential conclusion supplies the returned value,
updated market or finite sequence described by the claim.
Conjunctions require every displayed clause. A record of
propositions groups facts about its parameters.

An execution can return a successful value, return a
program error, or fail to return normally. These outcomes
remain distinct. A successful-execution theorem establishes
termination under its hypotheses. An error-origin theorem
about returned errors does not by itself exclude every
other outcome.

Finite histories describe sequences of actual source
operations and the intermediate states needed by a proof.
They do not introduce runtime storage. A represented
initial state is different from a theorem constructing
that state through initialization and deposits.

## Assessed operations and limits

The quotation and trading claims name
[impact_base_atoms_with_slot][operations],
[impact_base_atoms][operations], [place_order][operations]
and [process_swap_core][operations]. The adjacent
definitions and signatures identify the computations,
their source interpretation and their conditions.
The cancellation, custody and recovery propositions name
their corresponding assessed operations in the same way.

Clock, diagnostic and event observations retain the
normal-return conditions stated by the relevant theorem.
Diagnostic conditions include the specified error value
when the program constructs an error. The assumptions
apply to the named assessed operation and its outcome.

The scope stops at CPI invocation. Local instruction
construction and account validation remain covered.
Trading progress uses explicit successful external
responses and the stated preservation of market data.
The results do not establish execution of the invoked
program or a general transaction-rollback theorem.

The compiled connection uses sBPF v2 instruction and
memory contracts with their entry-state conditions.
Those contracts preserve the specified resources and
saved frames. Caller reachability and composition outside
the checked contracts remain explicit limits; the
connection is not a whole-program compilation theorem.
No compute-unit bound is asserted.

[properties]: Manifest/Properties.lean
[catalog]: Manifest/Results.lean
[operations]: Manifest/Results.lean
-/
