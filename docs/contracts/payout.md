# Payout Contract — Specification & API Reference

## Overview

`PayoutContract` distributes tokens to investors across *distributions*. Each
distribution captures investor balances (from an off-chain snapshot or an on-chain
read of the base token), computes per-investor payout amounts, and pays out via one
of three methods — investor **claim**, **automatic** batch transfer, or **bank**
(off-chain, marked paid on-chain). A state machine gates the lifecycle:
`Setup → Compute → Payout → Done`.

| Property | Value |
|---|---|
| Crate | `payout` |
| Source | `payout/src/lib.rs` |
| Contract version | `3` (see `version()`) |
| OZ components | `stellar-access` (Ownable), `stellar-contract-utils` (Pausable, Upgradeable) — v0.8.0 |
| Deep-dive design doc | [`docs/PAYOUT_SPECIFICATION.md`](../PAYOUT_SPECIFICATION.md) |

> The companion spec covers rationale, invariants, and worked examples. This
> document is the uniform API reference aligned with the token/crowdsale docs.

## Roles & Access Control

| Role | Powers |
|---|---|
| Owner | All admin functions below + `pause`, `unpause`, ownership transfer, `upgrade` |
| Funder (`funder.require_auth()`) | `fund_payout_token` (owner must call, funder co-signs the transfer) |
| Investor (`investor.require_auth()`) | `claim_payout` |
| Anyone | All view functions |

## Data Structures

```rust
pub enum DistributionMode { Proportional = 0, Manual = 1 }
pub enum DistributionState { Setup = 0, Compute = 1, Payout = 2, Done = 3 }
pub enum PayoutMethod { None = 0, Claim = 1, Automatic = 2, Bank = 3 }

pub struct Distribution {
    pub distribution_id: u64,
    pub snapshot_ledger: u64,
    pub total_snapshot_balance: i128,
    pub payout_token: Address,
    pub payout_token_amount: i128,       // funded on-chain (Claim + Automatic)
    pub claim_balance: i128,
    pub automatic_balance: i128,
    pub bank_balance: i128,
    pub investor_count: u64,
    pub payout_token_claimed: i128,
    pub total_distribution_amount: i128, // full intended amount incl. Bank
    pub distribution_mode: DistributionMode,
    pub state: DistributionState,
    pub initialized: bool,
}
```

`DataKey` enum: `Distribution(u64)`, `SnapshotBalance(u64, Address)`,
`IsInvestor(u64, Address)`, `PayoutPreference(u64, Address)`,
`PaidOut(u64, Address)`, `PayoutAmount(u64, Address)`,
`DistributionFunds(u64, Address)`, `InvestorIndex(u64, Address)`,
`InvestorEntry(u64, u64)`, `ComputeCursor(u64)`, `AmountsFinalized(u64)`,
`SnapshotFinalized(u64)`, `OnchainPayoutTotal(u64)`, `ClaimOutstanding(u64)`,
`PayableCount(u64)`, `PaidCount(u64)`, `PayoutDeadline(u64)`,
`Whitelist(Address)`.

Byte-string keys: `base_token`, `next_distribution_id`, `require_whitelist`,
`contract_version`. Per-operation batch caps: investors ≤ 30, compute ≤ 60,
automatic ≤ 30, mark-paid ≤ 80, manual ≤ 50 (sized to the ledger footprint
limit — see source comments).

**State machine:** `Setup → Compute → Payout → Done` only (forward, single-step).
`→Compute` requires `finalize_snapshot` and (Proportional) re-checks
`total_snapshot_balance > 0` and `total_distribution_amount > 0` — the totals
can change after finalize, so they are verified again at the gate (FR-05);
`→Payout` requires amounts computed (Proportional) and funding covering the
on-chain total; `→Done` requires every investor with a positive payout amount
to be marked paid.

**Fund accounting:** each distribution has a per-token pool
(`DistributionFunds`), decremented on every payout — funds cannot leak across
distributions. `withdraw_unclaimed` recovers leftovers only in `Done`.

## API Reference

### Constructor

```text
__constructor(owner: Address, base_token: Address, whitelist_required: Option<Bool>)
```

`base_token` is the token whose balances seed distributions (e.g. the token
contract). `require_whitelist` defaults to `false`. First distribution id is `1`.

