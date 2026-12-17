//! Fix review v2 (commit 2d72dd1): differential / invariant testing of the payout contract.
//! Replaces poc/invariants/payout_invariants.rs and payout_invariants_whitelist_on.rs for v2.
//!
//! The model encodes the INTENDED v3 rules (v1.1 fix-review remediation):
//! - Setup: balances (single, batch <= 30 with <= 20 removals, FR-07), total amount,
//!   finalize_snapshot(expected == recorded total, snapshot > 0 and total set
//!   for Proportional, FR-05)
//! - Setup->Compute needs SnapshotFinalized; Compute->Payout needs every amount computed (cursor at end)
//!   and funding >= sum of Claim+Automatic amounts; Payout->Done needs every investor with amount > 0 resolved
//! - Setup->Compute also re-checks snapshot > 0 and T > 0 for Proportional
//!   (FR-05 follow-up: the total can be changed again after finalize)
//! - compute: cursor over the indexed investor list (swap-with-last on removal), <= 60 per call,
//!   amount = balance * T / total (full entitlement, H-02)
//! - claim / automatic honour the whitelist when required: automatic SKIPS
//!   non-whitelisted investors (restorable, FR-08); forfeiting is the separate
//!   owner call forfeit_payout
//! - bank marks resolve the investor but count PaidCount only for amount > 0 (FR-04)
//! - deadline is Payout-only, must leave >= 7 days, <= ~1 year ahead, and only
//!   moves later (FR-01 follow-up, FR-09)
//! - expire_payout after the deadline resolves an unpaid investor without a transfer (M-02)
extern crate std;
use payout::{DistributionState as St, PayoutContract, PayoutContractClient, PayoutMethod as Pm};
use soroban_sdk::{testutils::{Address as _, EnvTestConfig, Ledger}, token as sac, Address, Env, Vec};
use std::{collections::{HashMap, HashSet}, println, vec::Vec as SVec};

struct Rng(u64);
impl Rng { fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
           fn below(&mut self, n: u64) -> u64 { self.next() % n } }

const N: usize = 8;

#[derive(Default)]
struct D {
    id: u64, bal: HashMap<usize, (i128, Pm)>, order: SVec<usize>, state: u8, f: i128, claimed: i128, t: i128,
    finalized: bool, amounts_final: bool, cursor: usize, amounts: HashMap<usize, i128>, paid: HashSet<usize>,
    contract_paid_count: u64, deadline: Option<u64>,
}
impl D {
    fn total(&self) -> i128 { self.bal.values().map(|v| v.0).sum() }
    fn by(&self, m: Pm) -> i128 { self.bal.values().filter(|v| v.1 == m).map(|v| v.0).sum() }
    fn onchain_required(&self) -> i128 {
        self.amounts.iter().filter(|(i, _)| matches!(self.bal.get(i).map(|v| v.1), Some(Pm::Claim) | Some(Pm::Automatic))).map(|(_, a)| *a).sum()
    }
    fn payable(&self) -> u64 { self.amounts.values().filter(|a| **a > 0).count() as u64 }
    fn intended_all_resolved(&self) -> bool { self.amounts.iter().all(|(i, a)| *a <= 0 || self.paid.contains(i)) }
    fn set(&mut self, i: usize, b: i128, m: Pm) {
        let had = self.bal.contains_key(&i);
        if b > 0 {
            if !had { self.order.push(i); }
            self.bal.insert(i, (b, m));
        } else if had {
            let pos = self.order.iter().position(|x| *x == i).unwrap();
            let last = self.order.len() - 1;
            self.order.swap(pos, last); self.order.pop();
            self.bal.remove(&i);
            self.amounts.remove(&i);
        }
    }
}

fn st(s: u8) -> St { match s { 0 => St::Setup, 1 => St::Compute, 2 => St::Payout, _ => St::Done } }
fn method(r: &mut Rng) -> Pm { match r.below(8) { 0 => Pm::None, 1 | 2 | 3 => Pm::Claim, 4 | 5 => Pm::Automatic, _ => Pm::Bank } }

#[derive(Default)]
struct Stats { claims: usize, autos: usize, marks: usize, expires: usize, dones: usize, withdraws: usize, computes: usize,
               finalizes: usize, fair_checked: usize, unfair: usize, wl_skips: usize, forfeits: usize, fr04: usize, fr04_runs: usize, fr05: usize }

