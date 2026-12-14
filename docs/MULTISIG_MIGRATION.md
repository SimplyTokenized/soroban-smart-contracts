# Multisig Ownership Migration — Operator Runbook

Step-by-step procedure to move contract ownership + upgrade authority from the
single-signature deployer to per-contract multisig owner accounts, and to
redeploy the payout contract with the corrected `base_token`. Executes the
open items O1/O2 in `docs/governance-log.md`.

**Where this runs:** on the system that holds the deployer secret key
(`GAB4H32S6QSXQMER33DUL6CFTBXX67ZLNKYL6K7JBMEDYU6SHQKFCVH3`) and the signer
keys — not in CI. Record every tx hash into `docs/governance-log.md` as you go.

## 0. Setup

```bash
export STELLAR_RPC_URL=https://mainnet.sorobanrpc.com
export STELLAR_NETWORK_PASSPHRASE="Public Global Stellar Network ; September 2015"

# Deployed contracts (see docs/INTEGRATION.md)
export TOKEN=CBTA6ERRJ6EA7PVESEACIANPNEJR7MG3H6AGX3B7D56NGSF5GUIC5YFO
export CROWDSALE=CACJF7MJ4UME642TCKZEVC6XF7I4T3ZRHAUEFUGULMEK6IQ4G32ELERL
export PAYOUT_OLD=CDB4A75YTXE6MGSO7Z4F4URQSEQCRYIPJSIUGE4Q5XBBYR5IHUCHPRHQ
export DEPLOYER=GAB4H32S6QSXQMER33DUL6CFTBXX67ZLNKYL6K7JBMEDYU6SHQKFCVH3

# Signer public keys (5 per owner account; may be the same set on all three)
export SIG1=G…  SIG2=G…  SIG3=G…  SIG4=G…  SIG5=G…

# stellar CLI ≥ 25; add the deployer secret as an identity named `deployer`
# (or pass the S… key directly to --source)
```

## 1. Create the three owner accounts

The creation seed is disposable — `masterWeight` is set to 0 in step 2, so the
account is multisig-only from the start.

```bash
for NAME in token-owner crowdsale-owner payout-owner; do
  stellar keys generate $NAME            # keep or discard the seed; it will have weight 0
  stellar keys address $NAME             # → T_OWNER / C_OWNER / P_OWNER
done

export T_OWNER=G…  C_OWNER=G…  P_OWNER=G…

# Fund each with 2 XLM — the account pays fees for every future owner call.
for OWNER in $T_OWNER $C_OWNER $P_OWNER; do
  stellar tx new create-account --source deployer \
    --destination $OWNER --starting-balance 20000000
done
```

## 2. Configure multisig (per owner account)

GOVERNANCE.md target: **5 signers, weight 1; thresholds low=1 / med=3 / high=4;
masterWeight=0.** `require_auth` for owner functions is checked against the
medium threshold → 3-of-5 quorum; signer management needs 4-of-5.