### Distribution Management (Owner Only)

#### `create_distribution` / `create_distribution_with_mode`

```text
create_distribution(snapshot_ledger: U64, payout_token: Address) -> U64
create_distribution_with_mode(snapshot_ledger: U64, payout_token: Address,
                              mode: DistributionMode) -> U64
```

Creates a distribution in `Setup` and returns its id. `create_distribution` uses
`Proportional`. **`only_owner` + `when_not_paused`.**

**Panics:** `"Invalid snapshot ledger: cannot be in the future"`

**Event:** `(distribution_created, distribution_id)` →
`{distribution_id, snapshot_ledger, payout_token}`

#### `advance_distribution_state`

```text
advance_distribution_state(distribution_id: U64, new_state: DistributionState)
```

Steps the state machine forward one transition.

**Panics:** `"Distribution not found"` · `"Invalid state transition"` ·
`"Snapshot not finalized: call finalize_snapshot first"` (`→Compute`, M-01) ·
`"Payout amounts not computed"` (Proportional `→Payout` before the compute
cursor covers all investors) · `"Insufficient funding for payout. Required: {},
Funded: {}"` (`→Payout`, funded pool vs computed on-chain total) ·
`"Cannot complete distribution: investor has not been paid out"` (`→Done`)

**Event:** `(distribution_state_advanced, distribution_id)` → `{distribution_id, new_state}`

#### `withdraw_unclaimed`

```text
withdraw_unclaimed(distribution_id: U64) -> I128
```

Sends `payout_token_amount - payout_token_claimed` to the **owner**. `Done` state
only; sets `claimed = funded` to prevent double withdrawal.

**Panics:** `"Distribution not found"` · `"Distribution must be in Done state…"` ·
`"No unclaimed funds to withdraw"` · `"Owner not set"`

**Event:** `(unclaimed_withdrawn, distribution_id)` → `i128` amount

### Investor Management (Owner Only, `Setup` state)

#### `set_investor_balances` / `set_investor_balance`

```text
set_investor_balances(distribution_id: U64, investors: Vec<Address>,
                      balances: Vec<I128>, methods: Vec<PayoutMethod>)
set_investor_balance(distribution_id: U64, investor: Address,
                     balance: I128, method: PayoutMethod)
```

Batch or single upsert of snapshot balances + payout methods. `balance == 0` on an
existing investor removes them; `method == None` is rejected. Tracks
`claim/automatic/bank_balance` and `total_snapshot_balance` deltas.
Any change clears `SnapshotFinalized` — the operator must re-attest the new
recorded total with `finalize_snapshot` before leaving `Setup` (FR-02).

**Batch limits:** ≤ 30 investors per call; **≤ 20 removals** per call (removal
batches write ~7 entries each — FR-07). A removal can only happen inside a
≤30-sized batch as well.

**Panics:** `"Distribution not found"` · `"Distribution not in Setup state"` ·
length mismatches · `"Invalid batch size"` (empty or > 30) · `"Too many
removals in one batch (max 20)"` · `"Invalid balance"` · `"Payout method must
be set"` · `"Pre-v2 distribution cannot continue under v2"` (FR-06)

**Events:** `(investor_balances_set, id)` → `(investor_count, total_snapshot_balance)`
· `(investor_balance_added, id)` → `(investor, balance, total_snapshot_balance)`

#### `take_onchain_snapshot`

```text
take_onchain_snapshot(distribution_id: U64, investors: Vec<Address>,
                      methods: Vec<PayoutMethod>)
```

Same as `set_investor_balances` but reads `balance()` from `base_token` at call
time instead of taking explicit balances.

#### `finalize_snapshot`

```text
finalize_snapshot(distribution_id: U64, expected_total: I128)
```

Closes the `Setup` snapshot (M-01): the recorded `total_snapshot_balance` must
equal `expected_total` (compute it off-chain as the token's `total_supply`
minus intentionally excluded holders). When `base_token` exposes SEP-41
`total_supply`, a recorded total above supply — e.g. a balance counted in two
batches — is rejected. Required before `Setup → Compute`.

Also enforces (FR-05): a **Proportional** distribution must have a non-empty
snapshot and `total_distribution_amount` set — otherwise it would reach
`Compute` in a configuration that can never leave it. Manual mode is exempt:
it pays from per-investor amounts, so an empty snapshot cannot get stuck.

