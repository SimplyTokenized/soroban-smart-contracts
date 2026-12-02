# Governance Log

Tracked record of privileged actions and open governance items, per
`GOVERNANCE.md` §4 step 6. Each entry links proposal/announcement and the
executed transaction hash so reviewers can verify on-chain.

## Mainnet deployment record (2026-11)

All three contracts deployed from source commit
[`f313245`](https://github.com/SimplyTokenized/soroban-smart-contracts/commit/f31324587c177af4cefa3d6ee06879b437d9943f)
by account `GAB4H32S6QSXQMER33DUL6CFTBXX67ZLNKYL6K7JBMEDYU6SHQKFCVH3`
(currently the contract owner on all three — see open item O1).

| Date (UTC) | Action | Contract / args | Tx |
|---|---|---|---|
| 2026-11-20 13:55 | `create_contract_v2` | Token — owner `GAB4H32…`, cap `50,000,000,000,000`, name `Test_stellar`, symbol `TSTSTLR`, decimals `8`, `whitelist_required=true` → `CBTA6ERRJ6EA7PVESEACIANPNEJR7MG3H6AGX3B7D56NGSF5GUIC5YFO`, wasm `a184b039…1b950d` | [`05d6930c…905944`](https://stellar.expert/explorer/public/tx/281661258034003968#281661258034003969) |
| 2026-11-23 12:04 | `create_contract_v2` | Crowdsale — owner `GAB4H32…`, token `CBTA6ERR…`, treasury `GDRG72SA…`, `whitelist_required=true` → `CACJF7MJ4UME642TCKZEVC6XF7I4T3ZRHAUEFUGULMEK6IQ4G32ELERL`, wasm `edcb88e4…c89f40` | [`42af77c5…a58ae1`](https://stellar.expert/explorer/public/tx/281878226896535552#281878226896535553) |
| 2026-11-23 13:03 | `create_contract_v2` | Payout — owner `GAB4H32…`, `base_token` `GAB4H32…` (see O2), `whitelist_required=true` → `CDB4A75YTXE6MGSO7Z4F4URQSEQCRYIPJSIUGE4Q5XBBYR5IHUCHPRHQ`, wasm `1563a016…f60543` | [`255f76e4…a903ff`](https://stellar.expert/explorer/public/tx/281881233374138368#281881233374138369) |
| 2026-11-23–24 | `set_whitelist` + `mint` | Owner whitelisted and minted to three investor accounts for verification (`GBEXKTWQ…`, `GAYSZ4YK…`, `GDWV33BD…`); supply now `48,200,000,000` base units | txs linked in the D3 submission |

## Open items

| # | Item | Status | Notes |
|---|---|---|---|
| O1 | **Migrate contract ownership to multisig** | open — in progress | Per-contract multisig owners decided (5 signers, med=3 / high=4, `masterWeight=0`). Execution procedure: `docs/MULTISIG_MIGRATION.md`. Record the tx hashes and the resulting signer config in the GOVERNANCE.md "Deployed ownership" table and below. |
| O2 | **Payout `base_token` misconfiguration** | open — redeploy chosen | Deployed `base_token = GAB4H32…` (an account), should be the token contract `CBTA6ERR…`. Remediation = redeploy payout with correct args **and** the multisig owner in one step (see `docs/MULTISIG_MIGRATION.md` §3); old instance to be paused. New contract ID must be reflected in `docs/INTEGRATION.md` + `monitoring/monitors/*_mainnet.json`. Do **not** call `create_distribution` until resolved. |
| O3 | **Token metadata is test values** | closed — keep as-is | Deployed name `Test_stellar` / symbol `TSTSTLR` / decimals `8` are immutable (no metadata setter). Decision: keep; no token redeploy. |
| O6 | **Crowdsale `set_test_mode` removal + mainnet upgrade** | open — code done | `set_test_mode`/`is_test_mode`/`test_mode` storage key removed from source (T1 remediation); `buy` now always performs the real transfer + mint. Upload + owner-signed `upgrade()` on the mainnet crowdsale per `docs/MULTISIG_MIGRATION.md` §3b — record the new wasm hash in `docs/INTEGRATION.md`. |
| O7 | **Payout fund→claim demo on mainnet** | open | After payout redeploy (O2): run a minimal real distribution — create → on-chain snapshot → fund → compute → payout → `claim_payout` — and record tx hashes as reviewer evidence. Procedure: `docs/MULTISIG_MIGRATION.md` §6b. |
| O4 | **Monitoring go-live (mainnet)** | open | `monitoring/monitors/*_mainnet.json` carry the real contract IDs and function signatures matching the deployed SDK-28 spec (the testnet configs intentionally match the older pre-migration testnet contracts — do not sync signatures across networks). Start `openzeppelin-monitor` + Gatus with real `APP_URL`/`API_URL` before the 30-day uptime window begins; export uptime evidence at day 30 (`docs/MONITORING.md`). |
| O5 | **SEP-55 build attestation** | open | `.github/workflows/release.yml` added for attested release builds. Deployed WASMs carry no `source_repo` metadata, so verified-source display applies from the next build/deploy onward (new wasm hash). |

## Executed governance actions (post-deployment)

| Date (UTC) | Action | Contract | Tx | Recorded by |
|---|---|---|---|---|
| _(pending O6)_ `upgrade` — crowdsale (remove `set_test_mode`) | | | | |
| _(pending O1)_ `transfer_ownership` + `accept_ownership` — token | | | | |
| _(pending O1)_ `transfer_ownership` + `accept_ownership` — crowdsale | | | | |
| _(pending O1)_ `transfer_ownership` + `accept_ownership` — payout | | | | |

> Append rows here for every privileged call per `GOVERNANCE.md` §4: proposal
> reference, exact arguments, tx hash, executor, and the monitor alert that
> confirmed it.