fn run(seed: u64, steps: usize, wl_on: bool, stats: &mut Stats) -> Result<(), std::string::String> {
    let mut r = Rng(seed | 1);
    let e = Env::new_with_config(EnvTestConfig { capture_snapshot_at_drop: false });
    e.mock_all_auths(); e.cost_estimate().budget().reset_unlimited();
    e.ledger().set_timestamp(1_000_000);
    let admin = Address::generate(&e);
    let base = e.register_stellar_asset_contract_v2(admin.clone()).address();
    let ptok = e.register_stellar_asset_contract_v2(admin.clone()).address();
    let pt = sac::Client::new(&e, &ptok);
    sac::StellarAssetClient::new(&e, &ptok).mint(&admin, &1_000_000_000);
    let owner = Address::generate(&e);
    let cid = e.register(PayoutContract, (&owner, &base, Some(wl_on)));
    let c = PayoutContractClient::new(&e, &cid);
    let inv: SVec<Address> = (0..N).map(|_| Address::generate(&e)).collect();
    let mut wl = [false; N];
    if wl_on { for i in 0..N { if r.below(4) != 0 { c.add_to_whitelist(&inv[i]); wl[i] = true; } } }
    let mut ds: SVec<D> = (0..2).map(|_| D { id: c.create_distribution(&0, &ptok), ..Default::default() }).collect();
    let mut received = [0i128; N];
    let mut owner_got = 0i128;
    let mut fr04_this_run = false;

    for step in 0..steps {
        let di = r.below(2) as usize;
        let state = ds[di].state;
        let op = if r.below(100) < 85 { match state {
            0 => [r.below(30), 30 + r.below(6), 36 + r.below(6), 42 + r.below(6), 48 + r.below(6)][r.below(5) as usize],
            1 => [30 + r.below(6), 48 + r.below(6), 54 + r.below(8), 54 + r.below(8)][r.below(4) as usize],
            2 => if r.below(10) < 8 { 62 + r.below(42) } else { 48 + r.below(6) },
            _ => if r.below(2) == 0 { 102 + r.below(6) } else { r.below(108) } } } else { r.below(108) };
        let now = e.ledger().timestamp();
        let (desc, act, exp): (std::string::String, bool, bool);
        let mut fr04_hit = false;
        {
        let d = &mut ds[di]; let id = d.id;
        let total = d.total();
        let pool = d.f - d.claimed;
        if op < 18 { // single set
            let (i, b, m) = (r.below(N as u64) as usize, match r.below(6) { 0 => 0, 1 => -1, _ => 1 + r.below(1000) as i128 }, method(&mut r));
            exp = d.state == 0 && b >= 0 && m != Pm::None;
            act = c.try_set_investor_balance(&id, &inv[i], &b, &m).is_ok();
            if act { d.set(i, b, m); d.finalized = false; } // FR-02: snapshot change clears the flag
            desc = std::format!("d{di} set {i}={b} {m:?}");
        } else if op < 30 { // batch set (may contain duplicates; size 0..=32 to hit the cap)
            let n = match r.below(10) { 0 => 0, 1 => 31 + r.below(2) as usize, _ => 1 + r.below(5) as usize };
            let mut a = Vec::new(&e); let mut bs = Vec::new(&e); let mut ms = Vec::new(&e); let mut tmp = SVec::new();
            for _ in 0..n { let (i, b, m) = (r.below(N as u64) as usize, match r.below(8) { 0 => 0, 1 => -1, _ => 1 + r.below(1000) as i128 }, method(&mut r));
                            a.push_back(inv[i].clone()); bs.push_back(b); ms.push_back(m); tmp.push((i, b, m)); }
            // FR-07: removals are capped at 20 per batch — count them as the
            // contract does, sequentially over the current snapshot.
            let mut present: HashSet<usize> = d.bal.keys().cloned().collect();
            let mut removals = 0u64;
            for (i, b, _) in &tmp {
                if *b == 0 && present.remove(i) { removals += 1; }
                if *b > 0 { present.insert(*i); }
            }
            exp = d.state == 0 && n >= 1 && n <= 30 && tmp.iter().all(|x| x.1 >= 0 && x.2 != Pm::None) && removals <= 20;
            act = c.try_set_investor_balances(&id, &a, &bs, &ms).is_ok();
            if act { for (i, b, m) in tmp { d.set(i, b, m); } d.finalized = false; } // FR-02
            desc = std::format!("d{di} batch set x{n}");
        } else if op < 36 { // fund (any state)
            let req = d.onchain_required();
            let amt: i128 = match r.below(6) { 0 => 0, 1 | 2 if req > d.f => req - d.f, _ => 1 + r.below(20_000) as i128 };
            exp = amt > 0;
            act = c.try_fund_payout_token(&admin, &id, &amt, &ptok).is_ok();
            if act { d.f += amt; }
            desc = std::format!("d{di} fund {amt}");
        } else if op < 42 { // set total distribution amount (Setup only; 0 tests the FR-05 Compute re-check)
            let t: i128 = match r.below(6) { 0 => -5, 1 => 0, _ => 1_000 + r.below(30_000) as i128 };
            exp = d.state == 0 && t >= 0; act = c.try_set_total_distribution_amount(&id, &t).is_ok(); if act { d.t = t; }
            desc = std::format!("d{di} set T={t}");
        } else if op < 48 { // finalize snapshot (FR-05: Proportional needs total > 0 and T > 0)
            let x = match r.below(4) { 0 => total + 1, 1 => -1, _ => total };
            exp = d.state == 0 && x >= 0 && x == total && total > 0 && d.t > 0;
            act = c.try_finalize_snapshot(&id, &x).is_ok();
            if act { d.finalized = true; stats.finalizes += 1; }
            desc = std::format!("d{di} finalize expected={x} total={total}");
        } else if op < 54 { // advance
            let ns = if r.below(10) < 7 { (d.state + 1).min(3) } else { r.below(4) as u8 };
            let computed = d.amounts_final;
            let contract_done_gate = d.contract_paid_count >= d.payable();
            exp = match (d.state, ns) { (0, 1) => d.finalized && d.total() > 0 && d.t > 0, (1, 2) => computed && d.f >= d.onchain_required(), (2, 3) => d.intended_all_resolved(), _ => false };
            act = c.try_advance_distribution_state(&id, &st(ns)).is_ok();
            if (d.state, ns) == (2, 3) && act && !exp && contract_done_gate { fr04_hit = true; }
            if act { d.state = ns; if ns == 3 { stats.dones += 1; } }
            if (d.state, ns) == (1, 2) && !act && d.f >= d.onchain_required() && (d.total() == 0 || d.t == 0) { stats.fr05 += 1; }
            desc = std::format!("d{di} advance {}->{ns} (F={} req={} cursor={}/{} paid={}/{})", d.state, d.f, d.onchain_required(), d.cursor, d.order.len(), d.contract_paid_count, d.payable());
        } else if op < 62 { // compute (cursor)
            let cnt: u64 = match r.below(8) { 0 => 0, 1 => 61, 2 => 60, _ => 1 + r.below(4) };
            exp = d.state == 1 && cnt >= 1 && cnt <= 60 && total > 0 && d.t > 0;
            act = c.try_compute_payout_amounts(&id, &cnt).is_ok();
            if act {
                stats.computes += 1;
                let end = (d.cursor + cnt as usize).min(d.order.len());
                for k in d.cursor..end { let i = d.order[k]; let b = d.bal[&i].0; d.amounts.insert(i, b * d.t / total); }
                d.cursor = end;
                if end >= d.order.len() { d.amounts_final = true; }
                // H-02: every investor gets the full entitlement, Bank investors present or not
                for k in 0..end { let i = d.order[k]; stats.fair_checked += 1; if d.amounts[&i] != d.bal[&i].0 * d.t / total { stats.unfair += 1; } }
            }
            desc = std::format!("d{di} compute count={cnt}");
        } else if op < 76 { // claim
            let i = r.below(N as u64) as usize;
            let amt = *d.amounts.get(&i).unwrap_or(&0);
            let m = d.bal.get(&i).map(|v| v.1).unwrap_or(Pm::None);
            exp = d.state == 2 && m == Pm::Claim && !d.paid.contains(&i) && amt > 0 && pool >= amt && (!wl_on || wl[i]);
            act = c.try_claim_payout(&inv[i], &id).is_ok();
            if act { d.paid.insert(i); d.contract_paid_count += 1; d.claimed += amt; received[i] += amt; stats.claims += 1; }
            desc = std::format!("d{di} claim {i} amt={amt} m={m:?} pool={pool} wl={}", wl[i]);
        } else if op < 86 { // automatic batch (skips, never reverts, in Payout)
            let n = match r.below(10) { 0 => 0, 1 => 31, _ => 1 + r.below(5) as usize };
            let mut a = Vec::new(&e); let mut idx = SVec::new();
            for _ in 0..n { let i = r.below(N as u64) as usize; a.push_back(inv[i].clone()); idx.push(i); }
            exp = d.state == 2 && n >= 1 && n <= 30;
            act = c.try_batch_distribute_automatic(&id, &a).is_ok();
            if act { for i in idx { let amt = *d.amounts.get(&i).unwrap_or(&0);
                if d.bal.get(&i).map(|v| v.1) == Some(Pm::Automatic) && !d.paid.contains(&i) && amt > 0 {
                    // FR-08: non-whitelisted investors are SKIPPED, not
                    // resolved — the payout stays restorable if re-whitelisted;
                    // permanent resolution is the explicit forfeit_payout call.
                    if wl_on && !wl[i] { stats.wl_skips += 1; continue; }
                    if d.f - d.claimed >= amt { d.paid.insert(i); d.contract_paid_count += 1; d.claimed += amt; received[i] += amt; stats.autos += 1; } } } }
            desc = std::format!("d{di} automatic x{n}");
        } else if op < 94 { // bank mark (FR-04: resolves the investor but counts PaidCount only for amount > 0)
            let n = 1 + r.below(5) as usize; let mut a = Vec::new(&e); let mut idx = SVec::new();
            for _ in 0..n { let i = r.below(N as u64) as usize; a.push_back(inv[i].clone()); idx.push(i); }
            exp = d.state == 2;
            act = c.try_batch_mark_payout_as_paid(&id, &a).is_ok();
            if act { for i in idx { if d.bal.get(&i).map(|v| v.1) == Some(Pm::Bank) && d.paid.insert(i) {
                if *d.amounts.get(&i).unwrap_or(&0) > 0 { d.contract_paid_count += 1; }
                stats.marks += 1; } } }
            desc = std::format!("d{di} bank mark x{n}");
        } else if op < 98 { // deadline (Payout-only; >= now + 7 days, <= now + 366 days, only moves later — FR-01/FR-09)
            let dl = now + match r.below(4) { 0 => r.below(3) * 1_000, _ => 604_800 + r.below(33_000_000) };
            exp = d.state == 2 && dl >= now + 604_800 && dl <= now + 31_622_400 && d.deadline.map_or(true, |o| dl > o);
            act = c.try_set_payout_deadline(&id, &dl).is_ok();
            if act { d.deadline = Some(dl); }
            desc = std::format!("d{di} deadline {dl}");
        } else if op < 100 { // time passes
            e.ledger().set_timestamp(now + r.below(2_500));
            exp = true; act = true; desc = "time".into();
        } else if op < 102 { // expire
            let i = r.below(N as u64) as usize;
            let amt = *d.amounts.get(&i).unwrap_or(&0);
            exp = d.state == 2 && d.deadline.map_or(false, |dl| now >= dl) && amt > 0 && !d.paid.contains(&i);
            act = c.try_expire_payout(&id, &inv[i]).is_ok();
            if act { d.paid.insert(i); d.contract_paid_count += 1; stats.expires += 1; }
            desc = std::format!("d{di} expire {i} amt={amt}");
        } else if op < 104 { // forfeit (FR-08: owner resolves a named investor, no transfer)
            let i = r.below(N as u64) as usize;
            let amt = *d.amounts.get(&i).unwrap_or(&0);
            exp = d.state == 2 && amt > 0 && !d.paid.contains(&i);
            act = c.try_forfeit_payout(&id, &inv[i]).is_ok();
            if act { d.paid.insert(i); d.contract_paid_count += 1; stats.forfeits += 1; }
            desc = std::format!("d{di} forfeit {i} amt={amt}");
        } else { // withdraw unclaimed
            exp = d.state == 3 && pool > 0;
            act = c.try_withdraw_unclaimed(&id).is_ok();
            if act { owner_got += pool; d.claimed = d.f; stats.withdraws += 1; }
            desc = std::format!("d{di} withdraw (pool={pool})");
        }
        }
        if fr04_hit { stats.fr04 += 1; fr04_this_run = true; }
        else if act != exp { return Err(std::format!("seed {seed} wl={wl_on} step {step}: {desc}: contract ok={act}, model ok={exp}")); }

        // ---- invariants ----
        let mut sum_pools = 0i128;
        for (k, d) in ds.iter().enumerate() {
            let dist = c.get_distribution(&d.id);
            if dist.investor_count != d.order.len() as u64 { return Err(std::format!("seed {seed} step {step}: d{k} investor_count {} model {}", dist.investor_count, d.order.len())); }
            for (idx, i) in d.order.iter().enumerate() {
                if c.get_investor_at(&d.id, &(idx as u64)) != Some(inv[*i].clone()) { return Err(std::format!("seed {seed} step {step}: d{k} index {idx} mismatch")); }
            }
            if dist.total_snapshot_balance != d.total() || dist.claim_balance != d.by(Pm::Claim) || dist.automatic_balance != d.by(Pm::Automatic) || dist.bank_balance != d.by(Pm::Bank) {
                return Err(std::format!("seed {seed} step {step}: d{k} balance totals mismatch")); }
            for i in 0..N {
                let mb = d.bal.get(&i).map(|v| v.0).unwrap_or(0);
                if c.get_investor_balance(&d.id, &inv[i]) != mb || c.is_investor(&d.id, &inv[i]) != (mb > 0) { return Err(std::format!("seed {seed} step {step}: d{k} investor {i} state mismatch")); }
                if c.has_been_paid(&d.id, &inv[i]) != d.paid.contains(&i) { return Err(std::format!("seed {seed} step {step}: d{k} paid flag {i} mismatch")); }
                if c.get_payout_amount(&d.id, &inv[i]) != *d.amounts.get(&i).unwrap_or(&0) { return Err(std::format!("seed {seed} step {step}: d{k} amount {i} mismatch")); }
            }
            // L-09: total claimable = unpaid Claim amounts
            let unpaid_claim: i128 = d.amounts.iter().filter(|(i, _)| d.bal.get(i).map(|v| v.1) == Some(Pm::Claim) && !d.paid.contains(i)).map(|(_, a)| *a).sum();
            if c.get_total_claimable(&d.id) != unpaid_claim { return Err(std::format!("seed {seed} step {step}: d{k} total_claimable {} != {unpaid_claim}", c.get_total_claimable(&d.id))); }
            if dist.payout_token_amount != d.f || dist.payout_token_claimed != d.claimed { return Err(std::format!("seed {seed} step {step}: d{k} funded/claimed mismatch")); }
            let pool = c.get_distribution_funds(&d.id, &ptok);
            if pool != d.f - d.claimed || pool < 0 { return Err(std::format!("seed {seed} step {step}: d{k} pool {pool} != {}", d.f - d.claimed)); }
            sum_pools += pool;
        }
        if pt.balance(&cid) != sum_pools { return Err(std::format!("seed {seed} step {step}: contract balance {} != Σ pools {sum_pools}", pt.balance(&cid))); }
        for i in 0..N { if pt.balance(&inv[i]) != received[i] { return Err(std::format!("seed {seed} step {step}: investor {i} received {} != model {}", pt.balance(&inv[i]), received[i])); } }
        if pt.balance(&owner) != owner_got { return Err(std::format!("seed {seed} step {step}: owner balance mismatch")); }
    }
    if fr04_this_run { stats.fr04_runs += 1; }
    Ok(())
}