**Panics:** `"Snapshot total is zero: register investors first"` · `"Total
distribution amount not set"` · `"Snapshot total does not match expected
total"` · `"Snapshot total exceeds token supply: possible double count"`

**Event:** `(snapshot_finalized, id)` → `{distribution_id, total_snapshot_balance}`

### Funding (Owner Only)

#### `fund_payout_token`

```text
fund_payout_token(funder: Address, distribution_id: U64,
                  amount: I128, token: Address)
```

Transfers `amount` of `token` **from `funder`** (who must co-authorize) to the
contract and credits the distribution's pool. `token` must equal the
distribution's `payout_token`.

**Panics:** `"Distribution not found"` · `"Invalid amount"` · `"Token does not
match distribution payout token"`

**Event:** `(payout_token_funded, id)` → `(amount, total_funded)`

#### `set_total_distribution_amount`

```text
set_total_distribution_amount(distribution_id: U64, amount: I128)
```

Sets the *total intended* distribution amount — the basis for proportional
computations and the `→Payout` funding check (Bank payouts included).

**Event:** `(distribution_total_amount_set, id)` → `amount`

### Payout Calculation (Owner Only)

#### `compute_payout_amounts` — `Compute` state, Proportional mode

```text
compute_payout_amounts(distribution_id: U64, count: U64)
```

Paginated over a persistent cursor (H-03): computes
`payout = investor_balance * total_distribution_amount / total_snapshot_balance`
for the next `count` investors (≤ 60 per call). Repeat until
`is_amounts_finalized` returns true / `get_compute_cursor` reaches
`investor_count`. Entitlements are computed from `total_distribution_amount`
(the *intended* total), never scaled to the funded pool (H-02).

**Panics:** `"Distribution not in Compute state"` · `"Distribution not in
Proportional mode"` · `"Invalid batch size"` (0 or > 60) · `"Total snapshot
balance is zero"` · `"Total distribution amount not set"`

**Event:** `(payout_amounts_computed, id)` → cumulative on-chain
(claim+automatic) total

#### `set_manual_payout_amounts` — `Setup` state, Manual mode

```text
set_manual_payout_amounts(distribution_id: U64, investors: Vec<Address>,
                          amounts: Vec<I128>)
```

Exact per-investor amounts. Batch ≤ 50.

**Event:** `(manual_payout_amounts_set, id)` → `investor_count`

### Payout Execution (`Payout` state)

#### `claim_payout` — investor-facing

```text
claim_payout(investor: Address, distribution_id: U64)
```

`investor.require_auth()`; **`when_not_paused`**. Requires `Claim` preference, not
already paid, positive amount, sufficient pool funds. Transfers from the
distribution pool, marks `PaidOut`, accrues `payout_token_claimed`.

**Panics:** `"Distribution not in Payout state"` · `"Not whitelisted"` (when
required) · `"Investor does not have Claim preference"` · `"Already paid out"` ·
`"No payout amount"` · `"Insufficient funds in distribution pool"` · `"Contract is
paused"`

**Event:** `(payout_claimed, id)` → `(investor, amount)`

#### `batch_distribute_automatic` — owner

```text
batch_distribute_automatic(distribution_id: U64, investors: Vec<Address>)
```

Pays listed investors with `Automatic` preference. **Skips** (no panic) investors
who are not Automatic, already paid, have no amount, or whose token transfer
fails (e.g. issuer-frozen) — one bad recipient never halts the batch.

**Whitelist skip (FR-08):** a non-whitelisted investor is **skipped, not
resolved** — emits `payout_skipped` with the amount; the payout stays
claimable if they are re-whitelisted (this also protects investors who were
never whitelisted). Resolving a payout without a transfer is the separate,
explicit owner call `forfeit_payout`.

**Events:** `(payout_marked_as_paid, id)` → `(investor, amount)` per paid
investor · `(payout_skipped, id)` → `{investor, amount}` per skipped
non-whitelisted investor · `(payout_failed, id)` → `{investor, amount}` on
transfer failure

#### `batch_mark_payout_as_paid` — owner

```text
batch_mark_payout_as_paid(distribution_id: U64, investors: Vec<Address>)
```