Easiest path — [Stellar Lab](https://lab.stellar.org): one transaction on each
owner account containing 5× `setOptions` ops (add signer, weight 1) + 1×
`setOptions` op (`masterWeight: 0, low: 1, med: 3, high: 4`), signed by the
account's master key, submitted once.

CLI alternative — 6 single-op txs per account (each signed by the master key
while its weight is still 1):

```bash
for OWNER in $T_OWNER $C_OWNER $P_OWNER; do
  for S in $SIG1 $SIG2 $SIG3 $SIG4 $SIG5; do
    stellar tx new set-options --source $OWNER --signer $S --signer-weight 1
  done
  stellar tx new set-options --source $OWNER \
    --master-weight 0 --low-threshold 1 --med-threshold 3 --high-threshold 4
done
```

> Order matters: the threshold/masterWeight tx must be **last**, after the
> signers exist.

Verify each account:

```bash
for OWNER in $T_OWNER $C_OWNER $P_OWNER; do
  curl -s "https://horizon.stellar.org/accounts/$OWNER" | \
    jq '{signers: [.signers[]|{key,weight}], thresholds}'
done
```

## 3. Redeploy payout with the multisig owner and correct `base_token`

Reuses the already-on-chain WASM (`1563a016…` — same artifact as
`target/wasm32v1-none/release/payout.wasm`):

```bash
stellar contract deploy --wasm-hash 1563a016daa682c5d582e331715e9911e5fcfd3ee1ba10686349d6ad1ef60543 \
  --source deployer -- \
  __constructor --owner $P_OWNER --base_token $TOKEN --whitelist_required true
# → PAYOUT_NEW (record it)
export PAYOUT_NEW=C…

stellar contract invoke --id $PAYOUT_NEW --source deployer --send no -- base_token   # → $TOKEN
stellar contract invoke --id $PAYOUT_NEW --source deployer --send no -- get_owner    # → $P_OWNER
```

Freeze the broken instance (owner-gated, deployer still owns it — do this
**before** the ownership transfer while `GAB4H32` can still sign cheaply):

```bash
stellar contract invoke --id $PAYOUT_OLD --source deployer -- pause --caller $DEPLOYER
```

## 3b. Upgrade crowdsale (remove `set_test_mode`)

The deployed crowdsale WASM (`edcb88e4…`) still exposes `set_test_mode`/
`is_test_mode`. The current source removes them — build, upload, and upgrade
**while the deployer is still owner** (before the ownership transfer):

```bash
cd crowdsale && stellar contract build --meta source_repo=github:SimplyTokenized/soroban-smart-contracts
stellar contract upload --wasm ../target/wasm32v1-none/release/crowdsale.wasm --source deployer
# → prints new wasm hash → CROWDSALE_WASM_NEW
# (reference hash from the CI-28 build: 2255dbd3…; record YOUR upload's hash —
#  it becomes the documented hash in docs/INTEGRATION.md)

stellar contract invoke --id $CROWDSALE --source deployer -- \
  upgrade --new_wasm_hash <CROWDSALE_WASM_NEW> --operator $DEPLOYER

# Verify: the interface no longer contains test_mode
stellar contract info interface --id $CROWDSALE | grep -c test_mode   # → 0
```

> Prefer the release workflow's attested artifact (`.github/workflows/release.yml`,
> tag `v*`) for the upload — stellar.expert then shows verified source for the
> upgraded contract.

## 4. Transfer ownership — token + crowdsale

Two-step OZ `Ownable` transfer per contract. `live_until_ledger` = latest
ledger + ~201600 (~7 days) — check with
`curl -s -X POST $STELLAR_RPC_URL -d '{"jsonrpc":"2.0","id":1,"method":"getLatestLedger"}'`.

```bash
export DEADLINE=<latest_ledger + 201600>

stellar contract invoke --id $TOKEN --source deployer -- \
  transfer_ownership --new_owner $T_OWNER --live_until_ledger $DEADLINE

stellar contract invoke --id $CROWDSALE --source deployer -- \
  transfer_ownership --new_owner $C_OWNER --live_until_ledger $DEADLINE
```

## 5. Accept ownership (multisig signatures required)

`accept_ownership` needs the **new owner**'s auth. The owner multisig is used
as the transaction source account — ≥3 signer signatures on the envelope
satisfy `require_auth` directly.

```bash
# Build unsigned tx (source = owner multisig)
stellar contract invoke --id $TOKEN --source-account $T_OWNER --build-only -- accept_ownership > /tmp/accept_token.xdr

# Collect ≥3 signer signatures (same file, cumulative; or --sign-with-lab/ledger)
stellar tx sign --sign-with-key <SIG1> /tmp/accept_token.xdr > /tmp/accept_token.xdr
stellar tx sign --sign-with-key <SIG2> /tmp/accept_token.xdr > /tmp/accept_token.xdr
stellar tx sign --sign-with-key <SIG3> /tmp/accept_token.xdr > /tmp/accept_token.xdr

stellar tx send /tmp/accept_token.xdr
# repeat for $CROWDSALE / $C_OWNER
```