#[test]
fn payout_invariants_v2() {
    let seeds: u64 = std::env::var("SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    for wl_on in [false, true] {
        let mut st = Stats::default(); let mut fails = SVec::new();
        for s in 1..=seeds { if let Err(m) = run(s.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (wl_on as u64), 150, wl_on, &mut st) { fails.push(m); } }
        println!("payout v3 (whitelist {}): {seeds} runs x 150 steps; finalizes={} computes={} claims={} automatic={} wl-skips={} forfeits={} bank marks={} expires={} Done={} withdrawals={}; {} failures",
            if wl_on { "on" } else { "off" }, st.finalizes, st.computes, st.claims, st.autos, st.wl_skips, st.forfeits, st.marks, st.expires, st.dones, st.withdraws, fails.len());
        println!("  H-02 full-entitlement check: {} amounts checked, {} wrong", st.fair_checked, st.unfair);
        println!("  FR-04 (Done reached with an unpaid investor via zero-amount Bank mark): {} times in {} runs", st.fr04, st.fr04_runs);
        println!("  FR-05 (Compute->Payout impossible: total 0 or T 0, no exit): {} attempts", st.fr05);
        for f in fails.iter().take(10) { println!("  {f}"); }
        assert!(fails.is_empty());
        assert_eq!(st.unfair, 0);
        assert_eq!(st.fr04, 0, "FR-04 must stay impossible in v3");
        assert_eq!(st.fr05, 0, "FR-05 must stay unreachable in v3");
    }
}