Marks `Bank`-preference investors paid **without** an on-chain transfer (settled
off-chain by wire). Skips non-Bank / already-paid investors.

**Event per investor:** `(payout_marked_as_paid, id)` → `(investor, amount)` —
the investor's recorded entitlement (I-01).

#### `set_payout_deadline` / `expire_payout` — owner

```text
set_payout_deadline(distribution_id: U64, deadline: U64)
expire_payout(distribution_id: U64, investor: Address)
```

The M-02 escape hatch for unresponsive claimers: set a deadline while the
distribution is in `Payout` (FR-01: a deadline set during `Compute` could
pass before investors are able to claim); after it passes, `expire_payout`
resolves one unpaid investor (marks them paid — they can no longer claim) and
their amount stays in the pool, recoverable via `withdraw_unclaimed` once the
distribution reaches `Done`.

The deadline must leave **≥ 7 days** of claim window and be at most **~1 year
(366 days)** ahead of the current ledger time (`MIN_CLAIM_PERIOD_SECS` /
`MAX_DEADLINE_HORIZON_SECS`), and an existing deadline can only be moved
**later** (FR-01: a past or imminent deadline could expire every unclaimed
payout at once; FR-09: the upper bound exists because the setter is
monotonic-later — a deadline entered too far ahead could never be corrected).

**Panics:** `"Deadline can only be set while Payout"` ·
`"Deadline must leave the minimum claim period"` · `"Deadline too far in the
future"` · `"Deadline can only be moved later"` · `"Payout deadline not
set"` · `"Payout deadline has not passed"` · `"No payout amount"` · `"Already
paid out"`

**Events:** `(payout_deadline_set, id)` → `{distribution_id, deadline}` ·
`(payout_expired, id)` → `{distribution_id, investor, amount}`

#### `forfeit_payout` — owner, `Payout` state

```text
forfeit_payout(distribution_id: U64, investor: Address)
```

Permanently resolves one named investor **without** a transfer (FR-08): marks
them paid, counts `PaidCount`, emits `payout_forfeited`; the amount stays in
the pool for `withdraw_unclaimed` after `Done`. Use for an investor who must
no longer be paid (e.g. removed from the whitelist) — automatic batches only
*skip* non-whitelisted investors, so forfeiture is the explicit, irreversible
decision.

**Panics:** `"Distribution not found"` · `"Distribution not in Payout
state"` · `"Payout already resolved"` · `"Nothing to forfeit"`

### Whitelist (Owner Only)

```text
add_to_whitelist(account: Address)
remove_from_whitelist(account: Address)
update_whitelist_requirement(required: Bool)
```

When `require_whitelist`, `claim_payout` rejects non-whitelisted investors and
`batch_distribute_automatic` *skips* them (`payout_skipped`, restorable —
FR-08); `forfeit_payout` resolves one permanently.

**Events:** `(whitelist_updated, account)` → `WhitelistUpdatedEvent{account,
enabled}` · `(whitelist_requirement_updated)` → `{required}`

### Storage Maintenance (permissionless)

```text
extend_distribution_ttl(distribution_id: U64, start: U64, count: U64)
```

Renews the persistent TTL of all records of a distribution — callable by anyone,
≤ 20 investors per call; page `start` from 0 to `investor_count`. Mutating ops
already renew the records they touch; use this on dormant live distributions so
per-investor records that no call touches don't archive (L-06).

### Views

| Function | Returns | Notes |
|---|---|---|
| `get_distribution(id: U64) -> Distribution` | full struct | panics if missing |
| `get_investor_list(id) -> Vec<Address>` | | empty vec if none |
| `get_investor_balance(id, investor) -> I128` | snapshot balance | |
| `get_payout_preference(id, investor) -> PayoutMethod` | `None` if unset | |
| `get_investor_count(id) -> U64` | | panics if missing |
| `is_investor(id, investor) -> Bool` | | |
| `get_required_funding_amount(id) -> I128` | `(claim+automatic) * total / snapshot` | `0` if totals unset; excludes Bank |
| `get_distribution_funds(id, token) -> I128` | pool balance for token | |
| `get_distribution_available_funds(id) -> I128` | pool balance for `payout_token` | |
| `get_payout_amount(id, investor) -> I128` | | |
| `has_been_paid(id, investor) -> Bool` | | |
| `get_claimable_amount(id, investor) -> I128` | `0` if paid / not Claim | |
| `get_total_claimable(id) -> I128` | remaining Claim-method total | |
| `get_distribution_summary(id)` | `(id, snapshot_ledger, payout_token, total_snapshot_balance, payout_token_amount, investor_count, state)` | frontend-oriented tuple |
| `is_distribution_claimable(id) -> Bool` | `state == Payout` | |
| `get_investor_payout_method(id, investor) -> PayoutMethod` | | |
| `base_token() -> Address` | | panics if unset |
| `next_distribution_id() -> U64` | next id | |
| `is_whitelisted(account) -> Bool` | | |
| `require_whitelist() -> Bool` | | |
| `version() -> U32` | `3` | |