> If signers are on separate machines, pass the XDR file between them — each
> `stellar tx sign` appends one signature. Unsigned/partially-signed XDR is
> safe to share (it authorizes nothing on its own).

## 6. Revoke the deployer's residual privileges

`GAB4H32` keeps a minter role + whitelist entry from the constructor (stored
by address — not affected by the ownership transfer). Revoke both, multisig-signed
same as step 5:

```bash
stellar contract invoke --id $TOKEN --source-account $T_OWNER --build-only -- \
  set_minter --account $DEPLOYER --enabled false   > /tmp/rm_minter.xdr   # sign ≥3, send
stellar contract invoke --id $TOKEN --source-account $T_OWNER --build-only -- \
  set_whitelist --account $DEPLOYER --whitelisted false > /tmp/rm_wl.xdr  # sign ≥3, send
```

Crowdsale's minter role stays (required for `buy`). If direct owner minting is
desired later, `set_minter --account $T_OWNER --enabled true` — deferrable.

## 6b. Demonstrate the payout flow (reviewer evidence)

Prove the redeployed payout works end-to-end with a minimal real distribution.
Uses `$TOKEN` (TSTSTLR) as the payout asset and one of the known token holders
(`GBEXKTWQ…`, `GAYSZ4YK…`, `GDWV33BD…`) as investor/funder — the snapshot reads
their on-chain balance via the now-correct `base_token`. Every owner call is
multisig-signed exactly as in §5 (build `--build-only` → `tx sign` ×3 →
`tx send`); funder/investor calls are signed by the respective account.

```bash
export INVESTOR=GBEXKTWQDMCZFTIMMUT6PCX5JFDTM7VG6IH56TWRY5UVHOVSXYRA4AZD  # holds TSTSTLR
export L=$(curl -s -X POST $STELLAR_RPC_URL \
  -d '{"jsonrpc":"2.0","id":1,"method":"getLatestLedger"}' | jq -r .result.sequence)
export AMT=1000000     # 0.01 TSTSTLR (8 decimals) — trivial demo amount

# Owner ops (P_OWNER multisig, ≥3 sigs each):
stellar contract invoke --id $PAYOUT_NEW --source-account $P_OWNER --build-only -- \
  add_to_whitelist --account $INVESTOR                       # required: whitelist_required=true
stellar contract invoke --id $PAYOUT_NEW --source-account $P_OWNER --build-only -- \
  create_distribution --snapshot_ledger $L --payout_token $TOKEN   # → returns distribution_id (1)
stellar contract invoke --id $PAYOUT_NEW --source-account $P_OWNER --build-only -- \
  take_onchain_snapshot --distribution_id 1 \
  --investors "[\"$INVESTOR\"]" --methods "[\"Claim\"]"
stellar contract invoke --id $PAYOUT_NEW --source-account $P_OWNER --build-only -- \
  set_total_distribution_amount --distribution_id 1 --amount $AMT
# Finalize the snapshot (M-01): expected_total must equal the recorded
# snapshot total — here just the investor's balance; verify it first with
# `get_distribution` (total_snapshot_balance field)
stellar contract invoke --id $PAYOUT_NEW --source-account $P_OWNER --build-only -- \
  finalize_snapshot --distribution_id 1 --expected_total <recorded_total>
stellar contract invoke --id $PAYOUT_NEW --source-account $P_OWNER --build-only -- \
  advance_distribution_state --distribution_id 1 --new_state Compute

# Fund — signed by whoever holds the payout token (investor OK):
stellar contract invoke --id $PAYOUT_NEW --source <investor-identity> -- \
  fund_payout_token --funder $INVESTOR --distribution_id 1 --amount $AMT --token $TOKEN

# Owner ops — compute is paginated (count ≤ 60 per call; repeat until
# is_amounts_finalized):
stellar contract invoke --id $PAYOUT_NEW --source-account $P_OWNER --build-only -- \
  compute_payout_amounts --distribution_id 1 --count 60
stellar contract invoke --id $PAYOUT_NEW --source-account $P_OWNER --build-only -- \
  advance_distribution_state --distribution_id 1 --new_state Payout

# Claim — signed by the investor:
stellar contract invoke --id $PAYOUT_NEW --source <investor-identity> -- \
  claim_payout --investor $INVESTOR --distribution_id 1
```

