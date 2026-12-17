//! Fix review, H-03: per-transaction resources of the v2 payout (commit 2d72dd1) at its batch caps,
//! measured on the Wasm built by stellar-cli 30.0.1 (Rust 1.97.1), against mainnet per-transaction limits.
//! Worst cases included: removals and method changes, Manual mode with amounts already set, the real
//! token as base token, classic G-account recipients with trustlines, whitelist on.
//! Put the CLI-built Wasm in target-cli/ (token.wasm, payout.wasm) and copy this file to crowdsale/tests/.
extern crate std;
use soroban_sdk::{testutils::{Address as _, EnvTestConfig}, token, xdr, Address, Env, String, TryFromVal, Vec};
use std::{println, rc::Rc, vec::Vec as SV};

mod po { soroban_sdk::contractimport!(file = "tests/wasm/v2/payout.wasm"); }
mod tk { soroban_sdk::contractimport!(file = "tests/wasm/v2/token.wasm"); }
use po::{Client, DistributionMode as Mode, DistributionState as St, PayoutMethod as Pm};

const L_INSN: i64 = 400_000_000; const L_MEM: i64 = 41_943_040; const L_FP: u32 = 400; const L_WE: u32 = 200;
const L_WB: u32 = 132_096; const L_DE: u32 = 200; const L_DB: u32 = 200_000; const L_EV: u32 = 16_384;

struct X<'a> { e: Env, c: Client<'a>, pay: Address, sac: token::StellarAssetClient<'a>, base: tk::Client<'a>, issuer: Address, owner: Address }

fn setup<'a>(wl: bool) -> X<'a> {
    let e = Env::new_with_config(EnvTestConfig { capture_snapshot_at_drop: false });
    e.mock_all_auths();
    e.cost_estimate().budget().reset_unlimited();
    e.cost_estimate().disable_resource_limits();
    let owner = Address::generate(&e);
    let base_id = e.register(tk::WASM, (&owner, &1_000_000_000_000i128, String::from_str(&e, "Test_stellar"), String::from_str(&e, "TST"), 8u32, Some(false)));
    let s = e.register_stellar_asset_contract_v2(owner.clone());
    let issuer = s.issuer().address();
    let pay = s.address();
    let id = e.register(po::WASM, (&owner, &base_id, Some(wl)));
    let c = Client::new(&e, &id);
    let sac = token::StellarAssetClient::new(&e, &pay);
    sac.mint(&owner, &1_000_000_000);
    let base = tk::Client::new(&e, &base_id);
    base.mint(&owner, &owner, &1_000_000); // finalize_snapshot rejects totals above total_supply
    X { c, pay, sac, base, issuer, owner, e }
}

fn addrs(e: &Env, n: u32) -> Vec<Address> { let mut v = Vec::new(e); for _ in 0..n { v.push_back(Address::generate(e)); } v }
fn bals(e: &Env, b: i128, n: u32) -> Vec<i128> { let mut v = Vec::new(e); for _ in 0..n { v.push_back(b); } v }
fn ms(e: &Env, m: Pm, n: u32) -> Vec<Pm> { let mut v = Vec::new(e); for _ in 0..n { v.push_back(m.clone()); } v }

/// n classic accounts, each with an authorized trustline to the payout asset
fn classic(x: &X, n: u32) -> Vec<Address> {
    let iss = match xdr::ScAddress::try_from(&x.issuer).unwrap() { xdr::ScAddress::Account(a) => a, _ => panic!("issuer is not an account") };
    let mut out = Vec::new(&x.e);
    for i in 0..n {
        let mut k = [7u8; 32]; k[..4].copy_from_slice(&(i + 1).to_be_bytes());
        let acc = xdr::AccountId(xdr::PublicKey::PublicKeyTypeEd25519(xdr::Uint256(k)));
        let asset = xdr::TrustLineAsset::CreditAlphanum4(xdr::AlphaNum4 { asset_code: xdr::AssetCode4(*b"aaa\0"), issuer: iss.clone() });
        let put = |key: xdr::LedgerKey, data: xdr::LedgerEntryData| {
            x.e.host().add_ledger_entry(&Rc::new(key), &Rc::new(xdr::LedgerEntry { last_modified_ledger_seq: 0, data, ext: xdr::LedgerEntryExt::V0 }), None).unwrap();
        };
        put(xdr::LedgerKey::Account(xdr::LedgerKeyAccount { account_id: acc.clone() }),
            xdr::LedgerEntryData::Account(xdr::AccountEntry { account_id: acc.clone(), balance: 100_000_000, seq_num: xdr::SequenceNumber(0), num_sub_entries: 1,
                inflation_dest: None, flags: 0, home_domain: Default::default(), thresholds: xdr::Thresholds([1, 0, 0, 0]), signers: Default::default(), ext: xdr::AccountEntryExt::V0 }));
        put(xdr::LedgerKey::Trustline(xdr::LedgerKeyTrustLine { account_id: acc.clone(), asset: asset.clone() }),
            xdr::LedgerEntryData::Trustline(xdr::TrustLineEntry { account_id: acc.clone(), asset, balance: 0, limit: i64::MAX, flags: 1, ext: xdr::TrustLineEntryExt::V0 }));
        out.push_back(Address::try_from_val(&x.e, &xdr::ScAddress::Account(acc)).unwrap());
    }
    out
}

