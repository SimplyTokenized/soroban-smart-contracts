# Integration Guide

How to interact with the deployed contracts: CLI examples, JS SDK snippets, the
event surface for indexers, and common pitfalls.

## Contract Addresses

| Contract | Testnet | Mainnet |
|---|---|---|
| Token | `CCZYATVMH7CQIDQPTZC3SMB23U4LUJGLQE2YBA7WRTBG3BTSS4M2JK6I` | `CBTA6ERRJ6EA7PVESEACIANPNEJR7MG3H6AGX3B7D56NGSF5GUIC5YFO` |
| Crowdsale | `CBVJ2GDONNJ2TOGNLRX2PSYUGZ7K3IGXUIVX6DXCZBUU6JCKLHED5HBI` | `CACJF7MJ4UME642TCKZEVC6XF7I4T3ZRHAUEFUGULMEK6IQ4G32ELERL` |
| Payout | `CC62LVINRJCL5EXVESSDJXTCOXA4RKWLLNRU255IPWBQTB6UNT24LRAG` | `CAUQXHJAHF2PENVUHOKATGCC7UYUPJIYX62VTUUKAM7VRPBAJ5HQKTDJ` |

> Keep this table current — it is the single source of truth for integrators and
> for `monitoring/` configs.

### Mainnet deployment record