### Pausable / Ownable / Upgradeable

Same OZ surface as the other contracts. The legacy custom pause events
(`contract_paused`/`contract_unpaused`) were removed in the v0.8.0 migration —
only the OZ `paused`/`unpaused` events are emitted now.

## Event Index

| Topic | Emitted on | Data |
|---|---|---|
| `distribution_created` | create fns | `DistributionCreatedEvent` |
| `distribution_state_advanced` | `advance_distribution_state` | `{id, new_state}` |
| `unclaimed_withdrawn` | `withdraw_unclaimed` | `i128` |
| `investor_balances_set` | batch set / snapshot | `(count, total_balance)` |
| `investor_balance_added` | single set | `(investor, balance, total)` |
| `payout_token_funded` | `fund_payout_token` | `(amount, total_funded)` |
| `distribution_total_amount_set` | `set_total_distribution_amount` | `i128` |
| `snapshot_finalized` | `finalize_snapshot` | `(id, total_snapshot_balance)` |
| `payout_amounts_computed` | `compute_payout_amounts` | cumulative on-chain (claim+automatic) total |
| `manual_payout_amounts_set` | `set_manual_payout_amounts` | `u32` count |
| `payout_deadline_set` | `set_payout_deadline` | `(id, deadline)` |
| `payout_expired` | `expire_payout` | `(id, investor, amount)` |
| `payout_claimed` | `claim_payout` | `(investor, amount)` |
| `payout_marked_as_paid` | automatic / bank batches | `(investor, amount)` |
| `payout_skipped` | automatic batch, non-whitelisted | `{investor, amount}` |
| `payout_forfeited` | `forfeit_payout` | `{investor, amount}` |
| `payout_failed` | automatic batch, transfer failure | `{investor, amount}` |
| `whitelist_updated` | add/remove whitelist | `WhitelistUpdatedEvent` |
| `whitelist_requirement_updated` | `update_whitelist_requirement` | `{required}` |
| `paused` / `unpaused` | OZ pausable | `()` |
| `ownership_*` | OZ ownable | see token doc |

## Security Considerations

- **Under-funded distributions.** The `→Payout` transition requires the funded
  pool to cover the computed on-chain (Claim+Automatic) total — entitlements
  are never scaled to funding (H-02). Fund the gap and retry, or reduce
  `total_distribution_amount` in a new distribution.
- **Bank payouts are a trust boundary** — marking paid moves no funds; the
  `payout_marked_as_paid` event (with the investor's entitlement) is the only
  on-chain record. Reconcile off-chain.
- **Unclaimed funds** are owner-recoverable after `Done`. A Claim investor who
  never claims blocks Done — the escape hatch is `set_payout_deadline` +
  `expire_payout` (M-02), which resolves the investor and returns their amount
  to the pool.
- **Batch limits.** Per-operation caps sized to Soroban's transaction
  footprint limit: investor registration ≤ 30, compute ≤ 60 (paginated via a
  persistent cursor), automatic distribution ≤ 30, mark-paid ≤ 80, manual
  amounts ≤ 50. Large investor sets always need multiple calls (H-03).
- **Snapshot integrity.** `finalize_snapshot` is required before leaving
  `Setup` (M-01): the recorded `total_snapshot_balance` must equal the
  operator-supplied `expected_total` and cannot exceed the base token's
  `total_supply` when it exposes one — a cross-batch double count fails here.

## Test-Only Surface

None (no `#[cfg(test)]` contract functions).