fn row(x: &X, label: &str) -> bool {
    let r = x.e.cost_estimate().resources();
    let fp = r.memory_read_entries + r.disk_read_entries;
    let mut v: SV<&str> = SV::new();
    if r.instructions > L_INSN { v.push("CPU"); } if r.mem_bytes > L_MEM { v.push("MEM"); } if fp > L_FP { v.push("FOOTPRINT"); }
    if r.write_entries > L_WE { v.push("WRITE_ENTRIES"); } if r.write_bytes > L_WB { v.push("WRITE_BYTES"); }
    if r.disk_read_entries > L_DE { v.push("DISK_ENTRIES"); } if r.disk_read_bytes > L_DB { v.push("DISK_BYTES"); }
    if r.contract_events_size_bytes > L_EV { v.push("EVENTS"); }
    println!("| {label} | {} | {} | {fp} | {} | {} | {} | {} | {} |", r.instructions, r.mem_bytes, r.write_entries, r.write_bytes, r.disk_read_entries, r.contract_events_size_bytes,
        if v.is_empty() { "ok".into() } else { std::format!("**OVER: {}**", v.join("+")) });
    v.is_empty()
}

fn add(x: &X, id: u64, all: &Vec<Address>, m: Pm) {
    let n = all.len(); let mut i = 0;
    while i < n { let k = core::cmp::min(30, n - i); x.c.set_investor_balances(&id, &all.slice(i..i + k), &bals(&x.e, 100, k), &ms(&x.e, m.clone(), k)); i += k; }
}
fn manual_amounts(x: &X, id: u64, all: &Vec<Address>) {
    let n = all.len(); let mut i = 0;
    while i < n { let k = core::cmp::min(50, n - i); x.c.set_manual_payout_amounts(&id, &all.slice(i..i + k), &bals(&x.e, 100, k)); i += k; }
}
fn to_compute(x: &X, id: u64, n: u32) {
    x.c.set_total_distribution_amount(&id, &(100 * n as i128)); x.c.finalize_snapshot(&id, &(100 * n as i128));
    x.c.fund_payout_token(&x.owner, &id, &(100 * n as i128), &x.pay); x.c.advance_distribution_state(&id, &St::Compute);
}
fn to_payout(x: &X, id: u64, n: u32) { to_compute(x, id, n); while !x.c.is_amounts_finalized(&id) { x.c.compute_payout_amounts(&id, &60); } x.c.advance_distribution_state(&id, &St::Payout); }