Record the tx hashes in `docs/governance-log.md` — the
`create_distribution`/`take_onchain_snapshot`/`fund`/`claim` hashes are the
"fund → claim flow on mainnet" evidence. Optionally
`advance_distribution_state --new_state Done` to close the distribution.

## 7. Verify

```bash
for C in $TOKEN $CROWDSALE $PAYOUT_NEW; do
  stellar contract invoke --id $C --source deployer --send no -- get_owner
done          # → T_OWNER / C_OWNER / P_OWNER
stellar contract invoke --id $PAYOUT_OLD --source deployer --send no -- paused   # → true
stellar contract invoke --id $TOKEN --source deployer --send no -- \
  is_minter --account $DEPLOYER                                                  # → false
```

## 8. Record & update the repo

- `docs/governance-log.md` — append every tx hash; close O1 (transfers done),
  O2 (payout redeployed), O3 (metadata kept as decided)
- `GOVERNANCE.md` "Deployed ownership" table — fill owner G-addresses, signer
  count (5), thresholds (1/3/4); this is the reviewer-facing signer config
- `docs/INTEGRATION.md` — new payout ID; note old payout paused/deprecated
- `monitoring/monitors/*_mainnet.json` — `payout_ops` and `failed_transactions`:
  swap `CDB4A75Y…` → `PAYOUT_NEW`; `admin_critical`: add `PAYOUT_NEW`
  (keep the old paused address — an `unpause` on it should still alert)
- Expected `admin_critical` P1 alerts for the transfer/accept/pause txs — the
  live-fire validation of the monitoring pipeline; note them in the log

## Notes & rollback

- `accept_ownership` after `live_until_ledger` → `InvalidLiveUntilLedger`;
  re-run step 4 with a fresh deadline.
- Envelope signatures must be the configured **signer** keys, not the owner
  account's (disabled) master key.
- Owner accounts need a positive XLM balance for fees — top up if any owner
  call fails with insufficient balance; monitor balances during operations.
- The old payout stays owned by `GAB4H32`, permanently paused — documented
  remnant, no action needed.
- `renounce_ownership` must **never** be called during this migration — it
  would permanently remove admin control. (Post-audit builds reject it
  outright; deployed code still allows it, so this is a process rule.)

## Post-migration operational notes (audit-informed)

- **Oracle assets stay manual until the H-01 fix is live.** Do not call
  `set_asset_oracle` for XLM or any volatile asset on the deployed crowdsale —
  the inverted-price bug underpays/overpays by ~66×. Keep USDC/EURC on
  `set_asset_rate` manual pricing until the audit-fixed WASM is uploaded and
  `version()` confirms it.
- **Manual minting** uses the dedicated ops wallet `GCDLACSC…` (minter role),
  not an owner call — a single-sig key is enough. Whitelist additions stay
  owner-gated (3-of-5): batch them, or consider a delegated whitelister role
  in a future upgrade if per-investor onboarding volume requires it.
- **Payout batch limits** (post-audit contract): investor registration ≤ 30,
  compute ≤ 60/call (persistent cursor — call repeatedly), automatic
  distribution ≤ 30, mark-paid ≤ 80, manual amounts ≤ 50.
- **TTL upkeep:** pre-fix deployments don't bump TTLs — schedule
  `stellar contract extend` on all three contracts before ~2027-03-20
  (earliest persistent-entry expiry). Post-audit builds self-extend on every
  mutating call.
