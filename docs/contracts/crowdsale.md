# Crowdsale Contract — Specification & API Reference

## Overview

`CrowdsaleContract` manages a token sale: buyers pay with supported stablecoin
contracts, funds go to a treasury, and sale tokens are minted to buyers via the Token
contract (the crowdsale must hold the token's minter role).

Two pricing modes per payment asset:

- **Manual** (default) — admin-set `AssetRate`, or the global sale price as fallback
- **Oracle** — SEP-40 oracle (e.g., Reflector) converts the payment to a base amount,
  then the fixed offering price is applied

| Property | Value |
|---|---|
| Crate | `crowdsale` |
| Source | `crowdsale/src/lib.rs` |
| Contract version | `3` (see `version()`) |
| OZ components | `stellar-access` (Ownable), `stellar-contract-utils` (Pausable, Upgradeable) — v0.8.0 |

## Roles & Access Control

| Role | Powers |
|---|---|
| Owner | `open_sale`, `support_asset`, `set_asset_rate`, `remove_asset_rate`, `set_asset_oracle`, `set_asset_manual`, `set_whitelist`, `set_whitelist_required`, `set_user_cap`, `update_treasury`, `emergency_reset_sale`, `pause`, `unpause`, ownership transfer, `upgrade` |
| Buyer (`buyer.require_auth()`) | `buy` |
| Crowdsale contract | Must be a **minter on the Token contract** for `buy` to mint |
| SEP-40 oracle contract | Read-only cross-contract calls (`lastprice`, `decimals`) |

> **`#[only_owner]` functions take no caller parameter** — authorization is checked
> against the stored owner via `ownable::enforce_owner_auth`. (`pause`/`unpause`
> still take a `caller` argument because the OZ `Pausable` trait requires it; it is
> unused.) Ownership transfer is two-step: `transfer_ownership` then
> `accept_ownership` within `live_until_ledger`.

## Data Structures

```rust
pub struct SaleConfig {
    pub start_time: u64,              // sale window start (unix ts)
    pub end_time: u64,                // sale window end (exclusive)
    pub price_numerator: i128,        // global offering price numerator
    pub price_denominator: i128,      // global offering price denominator
    pub global_cap: i128,             // max tokens sold across sale
    pub min_tokens_received: i128,    // per-purchase minimum
}

pub struct AssetRate {
    pub rate_numerator: i128,
    pub rate_denominator: i128,
    pub decimals: u32,
}

pub enum RateSource { Manual = 0, Oracle = 1 }

// SEP-40 asset descriptor used to query an oracle for an asset's price
pub enum Asset { Stellar(Address), Other(Symbol) }

pub struct PriceData { pub price: i128, pub timestamp: u64 }
```

`DataKey` enum (persistent): `SupportedAsset(Address)`, `Whitelist(Address)`,
`UserAllocation(Address)`, `UserCap(Address)`, `AssetRate(Address)`,
`AssetRateSource(Address)`, `OracleAddress(Address)`, `OracleAssetCode(Address)`.

Byte-string keys: `token_contract`, `treasury`, `sale_start`, `sale_end`,
`price_num`, `price_den`, `global_cap`, `total_sold`, `min_tokens`,
`whitelist_required`, `contract_version`.

## Pricing Math

The payment `amount` (in its own base units) is first normalized to the sale
token's decimals:

```text
normalized = amount * 10^(sale_decimals − payment_decimals)   // or ÷ when payment has more
```

**Manual mode** — every supported asset requires an explicit `AssetRate`
(no global-price fallback; a missing rate reverts with
`"Asset rate not configured"`):

```text
tokens = normalized * rate_numerator / rate_denominator
```

**Oracle mode** — SEP-40 returns the payment asset's price in the oracle's
base currency; the offering `price_num/price_den` is tokens per base-currency
unit (H-01 fix — previously inverted):

```text
tokens = normalized * oracle_price * price_numerator
              / (10^oracle_decimals * price_denominator)
```

- Prices older than **3600 s** are rejected (`"Oracle price too stale"`)
- `oracle_price <= 0` and `oracle_decimals >= 39` are rejected
- `calculate_tokens()` and `buy()` share the exact same pricing path (`_compute_tokens`)
  on the **raw `amount` in the payment asset's base units** — quotes always match
  executed amounts. `calculate_tokens` returns `0` instead of panicking on any
  pricing failure.

## API Reference

### Constructor

```text
__constructor(owner: Address, token_contract: Address, treasury: Address,
              whitelist_required: Option<Bool>)
```

Sets owner, token contract, treasury; `total_sold = 0`; `whitelist_required`
defaults to `false`.

### Sale Configuration (Owner Only)

#### `open_sale`

```text
open_sale(start_time: U64, end_time: U64,
          price_numerator: I128, price_denominator: I128,
          global_cap: I128, min_tokens_received: I128)
```

Configures the sale window, price, and caps. **`only_owner` + `when_not_paused`.**

- Cannot be called once any tokens are sold (`total_sold > 0`) — prevents mid-sale
  rewrites; use `emergency_reset_sale` first if recovery is needed
- Requires `end_time > start_time`, positive price parts, `global_cap > 0`,
  `min_tokens_received >= 0`

**Panics:** `"Cannot reopen sale: tokens have already been sold"` · `"Invalid time
range"` · `"Invalid price"` · `"Invalid cap"` · `"Invalid min_tokens_received:
cannot be negative"`

**Event:** `(sale_opened)` → `SaleConfig`

#### `support_asset` / `set_asset_rate` / `remove_asset_rate`

```text
support_asset(asset_contract: Address, enabled: Bool)
set_asset_rate(asset_contract: Address,
               rate_numerator: I128, rate_denominator: I128, decimals: U32)
remove_asset_rate(asset_contract: Address)
```

`support_asset` whitelists a payment token for `buy`. `set_asset_rate` sets a manual
per-asset rate (`rate_*` must be positive; `decimals` must equal the payment
token's real `decimals()` or the call reverts — L-15). `remove_asset_rate`
clears it — buys then revert with `"Asset rate not configured"` (there is no
global-price fallback).

**Events:** `(asset_supported, asset)` → `bool` · `(asset_rate_set, asset)` →
`AssetRate` · `(asset_rate_removed, asset)` → `true`

#### `set_asset_oracle` / `set_asset_manual`

```text
set_asset_oracle(asset_contract: Address,
                 oracle_address: Address, asset: Asset)
set_asset_manual(asset_contract: Address)
```

Switches an asset between `RateSource::Oracle` and `RateSource::Manual`. In Oracle
mode, `buy` calls `lastprice(asset)` and `decimals()` on `oracle_address` (any
SEP-40-compatible contract, e.g. Reflector).

**Events:** `(asset_oracle_configured, asset)` → `(oracle_address, asset)` ·
`(asset_manual_mode, asset)` → `true`

**Known Reflector feeds:** testnet `CCYOZJCOPG34LLQQ7N24YXBM7LL62R7ONMZ3G6WZAAYPB5OYKOMJRN63`,
mainnet `CALI2BYU2JE6WVRUFYTS6MSBNEHGJ35P4AVCZYF3B6QOE3QKOB2PLE6M`.

#### `set_whitelist` / `set_whitelist_required` / `set_user_cap`

```text
set_whitelist(buyer: Address, whitelisted: Bool)
set_whitelist_required(required: Bool)
set_user_cap(buyer: Address, cap: I128)
```

Buyer whitelist (enforced only when `required`), and a per-user cumulative purchase
cap (absent = `i128::MAX`, i.e. unlimited).

**Events:** `(whitelist_updated, buyer)` → `bool` ·
`(whitelist_required_updated)` → `bool` · `set_user_cap` emits **no event**

#### `update_treasury` / `emergency_reset_sale`

```text
update_treasury(new_treasury: Address)
emergency_reset_sale(reason: String)
```

- `update_treasury` — redirects future sale proceeds.
- `emergency_reset_sale` — resets `total_sold` to `0` so `open_sale` can run
  again. Requires the contract to be **paused** first and takes an on-chain
  `reason` for the audit trail. **Governance-critical**: can reset sale
  progress mid-flight; must be wrapped in the multisig procedure in
  `GOVERNANCE.md`. See `SECURITY.md` risk assessment.

**Events:** `(treasury_updated)` → `new_treasury` · `(emergency_sale_reset)` →
`true`

### Purchase

#### `buy`

```text
buy(buyer: Address, asset_contract: Address, amount: I128, min_tokens_out: I128)
```

`buyer.require_auth()`. **`when_not_paused`.** `min_tokens_out` is buyer-side
slippage protection: the computed token amount must be `>= min_tokens_out` or
the call reverts — quote with `calculate_tokens` and pass a floor (e.g. minus
a tolerance) so an owner rate change between quote and execution can't
underpay the buyer (L-14). Pass `0` to disable.

Flow: check sale window → asset supported → whitelist (if required) → compute
`tokens` (manual or oracle path) → `tokens > 0` → `>= min_tokens_received` and
`>= min_tokens_out` → user cap → global cap → `asset.transfer(buyer →
treasury, amount)` → `token.mint(crowdsale, buyer, tokens)` → update
`UserAllocation` + `total_sold`.

Every supported asset needs an explicit price: a `set_asset_rate` entry for
manual mode or a `set_asset_oracle` configuration — there is no global-price
fallback (L-15). The payment token's decimals are normalized to the sale
token's before the rate applies.

**Panics:** `"Sale not configured"` · `"sale has not started"` · `"sale has ended"` ·
`"Asset not supported"` · `"not whitelisted"` · `"Asset rate not configured"` ·
oracle errors (`"Oracle address not configured"`, `"Oracle asset not
configured"`, `"Oracle price not available"`, `"Oracle price too stale"`,
`"Invalid oracle price: must be positive"`, `"Oracle decimals too large"`) ·
`"Invalid token amount"` · `"Below minimum tokens"` · `"Below buyer minimum
tokens"` · `"Exceeds user cap"` · `"Exceeds global cap"` · `"Contract is paused"` · upstream
token `transfer`/`mint` failures (insufficient balance, crowdsale not a minter, etc.)

**Event:** `(tokens_purchased, buyer, asset_contract)` → `(amount_paid, tokens_minted)`

### Views

| Function | Returns | Notes |
|---|---|---|
| `get_sale_config() -> SaleConfig` | full config | Missing values default to `0`/`1` |
| `total_sold() -> I128` | tokens sold | |
| `user_allocation(buyer: Address) -> I128` | per-user cumulative | |
| `is_whitelisted(buyer: Address) -> Bool` | | |
| `is_whitelist_required() -> Bool` | | **Panics if key expired** (fail-closed) |
| `version() -> U32` | `3` | |
| `is_asset_supported(asset: Address) -> Bool` | | |
| `get_asset_rate_source(asset) -> RateSource` | `Manual` if unset | |
| `get_asset_oracle_config(asset) -> Option<(Address, Asset)>` | `(oracle_addr, asset_code)` | |
| `token_contract() -> Address` | | **Panics if unset**; extends TTL |
| `treasury() -> Address` | | **Panics if unset**; extends TTL |
| `calculate_tokens(asset, payment_amount: I128) -> I128` | quote | Normalizes payment to the sale token's decimals; returns `0` on failure — see Pricing Math |
| `get_asset_rate(asset) -> AssetRate` | `(0, 1, 0)` if unset | |
| `has_asset_rate(asset) -> Bool` | | |

### Pausable / Ownable / Upgradeable

Same OZ v0.8.0 surface as the token contract (`paused`, `pause`, `unpause`,
`get_owner`, `transfer_ownership`, `accept_ownership`, `renounce_ownership`,
`upgrade(Bytes32, Address)`). Ownership transfer is two-step and expires at
`live_until_ledger`.

**Pause events:** this contract emits only the OZ `paused`/`unpaused` events
(empty data). The legacy custom pause events were removed in the v0.8.0
migration.

## Event Index

| Topic | Emitted on | Data |
|---|---|---|
| `sale_opened` | `open_sale` | `SaleConfig` |
| `asset_supported` | `support_asset` | `bool` |
| `asset_rate_set` | `set_asset_rate` | `AssetRate` |
| `asset_rate_removed` | `remove_asset_rate` | `true` |
| `asset_oracle_configured` | `set_asset_oracle` | `(oracle_addr, asset)` |
| `asset_manual_mode` | `set_asset_manual` | `true` |
| `whitelist_updated` | `set_whitelist` | `bool` |
| `whitelist_required_updated` | `set_whitelist_required` | `bool` |
| `treasury_updated` | `update_treasury` | `Address` |
| `emergency_sale_reset` | `emergency_reset_sale` | `true` |
| `tokens_purchased` | `buy` | `(amount_paid, tokens)` |
| `paused` / `unpaused` | `pause`/`unpause` | `()` (OZ) **and** `u64` timestamp (custom) |
| `ownership_transfer*`, `ownership_renounced` | OZ ownable | see token doc |

**No events:** `set_user_cap` — monitor it via function-call matching (see
`docs/MONITORING.md`).

## Security Considerations

- **Treasury redirect.** `update_treasury` takes effect immediately; wrong value
  sends buyer funds to the wrong account. Treat as high-risk governance action.
- **Oracle trust boundary.** An oracle returning stale/zero/absurd prices can halt
  or skew sales; staleness (3600 s) and positivity checks exist, but oracle choice
  is a governance decision.
- **`emergency_reset_sale`** can zero `total_sold`, enabling re-running a sale after
  tokens were sold. Owner-only today; recommended multisig + documented justification
  before mainnet (`SECURITY.md`, `GOVERNANCE.md`).
- **`set_test_mode`/`is_test_mode` removed** (T1 remediation): `buy` always
  performs the real stablecoin transfer and token mint; earlier revisions had a
  test-only bypass. Verify the deployed WASM spec no longer exposes them.
- **No refunds/withdrawals** for buyers exist; funds go straight to treasury.

## Test-Only Surface

`#[cfg(test)]`: `_test_oracle_rate_only`, `_test_oracle_addr_only`.