| | Token | Crowdsale | Payout |
|---|---|---|---|
| Contract ID | `CBTA6ERRJ6EA7PVESEACIANPNEJR7MG3H6AGX3B7D56NGSF5GUIC5YFO` | `CACJF7MJ4UME642TCKZEVC6XF7I4T3ZRHAUEFUGULMEK6IQ4G32ELERL` | `CAUQXHJAHF2PENVUHOKATGCC7UYUPJIYX62VTUUKAM7VRPBAJ5HQKTDJ` |
| WASM hash (sha256) | `a184b0399e8e1bfef68d28bcc65a07144752d344ceb4b2e2bdc2e617891b950d` | `70469cb976cabb293458cb6a067d3c2261e4f187c84235a9e59ad865846c2b4e` (upgraded 2026-12-07, tx `33beb59f…`) | `—` (fetch via `stellar contract fetch`) |
| Deploy tx | [`05d6930c…5905944`](https://stellar.expert/explorer/public/tx/281661258034003968#281661258034003969) | [`42af77c5…a58ae1`](https://stellar.expert/explorer/public/tx/281878226896535552#281878226896535553) | `ce6aee6c…` |
| Deployed | 2026-11-20 13:55 UTC | 2026-11-23 12:04 UTC | 2026-12-08 |

> Superseded: the crowdsale originally ran wasm `edcb88e4…c89f40` until the
> 2026-12-07 upgrade; the original payout `CDB4A75Y…` (wasm `1563a016…f60543`,
> deployed 2026-11-23, tx `255f76e4…`) is deprecated — it carried a
> misconfigured `base_token` (an account instead of `CBTA6ERR…`).

- **Source commit:** [`f313245`](https://github.com/SimplyTokenized/soroban-smart-contracts/commit/f31324587c177af4cefa3d6ee06879b437d9943f)
  (`f31324587c177af4cefa3d6ee06879b437d9943f`) — soroban-sdk 28.0.0, built with
  Stellar CLI 30.0.1 / rustc 1.97.1 (per the WASM's embedded `contractmetav0`).
  WASM builds are toolchain-sensitive, so rebuilding at this commit produces a
  functionally identical but byte-different WASM — verify upgrades by `version()`
  and the announced wasm hash, per `GOVERNANCE.md` §5.
- **Contract owners (per-contract multisigs, 5 signers × weight 1,
  thresholds low=1 / med=3 / high=4, master key disabled):**
  token `GCO34YATO6FGAEOVWJGMHJAZG7R2SXHN22LH7625T7Z3GVEN4WZYGZVD`,
  crowdsale `GCJKT5WMXSMOCK523D65OAWE5JCTIKGMSKTDFHWOUONK54N7ZFV6WQ46`,
  payout `GCRGUYFQHKL2ZRMFR2KXHKJ4AEE3T3LUDYH2VDM6SJNOJMYQVA324L4D`.
  See the "Deployed ownership" table in `GOVERNANCE.md`.
- **Minting:** delegated by the token owner to a dedicated operations wallet
  `GCDLACSC6JTUVN34DRHCL5QJULJLK2H6RHPK5YUB65ME5KLYZEESGP57` (minter role).
  The deployer `GAB4H32…` no longer holds any privileged role.
- **Treasury (crowdsale):** `GDRG72SAEUQHSV72FPQBLQE2XNI2V5Y5NHVMQ4NBU3446HGD73EZUY4U`
- **Token parameters:** name `Test_stellar`, symbol `TSTSTLR`, decimals `8`,
  minting cap `50,000,000,000,000` base units (= 500,000 tokens), deployed with
  `whitelist_required = true`.
- **Payout redeployed 2026-12-08:** the original payout (`CDB4A75Y…`) had
  `base_token` set to an account instead of the token contract. The current
  instance `CAUQXHJAHF2PENVUHOKATGCC7UYUPJIYX62VTUUKAM7VRPBAJ5HQKTDJ` was
  deployed directly to the payout multisig with `base_token = CBTA6ERR…`
  (tx `ce6aee6c…`). The old instance is deprecated — do not create
  distributions on it.
- **Crowdsale upgraded 2026-12-07:** tx `33beb59f…` installed wasm
  `70469cb976cabb293458cb6a067d3c2261e4f187c84235a9e59ad865846c2b4e`
  (removes `set_test_mode`/`is_test_mode`). A further upgrade carrying the
  December security-audit fixes is in preparation — record its wasm hash
  here once it lands.
- **Verification:** each ID/hash above is the actual on-chain executable — check
  with `stellar contract fetch --id <CONTRACT_ID> --network mainnet` and compare
  `sha256`, or read `get_owner` / `base_token` / `token_contract` views.
  No `source_repo`/`home_domain` WASM metadata (SEP-55) is embedded in this
  deployment — see `.github/workflows/release.yml` for the attestation flow
  used from the next release build onward.

## CLI (`stellar` CLI)

All write calls need `--source <identity>` and `--network <net>`; view calls can
be submitted read-only with `--is-view` (or just omit signing since simulation
suffices for reads).

### Token

```bash
# Mint (must be called by a minter; owner is a minter by default)
stellar contract invoke --id $TOKEN --source owner --network testnet -- \
  mint --caller $OWNER --to $RECIPIENT --amount 1000000000

# Register the crowdsale as a minter (required before any buy)
stellar contract invoke --id $TOKEN --source owner --network testnet -- \
  set_minter --account $CROWDSALE --enabled true

# Read balance
stellar contract invoke --id $TOKEN --network testnet --is-view -- \
  balance --id $ACCOUNT
```

### Crowdsale

```bash
# Open a sale (timestamps are unix seconds; caps/price in token smallest units)
stellar contract invoke --id $CROWDSALE --source owner --network testnet -- \
  open_sale \
  --start_time 1730000000 --end_time 1737504000 \
  --price_numerator 10 --price_denominator 1 \
  --global_cap 10000000000000 --min_tokens_received 0

# Enable a payment asset (SEP-41 token contract id)
stellar contract invoke --id $CROWDSALE --source owner --network testnet -- \
  support_asset --asset_contract $USDC_CONTRACT --enabled true

# Buy (called by the buyer; buyer must authorize both this call and, implicitly,
# the stablecoin transfer the contract performs on their behalf)
stellar contract invoke --id $CROWDSALE --source buyer --network testnet -- \
  buy --buyer $BUYER --asset_contract $USDC_CONTRACT --amount 5000000

# Quote (returns 0 on any pricing failure)
stellar contract invoke --id $CROWDSALE --network testnet --is-view -- \
  calculate_tokens --asset_contract $USDC_CONTRACT --payment_amount 5000000
```

### Payout

```bash
# Create a proportional distribution (returns the new distribution id)
stellar contract invoke --id $PAYOUT --source owner --network testnet -- \
  create_distribution --snapshot_ledger 550000 --payout_token $PAYOUT_TOKEN

# Seed investors (≤30 per call; methods: claim | automatic | bank)
stellar contract invoke --id $PAYOUT --source owner --network testnet -- \
  set_investor_balances --distribution_id 1 \
  --investors '["G...","G..."]' --balances '[1000, 2000]' \
  --methods '[{"claim": null}, {"automatic": null}]'

# Set the intended total (Setup only) and finalize the snapshot — the
# expected_total must equal the recorded snapshot total (M-01)
stellar contract invoke --id $PAYOUT --source owner --network testnet -- \
  set_total_distribution_amount --distribution_id 1 --amount 3000000
stellar contract invoke --id $PAYOUT --source owner --network testnet -- \
  finalize_snapshot --distribution_id 1 --expected_total 3000

# Fund the distribution pool (owner calls; funder co-signs). Funding must
# cover the on-chain (claim+automatic) share before the Payout transition.
stellar contract invoke --id $PAYOUT --source owner --network testnet -- \
  fund_payout_token --funder $FUNDER --distribution_id 1 \
  --amount 3000000 --token $PAYOUT_TOKEN

# Advance the state machine — compute is paginated (≤60 investors per call;
# repeat until is_amounts_finalized)
stellar contract invoke --id $PAYOUT --source owner --network testnet -- \
  advance_distribution_state --distribution_id 1 --new_state '{"compute": null}'
stellar contract invoke --id $PAYOUT --source owner --network testnet -- \
  compute_payout_amounts --distribution_id 1 --count 60
stellar contract invoke --id $PAYOUT --source owner --network testnet -- \
  advance_distribution_state --distribution_id 1 --new_state '{"payout": null}'

# Investor claims
stellar contract invoke --id $PAYOUT --source investor --network testnet -- \
  claim_payout --investor $INVESTOR --distribution_id 1
```

Enum/struct arguments use the CLI's JSON-ish `{"variant": value}` syntax for
enums; run `stellar contract invoke ... --help` or generate bindings
(`stellar contract bindings json|typescript`) for exact forms on your CLI version.

## TypeScript SDK

Generate typed bindings — the safest way to get argument encodings right:

```bash
stellar contract bindings typescript \
  --contract-id $TOKEN --network testnet --output-dir ./bindings/token
```

```ts
import { Contract, Networks, rpc, TransactionBuilder } from "@stellar/stellar-sdk";

const server = new rpc.Server("https://soroban-testnet.stellar.org");
const token = new Contract(TOKEN_ID);

// Read
const balance = await server.simulateTransaction(
  new TransactionBuilder(account, { fee: "100", networkPassphrase: Networks.TESTNET })
    .addOperation(token.call("balance", /* ScVal args */))
    .setTimeout(30).build()
);

// Or, with generated bindings:
// import { Client } from "./bindings/token";
// const client = await Client(...); await client.transfer({...});
```

## Event Surface (for indexers)

Each contract doc has a complete event index. Key monitoring/indexing notes:

- **Topics are `Symbol`s**, first topic = event name; addresses/distribution ids
  appear as subsequent topics, payloads in event data.
- **Duplicate-topic events exist:** token `transfer`/`burn` emit both an OZ
  `Base` event and a contract event with the same first topic; crowdsale
  `pause`/`unpause` emit `paused`/`unpaused` twice (empty payload + timestamp).
  Indexers should treat `(contract_id, topic0)` as non-unique within a tx.
- **`payout_marked_as_paid` is emitted for both Automatic transfers and Bank
  marks** — since the audit fix (I-01) both carry the investor's recorded
  entitlement; distinguish the method via the investor's payout preference.
- **Events are emitted via `publish()`**, not declared as SEP-48 `contractevent`
  types — meaning event-name matching in external monitors must key off the first
  topic symbol, and named-parameter access is unavailable (use indexed params).

## Failure Semantics

Contracts reject with `panic!(message)` — surfaced by RPC as contract errors
with the message string in diagnostics. There is **no** structured `contracterror`
enum; error identification is by message text (each API table lists panic
messages). Failed transactions still consume fees; simulation via `stellar
contract invoke`/`simulateTransaction` previews errors without cost.

## Common Pitfalls

- **`buy` fails with "Caller does not have minter role"** — the crowdsale contract
  was never registered via `token.set_minter`.
- **Double whitelists** — when `whitelist_required` is on at both layers, a buyer
  needs entry in the crowdsale whitelist *and* the token whitelist (and the token
  whitelist checks `from`, `to`, `spender` on transfers).
- **Stale oracle** — Reflector feeds update periodically; a `buy` reverts if the
  last price is > 3600 s old. Alert on a run of `buy` failures (see monitoring).
- **`calculate_tokens` == `buy` pricing** — both share the same code path and
  price the raw payment amount in the asset's base units. Quotes always match
  executed amounts. (`calculate_tokens` still returns `0` instead of panicking
  on pricing failures.)
- **Batch sizes** — per-operation limits (revert beyond): investor
  registration ≤ 30/call, **removals (balance set to 0) ≤ 20/call**,
  proportional compute ≤ 60/call (call repeatedly, the cursor persists),
  automatic distribution ≤ 30/call, mark-paid ≤ 80/call, manual amounts
  ≤ 50/call.
- **Unclaimed payouts** — set a deadline with `set_payout_deadline` (Payout
  state only); the deadline must leave **≥ 7 days** of claim window from now,
  be at most **~1 year** ahead, and can only be moved *later*. After it passes
  the owner can `expire_payout` per investor so a single unresponsive claimer
  cannot block the Done transition.
- **De-whitelisted investors** — with `require_whitelist` on, a removed
  investor's Automatic payout is *skipped* by `batch_distribute_automatic`
  (`payout_skipped`, restorable if re-whitelisted); the owner resolves them
  permanently with `forfeit_payout` (amount stays in the pool for
  `withdraw_unclaimed`); a Claim investor is rejected at claim and resolves
  via `expire_payout`.
- **Upgrading the payout contract** — v2+ rejects distributions created before
  the upgrade that are still open ("Pre-v2 distribution cannot continue under
  v2"). Upgrade only when every distribution is `Done` — the legacy `Done`
  pool remains recoverable via `withdraw_unclaimed`.
- **Record archival (L-06)** — mutating calls renew the records they touch;
  per-investor records that no call touches can still age out on a dormant
  distribution. Run the permissionless `extend_distribution_ttl(id, cursor,
  count)` (≤20 investors/call) periodically on live distributions, or
  `stellar contract extend` as a blunt alternative.
- **Persistent storage archival** — untouched persistent entries can archive after
  the TTL (~1M ledgers minimum on these keys). See `docs/DEPLOYMENT.md#state-archival`.