#[test]
fn caps_on_cli_wasm() {
    println!("| Operation | CPU (400M) | memory (41.9M) | footprint (400) | writes (200) | write bytes (132,096) | disk reads (200) | event bytes (16,384) | Result |\n|---|---|---|---|---|---|---|---|---|");
    for n in [10u32, 30] { let x = setup(false); let id = x.c.create_distribution(&0, &x.pay); let a = addrs(&x.e, n);
        x.c.set_investor_balances(&id, &a, &bals(&x.e, 100, n), &ms(&x.e, Pm::Claim, n)); row(&x, &std::format!("register {n} new investors")); }
    for n in [10u32, 30] { let x = setup(false); let id = x.c.create_distribution(&0, &x.pay); let a = addrs(&x.e, n);
        for i in a.iter() { x.base.mint(&x.owner, &i, &100); }
        x.c.take_onchain_snapshot(&id, &a, &ms(&x.e, Pm::Claim, n)); row(&x, &std::format!("on-chain snapshot of {n} holders (their token)")); }
    // removals: first n of 120, so every removal swaps in a different last investor.
    // FR-07: removal batches are capped at 20 — larger batches revert.
    for n in [10u32, 20] { let x = setup(false); let id = x.c.create_distribution(&0, &x.pay); let a = addrs(&x.e, 120); add(&x, id, &a, Pm::Claim);
        x.c.set_investor_balances(&id, &a.slice(0..n), &bals(&x.e, 0, n), &ms(&x.e, Pm::Claim, n)); row(&x, &std::format!("remove {n} of 120 investors (Proportional)")); }
    for n in [10u32, 20] { let x = setup(false); let id = x.c.create_distribution_with_mode(&0, &x.pay, &Mode::Manual); let a = addrs(&x.e, 120); add(&x, id, &a, Pm::Claim); manual_amounts(&x, id, &a);
        x.c.set_investor_balances(&id, &a.slice(0..n), &bals(&x.e, 0, n), &ms(&x.e, Pm::Claim, n)); row(&x, &std::format!("remove {n} of 120 investors (Manual, amounts set)")); }
    { let n = 30; let x = setup(false); let id = x.c.create_distribution_with_mode(&0, &x.pay, &Mode::Manual); let a = addrs(&x.e, 120); add(&x, id, &a, Pm::Claim); manual_amounts(&x, id, &a);
        x.c.set_investor_balances(&id, &a.slice(0..n), &bals(&x.e, 50, n), &ms(&x.e, Pm::Bank, n)); row(&x, "change method and balance of 30 (Manual, amounts set)"); }
    { let x = setup(false); let id = x.c.create_distribution_with_mode(&0, &x.pay, &Mode::Manual); let a = addrs(&x.e, 50); add(&x, id, &a, Pm::Claim);
        x.c.set_manual_payout_amounts(&id, &a, &bals(&x.e, 100, 50)); row(&x, "set 50 manual amounts"); }
    { let x = setup(false); let id = x.c.create_distribution(&0, &x.pay); let a = addrs(&x.e, 180); add(&x, id, &a, Pm::Claim); to_compute(&x, id, 180);
        x.c.compute_payout_amounts(&id, &60); row(&x, "compute 60 of 180 (first page)"); x.c.compute_payout_amounts(&id, &60); row(&x, "compute 60 of 180 (middle page)"); }
    for wl in [false, true] { for g in [false, true] { for n in [20u32, 30] { let x = setup(wl); let id = x.c.create_distribution(&0, &x.pay);
        let a = if g { classic(&x, n) } else { addrs(&x.e, n) }; if wl { for i in a.iter() { x.c.add_to_whitelist(&i); } }
        add(&x, id, &a, Pm::Automatic); to_payout(&x, id, n); x.c.batch_distribute_automatic(&id, &a);
        row(&x, &std::format!("automatic payout to {n} {} (whitelist {})", if g { "G-accounts" } else { "contract addresses" }, if wl { "on" } else { "off" }));
        for i in a.iter() { assert!(x.c.has_been_paid(&id, &i)); } } } }
    for g in [false, true] { let x = setup(false); let id = x.c.create_distribution(&0, &x.pay); let a = if g { classic(&x, 80) } else { addrs(&x.e, 80) }; add(&x, id, &a, Pm::Bank); to_payout(&x, id, 80);
        x.c.batch_mark_payout_as_paid(&id, &a); row(&x, if g { "mark 80 Bank payouts paid (G-accounts)" } else { "mark 80 Bank payouts paid (contract addresses)" }); }
}

/// H-03 end to end: 1,000 investors (v1 broke at 198). Every transaction is checked against the footprint,
/// write, disk and event limits. CPU and memory are not judged here: the test host charges for lookups in
/// the whole test ledger (see control_unrelated_ledger_entries), the network only for the footprint.
#[test]
fn thousand_investors_end_to_end() {
    let x = setup(true); let n = 1_000u32; let id = x.c.create_distribution(&0, &x.pay);
    let a = classic(&x, n); for i in a.iter() { x.c.add_to_whitelist(&i); }
    let mut ok = true; let mut txs = 0; let mut max = (0u32, 0u32, 0u32);
    let mut chk = || { let r = x.e.cost_estimate().resources(); let fp = r.memory_read_entries + r.disk_read_entries; txs += 1;
        max = (max.0.max(fp), max.1.max(r.write_entries), max.2.max(r.contract_events_size_bytes));
        ok &= fp <= L_FP && r.write_entries <= L_WE && r.write_bytes <= L_WB && r.disk_read_entries <= L_DE && r.contract_events_size_bytes <= L_EV; };
    let mut i = 0; while i < n { let k = core::cmp::min(30, n - i); let m = if i < 480 { Pm::Automatic } else if i < 720 { Pm::Bank } else { Pm::Claim };
        x.c.set_investor_balances(&id, &a.slice(i..i + k), &bals(&x.e, 100, k), &ms(&x.e, m, k)); chk(); i += k; }
    x.c.set_total_distribution_amount(&id, &100_000); chk(); x.c.finalize_snapshot(&id, &100_000); chk();
    x.c.fund_payout_token(&x.owner, &id, &76_000, &x.pay); chk();
    x.c.advance_distribution_state(&id, &St::Compute); chk();
    while !x.c.is_amounts_finalized(&id) { x.c.compute_payout_amounts(&id, &60); chk(); }
    x.c.advance_distribution_state(&id, &St::Payout); chk();
    let mut i = 0; while i < 480 { x.c.batch_distribute_automatic(&id, &a.slice(i..i + 30)); chk(); i += 30; }
    let mut i = 480; while i < 720 { x.c.batch_mark_payout_as_paid(&id, &a.slice(i..i + 80)); chk(); i += 80; }
    for i in 720..n { x.c.claim_payout(&a.get(i).unwrap(), &id); chk(); }
    x.c.advance_distribution_state(&id, &St::Done); chk();
    let paid = a.iter().filter(|i| x.c.has_been_paid(&id, i)).count();
    let got: i128 = a.iter().map(|i| x.sac.balance(&i)).sum();
    println!("1,000 investors: {txs} transactions, all within the entry, byte and event limits: {ok}; max footprint {} writes {} event bytes {}; resolved {paid}/1000; paid on-chain {got} of 76000", max.0, max.1, max.2);
    assert!(ok && paid == 1000 && got == 76_000);
}

