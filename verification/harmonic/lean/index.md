# Manifest statement catalog

The [report](../report.md) presents 28 individual results in eight sections. Each section below links its complete statements and supporting cases, including every premise and outcome. The [definition guide](../definitions.md) explains the principal mathematical conditions. [Manifest/Results.lean](Manifest/Results.lean) also contains the documented operation signatures, data types and mathematical definitions used by these cases.

## Order-book integrity and admission

[Section conjunction](Manifest/Properties.lean#L15).

| Complete case | Statement |
| --- | --- |
| [`Representation.insert`](Manifest/Results.lean#L51336) | Insert an order and preserve the complete tree. |
| [`Representation.remove`](Manifest/Results.lean#L51375) | Remove an indexed order and preserve the remainder. |
| [`Market.bidAdmission`](Manifest/Results.lean#L52323) | Successful bid admission by rest_remaining establishes the price-product and rounded-quote bounds. The order type is supported and the supplied side is bid. These bounds include global bids; global status does not exempt the admission arithmetic. |
| [`Market.globalBidAdmission`](Manifest/Results.lean#L52350) | A successful global rest_remaining call includes a successful try_to_add_to_global call on the selected global account. The returned admission state is retained. The bid arithmetic result applies separately when the order is a bid. |
| [`Cancellation.quoteAmount`](Manifest/Results.lean#L52376) | The refund calculation within cancel_order_by_index returns the exact ceiling quote amount for any stored bid in the represented market. The bid invariant covers global bids. This result concerns the conversion; authorization and the complete cancellation effects have their own statements. |

## Custody, settlement and recovery

[Section conjunction](Manifest/Properties.lean#L38).

| Complete case | Statement |
| --- | --- |
| [`Local.deposit`](Manifest/Results.lean#L51418) | Credit the net deposit and preserve token backing. |
| [`Local.withdraw`](Manifest/Results.lean#L51526) | Pay a funded withdrawal and preserve token backing. |
| [`Global.funding`](Manifest/Results.lean#L51636) | Account for shared funding, charges and recovery. |
| [`Global.withdraw`](Manifest/Results.lean#L51687) | Withdraw the complete selected global deposit. |
| [`Settlement.batch`](Manifest/Results.lean#L52074) | Account for the actual batch outcome and settlement. |
| [`Refunds.once`](Manifest/Results.lean#L52134) | Pay counted gas refunds and prevent repeated payment. |
| [`Recovery.sourceSequence`](Manifest/Results.lean#L52208) | Construct cancellations and payouts for local funds. |

## Cancellation authorization

[Section conjunction](Manifest/Properties.lean#L66).

| Complete case | Statement |
| --- | --- |
| [`Authorization.validHint`](Manifest/Results.lean#L51900) | Accept the hint for the current owner and sequence. |
| [`Authorization.wrongTrader`](Manifest/Results.lean#L51925) | Reject a cancellation hint for another trader. |
| [`Authorization.wrongSequence`](Manifest/Results.lean#L51948) | Reject a cancellation hint for another sequence. |

## Matching policies

[Section conjunction](Manifest/Properties.lean#L84).

| Complete case | Statement |
| --- | --- |
| [`Matching.identity`](Manifest/Results.lean#L51973) | Preserve account identities across actual matching. |
| [`Matching.orderPolicies`](Manifest/Results.lean#L52034) | Relate successful fills to totals and policy gates. |

## Funded reverse orders

[Section conjunction](Manifest/Properties.lean#L101).

| Complete case | Statement |
| --- | --- |
| [`Reverse.placement`](Manifest/Results.lean#L52400) | The Rust function place_reverse_order_after_fill completes under the represented market, supported non-global maker type, present seat, safe comparison prices, free block and available funding. The helper calculates a capped amount and derives its integer bounds. A reversed-price error leaves the market unchanged; a price value yields the stated placement effects. |
| [`Reverse.freshSizing`](Manifest/Results.lean#L52442) | The capped reverse-bid sizing used by place_reverse_order_after_fill fits a 64-bit quantity and a 128-bit price product. Its ceiling reservation fits 64 bits and is covered by the received quote atoms. The received amount is a 64-bit amount; no bound on the uncapped inverse quantity is assumed. |
| [`Reverse.coalescing`](Manifest/Results.lean#L52463) | The coalescing calculation used by get_reverse_bid_coalesce_amounts caps the requested addition against quantity, price and funding limits. The stored quantity and its reservation are initially bounded. The theorem derives the bounds of the resulting order and the exact funded incremental debit, even when the uncapped sum would be too large. |
| [`Reverse.askSizing`](Manifest/Results.lean#L52493) | The reverse-ask cap limits the added base atoms to the requested amount and the remaining 64-bit capacity. The unused request plus the stored addition equals the request. The stored quantity is initially in range. |
| [`Regressions.freshReverse`](Manifest/Results.lean#L53697) | This history checks the upstream fresh reverse-order correction. A funded represented empty book admits the large maker ask and permits the complete fill. The earlier placement returns the documented range error. The capped placement succeeds, creates the bounded reverse bid and preserves the represented market and exact balances. The initial market and the individual diagnostic responses are hypotheses. |
| [`Regressions.reverseCoalescing`](Manifest/Results.lean#L53841) | This history checks the upstream reverse-coalescing correction. Starting from a funded represented empty book, the first admitted ask and fill create the reverse bid used by the second cycle. The second admission, actual adjacent lookup and fill reach the documented coalescing case. The corrected calculation caps the addition and preserves the exact final market and balances. These are fixed upstream regressions; the theorem assumes the stated initial market and diagnostic responses. |

## Quotation and rounding

[Section conjunction](Manifest/Properties.lean#L128).

| Complete case | Statement |
| --- | --- |
| [`Quotation.localBook`](Manifest/Results.lean#L52510) | The Rust method impact_base_atoms_with_slot returns the finite quote-estimator result for the represented local book. The entry predicate excludes global orders. Arithmetic errors remain part of the computed result. The current slot is supplied explicitly and the native state is unchanged. |
| [`Quotation.globalBook`](Manifest/Results.lean#L52534) | The Rust method impact_base_atoms returns the base sum of the calculated quote plan, with its complete trace. The hypotheses cover the represented market and selected global account, mint eligibility, individual Clock responses, the base accumulator range, registered owners and the required global funding. The final state records the consumed observations. |
| [`Quotation.localMatching`](Manifest/Results.lean#L52605) | The quote estimator agrees with a terminal matching history on the local book. The hypotheses relate the same initial book, slot and selected base amount, preserve bid backing, require a present taker and exclude global entries. The conclusion gives both the estimator return and the exact accounting relation to the fills. |
| [`Quotation.globalMatching`](Manifest/Results.lean#L52662) | The quote estimator agrees with a terminal matching history using global orders. The same book, slot and base selection are related to the plan. Global eligibility, grouped funding and quotation observations remain explicit hypotheses. The conclusion preserves the exact fill accounting and rounding direction. |
| [`Quotation.inputBudget`](Manifest/Results.lean#L52723) | For an incoming bid selected by the quote estimator, the quote atoms consumed by the related matching history do not exceed the input budget. The result uses the exact quotation trace and its established relation to matching. |
| [`Quotation.outputTarget`](Manifest/Results.lean#L52747) | For an incoming ask whose selected base amount has been filled, matching reaches the quote target or exhausts the available live base liquidity. Positive prices, the exact quotation trace and the related current matching history are required. This is not an unconditional guarantee of the requested quote output. |
| [`Quotation.reachedTarget`](Manifest/Results.lean#L53888) | The accounting used by impact_base_atoms_with_slot completes a full fill once its quote charge meets or exceeds the remaining target. The accumulated base quantity must fit 64 bits. The returned amount is the sum of the preceding and matched base atoms. |
| [`Quotation.roundingCase`](Manifest/Results.lean#L53907) | A full fill of one base atom with a charge of two quote atoms satisfies a remaining quote target of one atom. The accounting returns one base atom. This is the concrete accounting case behind the quote-target stopping condition. |
| [`Regressions.dustQuotation`](Manifest/Results.lean#L53646) | This history checks the upstream dust-quotation correction. A funded represented empty book admits the 1000-base-atom ask used by the witness. The earlier estimator returns its documented conversion error; the corrected estimator returns the stated base amount. This is a quotation result, not a theorem about an entire swap or market initialization. |

## Trading progress and mint identity

[Section conjunction](Manifest/Properties.lean#L163).

| Complete case | Statement |
| --- | --- |
| [`Requests.directAmount`](Manifest/Results.lean#L52784) | The direct branches of process_swap_core select the fee-adjusted base input or the gross base output. The exact-input and base-input flags agree in these branches. This selection performs no quotation and leaves the market and state unchanged. |
| [`Requests.directPreparation`](Manifest/Results.lean#L52803) | The direct request branch of process_swap_core establishes the complete entry conditions for matching. The hypotheses describe actual seat preparation, fee observations, the exact-input wallet check, separated market and wallet accounts, aggregate capacity and the individual matching Clock response. |
| [`Requests.localQuotation`](Manifest/Results.lean#L52857) | The quoted local request branch of process_swap_core computes the base amount from the initial book and establishes matching entry. The hypotheses include preparation, fee observations, wallet readiness, aggregate capacity, local entries, a successful bounded quote plan and the individual quotation and matching Clock responses. |
| [`Requests.globalQuotation`](Manifest/Results.lean#L52944) | The quoted global request branch of process_swap_core establishes matching entry and preserves the represented global account and mint observations. The hypotheses include preparation, wallet and capacity checks, the selected eligible global account, registered and funded owners, a bounded quote plan and each required Clock response. |
| [`Requests.transferAmounts`](Manifest/Results.lean#L53107) | The amounts returned by the matching phase of process_swap_core equal the base selection and the cost computed from the initial book. Preparation, input credit, execution conditions and a terminal finite matching history remain explicit. The two conclusions select input and output according to the requested direction. |
| [`Preparation.existingSeat`](Manifest/Results.lean#L53157) | The existing-seat preparation of process_swap_core preserves the token header and establishes the trading preparation predicate. The initial bytes represent the market, stored reverse prices are supported, the actual lookup finds the stated seat and at least two free blocks are available. |
| [`Preparation.temporarySeat`](Manifest/Results.lean#L53196) | The absent-trader preparation of process_swap_core claims the first free block and preserves the token header. The initial market and reverse prices are valid, the key is absent and another free block remains. The conclusion identifies the temporary seat and excludes a matching order owned by that newly claimed seat. |
| [`Trading.localProgress`](Manifest/Results.lean#L53248) | The complete process_swap_core call succeeds on the local book under its stated initial conditions. The account loader, seat preparation and amount-selection predicates connect the public request to the finite matching run. Crossing liquidity, funding, accumulator bounds, owner separation, a positive computed output, request and fee conditions, successful external responses and market preservation are required. The result gives the transfer requests, restored seat and represented final market; it does not assert recipient token balances. |
| [`Trading.globalProgress`](Manifest/Results.lean#L53345) | The complete process_swap_core call succeeds with initialized global accounts under its stated initial conditions. The proof connects account loading, seat preparation and amount selection to finite matching and settlement. It requires crossing liquidity, grouped global funding and eligibility, arithmetic and owner conditions, a positive computed output, individual observations, successful external responses and market preservation. It gives the actual transfer requests, restored seat and represented final market; effects of the invoked token program remain outside this result. |

## Error classification

[Section conjunction](Manifest/Properties.lean#L201).

| Complete case | Statement |
| --- | --- |
| [`Errors.origin`](Manifest/Results.lean#L53440) | Every returned ProgramError from process_swap_core has exactly the recorded phase origin, and each recorded origin yields that returned error. The classification retains intermediate states and successful prefixes. It does not assume a well-formed market and does not exclude other non-returning execution outcomes. |
| [`Errors.localExclusions`](Manifest/Results.lean#L53457) | For a local-book process_swap_core call satisfying the stated preparation, funding, liquidity, arithmetic and observation conditions, a returned error has a listed settlement origin. The conclusion excludes the covered internal matching, lookup and restoration failures. Request-limit checks, selected fee-mint operations and external transfers remain possible sources. Numeric codes alone do not identify the source of an error. |
| [`Errors.globalExclusions`](Manifest/Results.lean#L53552) | For process_swap_core with initialized global accounts and the stated initial conditions, a returned error has a listed global or settlement origin. The conditions retain grouped global funding, eligibility, arithmetic, observations and settlement readiness. The classification distinguishes pending global transfers, request checks, fee-mint operations and token transfers from the internal errors excluded by the proof. |

