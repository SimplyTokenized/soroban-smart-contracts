# Integration Guide

How to interact with the deployed contracts: CLI examples, JS SDK snippets, the
event surface for indexers, and common pitfalls.

## Contract Addresses

| Contract | Testnet | Mainnet |
|---|---|---|
| Token | `CCZYATVMH7CQIDQPTZC3SMB23U4LUJGLQE2YBA7WRTBG3BTSS4M2JK6I` | `CBTA6ERRJ6EA7PVESEACIANPNEJR7MG3H6AGX3B7D56NGSF5GUIC5YFO` |
| Crowdsale | `CBVJ2GDONNJ2TOGNLRX2PSYUGZ7K3IGXUIVX6DXCZBUU6JCKLHED5HBI` | `CACJF7MJ4UME642TCKZEVC6XF7I4T3ZRHAUEFUGULMEK6IQ4G32ELERL` |
| Payout | `CC62LVINRJCL5EXVESSDJXTCOXA4RKWLLNRU255IPWBQTB6UNT24LRAG` | `CDB4A75YTXE6MGSO7Z4F4URQSEQCRYIPJSIUGE4Q5XBBYR5IHUCHPRHQ` |

> Keep this table current — it is the single source of truth for integrators and
> for `monitoring/` configs.

### Mainnet deployment record

| | Token | Crowdsale | Payout |
|---|---|---|---|
| Contract ID | `CBTA6ERRJ6EA7PVESEACIANPNEJR7MG3H6AGX3B7D56NGSF5GUIC5YFO` | `CACJF7MJ4UME642TCKZEVC6XF7I4T3ZRHAUEFUGULMEK6IQ4G32ELERL` | `CDB4A75YTXE6MGSO7Z4F4URQSEQCRYIPJSIUGE4Q5XBBYR5IHUCHPRHQ` |
| WASM hash (sha256) | `a184b0399e8e1bfef68d28bcc65a07144752d344ceb4b2e2bdc2e617891b950d` | `edcb88e4dff748045d502dd3b29dfe80bf14a446792f901a5390ba930ac89f40` | `1563a016daa682c5d582e331715e9911e5fcfd3ee1ba10686349d6ad1ef60543` |
| Deploy tx | [`05d6930c…5905944`](https://stellar.expert/explorer/public/tx/281661258034003968#281661258034003969) | [`42af77c5…a58ae1`](https://stellar.expert/explorer/public/tx/281878226896535552#281878226896535553) | [`255f76e4…a903ff`](https://stellar.expert/explorer/public/tx/281881233374138368#281881233374138369) |
| Deployed | 2026-11-20 13:55 UTC | 2026-11-23 12:04 UTC | 2026-11-23 13:03 UTC |

- **Source commit:** [`f313245`](https://github.com/SimplyTokenized/soroban-smart-contracts/commit/f31324587c177af4cefa3d6ee06879b437d9943f)
  (`f31324587c177af4cefa3d6ee06879b437d9943f`) — soroban-sdk 28.0.0, built with
  Stellar CLI 30.0.1 / rustc 1.97.1 (per the WASM's embedded `contractmetav0`).
  WASM builds are toolchain-sensitive, so rebuilding at this commit produces a
  functionally identical but byte-different WASM — verify upgrades by `version()`
  and the announced wasm hash, per `GOVERNANCE.md` §5.
- **Contract owner (all three):** `GAB4H32S6QSXQMER33DUL6CFTBXX67ZLNKYL6K7JBMEDYU6SHQKFCVH3`
  — currently a single-signature account. Migration to the multisig owner
  described in `GOVERNANCE.md` is tracked in `docs/governance-log.md`.
- **Treasury (crowdsale):** `GDRG72SAEUQHSV72FPQBLQE2XNI2V5Y5NHVMQ4NBU3446HGD73EZUY4U`
- **Token parameters:** name `Test_stellar`, symbol `TSTSTLR`, decimals `8`,
  minting cap `50,000,000,000,000` base units (= 500,000 tokens), deployed with
  `whitelist_required = true`.
- **Known issue — payout `base_token`:** the payout contract was deployed with
  `base_token` set to the owner account (`GAB4H32…`) instead of the token
  contract (`CBTA6ERR…`). `base_token` is constructor-set with no setter, so
  `take_onchain_snapshot` / balance-dependent distribution paths will fail.
  Remediation = redeploy with correct `base_token` directly to the payout
  multisig — see `docs/MULTISIG_MIGRATION.md` §3; update this table's payout
  row once the new instance is live. Do not create distributions until resolved.
- **Pending upgrade — crowdsale:** the deployed WASM still contains
  `set_test_mode`/`is_test_mode`. They are removed in the current source
  (post-T1 remediation); an owner-signed `upgrade()` is scheduled in
  `docs/MULTISIG_MIGRATION.md` — record the new wasm hash in this table and
  `docs/governance-log.md` once it lands.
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

# Seed investors (≤200 per call; methods: claim | automatic | bank)
stellar contract invoke --id $PAYOUT --source owner --network testnet -- \
  set_investor_balances --distribution_id 1 \
  --investors '["G...","G..."]' --balances '[1000, 2000]' \
  --methods '[{"claim": null}, {"automatic": null}]'

# Fund the distribution pool (owner calls; funder co-signs)
stellar contract invoke --id $PAYOUT --source owner --network testnet -- \
  fund_payout_token --funder $FUNDER --distribution_id 1 \
  --amount 3000000 --token $PAYOUT_TOKEN

# Advance the state machine
stellar contract invoke --id $PAYOUT --source owner --network testnet -- \
  advance_distribution_state --distribution_id 1 --new_state '{"compute": null}'
stellar contract invoke --id $PAYOUT --source owner --network testnet -- \
  compute_payout_amounts --distribution_id 1 --total_payout_amount 3000000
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
- **`payout_marked_as_paid` is emitted for both Automatic transfers (real amount)
  and Bank marks (`amount = 0`)** — distinguish by the investor's payout method.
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
- **Batch size** — payout investor batches > 200 entries revert; chunk client-side.
- **Persistent storage archival** — untouched persistent entries can archive after
  the TTL (~1M ledgers minimum on these keys). See `docs/DEPLOYMENT.md#state-archival`.