/// Does the cost of one 60-investor compute page depend on the total number of investors?
#[test]
fn compute_page_scaling() {
    for n in [60u32, 120, 240, 480, 960] { let x = setup(false); let id = x.c.create_distribution(&0, &x.pay); let a = addrs(&x.e, n); add(&x, id, &a, Pm::Claim); to_compute(&x, id, n);
        for p in [60u32, 30] { x.c.compute_payout_amounts(&id, &(p as u64)); row(&x, &std::format!("compute {p} of {n}")); if n == 60 { break; } } }
}

/// Control: the same 60-investor compute, with unrelated entries added to the test ledger.
/// Same contract work and footprint; if CPU and memory still grow, the growth comes from the test host.
#[test]
fn control_unrelated_ledger_entries() {
    for extra in [0u32, 500, 1_000, 2_000] { let x = setup(false); let id = x.c.create_distribution(&0, &x.pay); let a = addrs(&x.e, 60); add(&x, id, &a, Pm::Claim); to_compute(&x, id, 60);
        classic(&x, extra); // adds 2 unrelated entries each
        x.c.compute_payout_amounts(&id, &60); row(&x, &std::format!("compute 60 of 60, plus {} unrelated ledger entries", extra * 2)); }
}

/// FR-07 with the limits enforced: a removal batch at the cap is refused and changes nothing; smaller batches finish the job.
#[test]
fn fr07_removal_batch_at_cap_enforced() {
    for manual in [false, true] {
        let x = setup(false);
        let mode = if manual { Mode::Manual } else { Mode::Proportional };
        let id = x.c.create_distribution_with_mode(&0, &x.pay, &mode);
        let a = addrs(&x.e, 120); add(&x, id, &a, Pm::Claim); if manual { manual_amounts(&x, id, &a); }
        x.e.cost_estimate().enforce_resource_limits(soroban_sdk::testutils::cost_estimate::NetworkInvocationResourceLimits::mainnet());
        let rm = |f: u32, t: u32| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            x.c.set_investor_balances(&id, &a.slice(f..t), &bals(&x.e, 0, t - f), &ms(&x.e, Pm::Claim, t - f)) })).is_ok();
        let at_cap = rm(0, 30);
        println!("FR-07 manual={manual}: remove 30 accepted={at_cap}");
        assert!(!at_cap);
        // fresh env: the simulated host is not reused after a limit panic
        let x = setup(false); let id = x.c.create_distribution_with_mode(&0, &x.pay, &mode);
        let a = addrs(&x.e, 120); add(&x, id, &a, Pm::Claim); if manual { manual_amounts(&x, id, &a); }
        x.e.cost_estimate().enforce_resource_limits(soroban_sdk::testutils::cost_estimate::NetworkInvocationResourceLimits::mainnet());
        for (f, t) in [(0u32, 20u32), (20, 30)] { x.c.set_investor_balances(&id, &a.slice(f..t), &bals(&x.e, 0, t - f), &ms(&x.e, Pm::Claim, t - f)); }
        println!("FR-07 manual={manual}: 20 + 10 accepted, investors left {}", x.c.get_distribution(&id).investor_count);
        assert!(x.c.get_distribution(&id).investor_count == 90);
    }
}
