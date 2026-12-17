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
| O1 | **Migrate contract ownership to multisig** | closed — done | All three contracts owned by per-contract multisigs (5 signers × weight 1, thresholds 1/3/4, master key weight 0). See the executed-actions table and the GOVERNANCE.md "Deployed ownership" table. Deployer `GAB4H32…` retains no privileged role; minting delegated to ops wallet `GCDLACSC…`. |
| O2 | **Payout `base_token` misconfiguration** | closed — redeployed | New payout `CAUQXHJAHF2PENVUHOKATGCC7UYUPJIYX62VTUUKAM7VRPBAJ5HQKTDJ` deployed 2026-12-08 (tx `ce6aee6c…`) with `base_token = CBTA6ERR…` and owner `GCRGUYFQ…`. Old `CDB4A75Y…` deprecated. Docs + monitors updated. |
| O3 | **Token metadata is test values** | closed — keep as-is | Deployed name `Test_stellar` / symbol `TSTSTLR` / decimals `8` are immutable (no metadata setter). Decision: keep; no token redeploy. |
| O6 | **Crowdsale `set_test_mode` removal + mainnet upgrade** | closed — superseded | Upgrade executed 2026-12-07 (tx `33beb59f…`), wasm `70469cb9…` (operator's build, no `source_repo` meta — flagged by the Dec-8 audit). Superseded by the audit-fix build in O8. |
| O7 | **Payout fund→claim demo on mainnet** | closed | Distribution 1 on the new payout reached `Done`; a full lifecycle was exercised. Recorded as reviewer evidence in the table below. |
| O8 | **Security-audit fixes (3H/2M/16L/4I) — deploy** | open — code done | December 2026 audit of `5331c0c` (`docs/audits/`): oracle formula inversion (H-01), bank-share underpayment (H-02), unbounded loops (H-03), snapshot double-count (M-01), batch DoS + claim deadlock (M-02), plus bundled lows. Fixed in source (contracts v2); regression tests added from the auditor's PoCs. Reference release-build hashes (local `wasm32v1-none`, sha256): token `854c8e35…`, crowdsale `fabe4dbc…`, payout `1ff9ad4c…` — the attested CI build may differ byte-wise; verify by `version() == 2` on-chain. Pending: attested rebuild + owner-signed upgrades — all now 3-of-5 multisig ops. **Do not enable the XLM/volatile-asset oracle path until the H-01 fix is live** — keep USDC/EURC on manual `set_asset_rate`. |
| O11 | **Audit v1.1 fix-review round (6 new FR findings + L-06 re-opened)** | open — code done | Auditor's v1.1 review of `2d72dd1` confirmed the 3 Highs + M-02 fixed but re-opened L-06 (records, not just the instance, need TTL renewal) and reported FR-01…FR-07 incl. FR-04 Medium (zero-amount Bank mark closing `Done` unpaid). v3 commit fixes all of them: per-record TTL renewal to max, `extend_distribution_ttl` maintenance fn, deadline ≥ 7-day claim window + monotonic-later, `SnapshotFinalized` cleared on **every** investor-write path (single `set_investor_balance` included — the differential model caught the bypass), `finalize_snapshot` rejects empty Proportional snapshot / missing total (Manual mode exempt — pays from per-investor amounts), pre-v2 distributions frozen under v2 (FR-06 guard), removal batches ≤ 20, L-16 forfeit semantics (product decision: de-whitelist = ineligible), `get_required_funding_amount` in I256. `CONTRACT_VERSION` → 3 on all three (`version() == 3` distinguishes the re-reviewed build on-chain). Also wires the **entire** fix-review PoC package as regression tests (auth matrix, TTL mainnet-settings, live→v3 upgrade, live config/oracle replay, invariant models, resource limits). Price decision: **0.5 tokens/USDC** (rate 1/2 per asset + `set_asset_manual` USDC at upgrade). Pending: auditor re-review → attested rebuild → owner-signed upgrades. |
| O12 | **Audit final-review round (FR-05/FR-01 partials + FR-08/FR-09, all Low)** | open — code done | Auditor's review of `8a48aea` confirmed FR-02/04/06/07 + L-06 + L-10 fixed and cleared the **token and crowdsale for upgrade** (hashes sent for build verification; §11.1 rate-reset runbook applies). Four remaining Low payout items fixed in the follow-up commit: Setup→Compute re-checks snapshot > 0 and total > 0 (FR-05: total could be zeroed after finalize), `set_payout_deadline` is Payout-only (FR-01: a Compute-time deadline could lapse before claims) and capped at ~1 yr (FR-09: monotonic-later made a far-future typo uncorrectable), and automatic batches *skip* non-whitelisted investors (restorable) while `forfeit_payout` resolves one named investor explicitly (FR-08 — replaces automatic forfeit). I-04 doc errors corrected (18 dp → sale decimals; manual batch 50; token TTL constants; oracle example/`Asset` + External-Currencies label). **Build hashes (final-review commit, rustc 1.97.1 + stellar-cli 30.0.1 — toolchain parity with the auditor proven byte-for-byte on the v2 build):** token `5577b3d1…`, crowdsale `3ce4b1cd…`, payout `e5e87596…`. Pending: auditor re-review → payout upgrade. |
| O4 | **Monitoring go-live (mainnet)** | open | `monitoring/monitors/*_mainnet.json` updated for the new payout ID and post-audit function signatures. Start `openzeppelin-monitor` + Gatus with real `APP_URL`/`API_URL` before the 30-day uptime window begins; export uptime evidence at day 30 (`docs/MONITORING.md`). |
| O5 | **SEP-55 build attestation** | open | `.github/workflows/release.yml` added for attested release builds. The crowdsale wasm `70469cb9…` carries no `source_repo` metadata; verified-source display applies from the audit-fix build onward. |
| O9 | **Treasury trustlines + buyer whitelist for sale** | open — operator-side | Dec-8 audit deployment observations: nobody can buy yet — the treasury lacks USDC/EURC trustlines (D-01) and no buyer is whitelisted (D-06). Operator action; after both, run one small test purchase. Whitelisting is now a 3-of-5 owner op (or delegate a whitelister role later). |
| O10 | **Persistent-state TTL upkeep** | open — recurring | Post-audit builds bump instance + persistent TTLs on every mutating call (L-06), but pre-fix deployments' entries still decay. Schedule `stellar contract extend` on all three contracts before ~2027-03-20. |

## Executed governance actions (post-deployment)

| Date (UTC) | Action | Contract | Tx | Recorded by |
|---|---|---|---|---|
| 2026-12-05 | Owner accounts created + funded (2 XLM each), then `setOptions`: 5 signers × weight 1, thresholds 1/3/4, `masterWeight=0` — `GCO34YAT…` (token), `GCJKT5WM…` (crowdsale), `GCRGUYFQ…` (payout) | owner accounts | setOptions txs (see Horizon `/accounts/<owner>`) | Suportra |
| 2026-12-07 | `upgrade` — crowdsale (removes `set_test_mode`), wasm `70469cb9…` | `CACJF7MJ…` | `33beb59f…` | Suportra |
| 2026-12-07 | `transfer_ownership` + `accept_ownership` — token → `GCO34YAT…` | `CBTA6ERR…` | — | Suportra |
| 2026-12-08 | `create_contract_v2` — payout redeploy → `CAUQXHJA…`, owner `GCRGUYFQ…`, `base_token = CBTA6ERR…` | payout | `ce6aee6c…` | Suportra |
| 2026-12 | `transfer_ownership` + `accept_ownership` — crowdsale → `GCJKT5WM…` | `CACJF7MJ…` | — | Suportra |
| 2026-12 | Distribution 1 created → funded → computed → paid → `Done` (new payout lifecycle demo, O7) | `CAUQXHJA…` | — | Suportra |
| 2026-12-11 | `set_minter(GAB4H32…, true)` — interim ops grant (superseded below) | `CBTA6ERR…` | `2b3d5d99…` (ledger 65933946) | Suportra |
| 2026-12-14 | `set_minter(GCDLACSC…, true)` — dedicated mint ops wallet | `CBTA6ERR…` | `a3e51577…` (ledger 65986096) | Suportra |
| 2026-12-14 | `mint` via ops wallet (smoke test) | `CBTA6ERR…` | `e006de16…` | Suportra |
| 2026-12-14 | `set_minter(GAB4H32…, false)` — deployer minter role revoked | `CBTA6ERR…` | `118ed178…` (ledger 65986183) | Suportra |

> Append rows here for every privileged call per `GOVERNANCE.md` §4: proposal
> reference, exact arguments, tx hash, executor, and the monitor alert that
> confirmed it.
