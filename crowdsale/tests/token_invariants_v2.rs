//! Differential / invariant testing of the token contract.
//! Fix review v2: set_cap is raise-only (L-07); new caps are drawn around the current cap so both sides are hit.
//! A reference model predicts the outcome (success/failure) and resulting state of every
//! random operation; the contract must agree, and global invariants must hold after each step.
extern crate std;
use soroban_sdk::{testutils::{Address as _, EnvTestConfig}, Address, Env, MuxedAddress, String};
use std::{collections::HashMap, println, vec::Vec};
use token::{TokenContract, TokenContractClient};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
    fn below(&mut self, n: u64) -> u64 { self.next() % n }
    fn amt(&mut self, max: i128) -> i128 { match self.below(10) { 0 => -1 - self.below(5) as i128, 1 => 0, _ => self.below(max as u64 + 1) as i128 } }
}

#[derive(Default, Clone)]
struct Model { bal: HashMap<usize, i128>, allow: HashMap<(usize, usize), i128>, wl: HashMap<usize, bool>, supply: i128, cap: i128, paused: bool, wl_req: bool }

fn new_env() -> Env { let e = Env::new_with_config(EnvTestConfig { capture_snapshot_at_drop: false }); e.mock_all_auths(); e.cost_estimate().budget().reset_unlimited(); e }

fn run(seed: u64, steps: usize) -> Result<usize, std::string::String> {
    let mut okc = 0usize;
    let mut r = Rng(seed | 1);
    let e = new_env();
    let owner = Address::generate(&e);
    let wl_req = r.below(2) == 0;
    let cap: i128 = 1_000 + r.below(10_000) as i128;
    let id = e.register(TokenContract, (&owner, &cap, String::from_str(&e, "T"), String::from_str(&e, "T"), 7u32, Some(wl_req)));
    let c = TokenContractClient::new(&e, &id);
    // account 0 = owner, 1..5 others
    let mut acc: Vec<Address> = std::vec![owner.clone()];
    for _ in 0..5 { acc.push(Address::generate(&e)); }
    let mut m = Model { cap, wl_req, ..Default::default() };
    m.wl.insert(0, true);
    let live = e.ledger().sequence() + 10_000;
    let wl = |m: &Model, i: usize| *m.wl.get(&i).unwrap_or(&false);
    let ok_wl = |m: &Model, xs: &[usize]| !m.wl_req || xs.iter().all(|&i| wl(m, i));

    for step in 0..steps {
        let op = r.below(11);
        let (a, b, s) = (r.below(6) as usize, r.below(6) as usize, r.below(6) as usize);
        let bal_a = *m.bal.get(&a).unwrap_or(&0);
        let amount = r.amt(bal_a.max(1) * 2);
        let (desc, actual_ok, expect_ok);
        match op {
            0 => { // mint by owner
                let exp = !m.paused && amount > 0 && ok_wl(&m, &[b]) && m.supply + amount <= m.cap;
                actual_ok = c.try_mint(&owner, &acc[b], &amount).is_ok();
                if actual_ok { *m.bal.entry(b).or_default() += amount; m.supply += amount; }
                desc = std::format!("mint {amount} -> {b}"); expect_ok = exp;
            }
            1 => {
                let exp = !m.paused && amount >= 0 && amount <= bal_a && ok_wl(&m, &[a, b]);
                actual_ok = c.try_transfer(&acc[a], &MuxedAddress::from(&acc[b]), &amount).is_ok();
                if actual_ok { *m.bal.entry(a).or_default() -= amount; *m.bal.entry(b).or_default() += amount; }
                desc = std::format!("transfer {amount} {a}->{b}"); expect_ok = exp;
            }
            2 => {
                let exp = !m.paused && amount >= 0;
                actual_ok = c.try_approve(&acc[a], &acc[s], &amount, &live).is_ok();
                if actual_ok { m.allow.insert((a, s), amount); }
                desc = std::format!("approve {a}->{s} {amount}"); expect_ok = exp;
            }
            3 => {
                let al = *m.allow.get(&(a, s)).unwrap_or(&0);
                let exp = !m.paused && amount >= 0 && amount <= bal_a && amount <= al && ok_wl(&m, &[a, b, s]);
                actual_ok = c.try_transfer_from(&acc[s], &acc[a], &acc[b], &amount).is_ok();
                if actual_ok { *m.bal.entry(a).or_default() -= amount; *m.bal.entry(b).or_default() += amount; m.allow.insert((a, s), al - amount); }
                desc = std::format!("transfer_from {s}: {a}->{b} {amount} (allow {al})"); expect_ok = exp;
            }
            4 => {
                let exp = !m.paused && amount >= 0 && amount <= bal_a && ok_wl(&m, &[a]);
                actual_ok = c.try_burn(&acc[a], &amount).is_ok();
                if actual_ok { *m.bal.entry(a).or_default() -= amount; m.supply -= amount; }
                desc = std::format!("burn {a} {amount}"); expect_ok = exp;
            }
            5 => {
                let al = *m.allow.get(&(a, s)).unwrap_or(&0);
                let exp = !m.paused && amount >= 0 && amount <= bal_a && amount <= al && ok_wl(&m, &[a, s]);
                actual_ok = c.try_burn_from(&acc[s], &acc[a], &amount).is_ok();
                if actual_ok { *m.bal.entry(a).or_default() -= amount; m.supply -= amount; m.allow.insert((a, s), al - amount); }
                desc = std::format!("burn_from {s}: {a} {amount}"); expect_ok = exp;
            }
            6 => { let v = r.below(3) != 0; actual_ok = c.try_set_whitelist(&acc[b], &v).is_ok(); if actual_ok { m.wl.insert(b, v); } desc = std::format!("whitelist {b}={v}"); expect_ok = true; }
            7 => { let v = r.below(2) == 0; actual_ok = c.try_set_whitelist_required(&v).is_ok(); if actual_ok { m.wl_req = v; } desc = std::format!("wl_required={v}"); expect_ok = true; }
            8 => { let p = r.below(4) == 0; // pause rarely, unpause otherwise
                   if p { actual_ok = c.try_pause(&owner).is_ok(); expect_ok = !m.paused; if actual_ok { m.paused = true; } }
                   else { actual_ok = c.try_unpause(&owner).is_ok(); expect_ok = m.paused; if actual_ok { m.paused = false; } }
                   desc = std::format!("pause={p}"); }
            9 => { // v2 set_cap: new_cap > supply and new_cap >= current cap (L-07: raise-only)
                   let nc = if r.below(2) == 0 { m.supply + r.below(5_000) as i128 - 100 } else { m.cap + r.below(5_000) as i128 - 2_500 };
                   let exp = nc > 0 && nc > m.supply && nc >= m.cap;
                   actual_ok = c.try_set_cap(&nc).is_ok(); if actual_ok { m.cap = nc; }
                   desc = std::format!("set_cap {nc}"); expect_ok = exp; }
            _ => { // transfer to self
                let exp = !m.paused && amount >= 0 && amount <= bal_a && ok_wl(&m, &[a]);
                actual_ok = c.try_transfer(&acc[a], &MuxedAddress::from(&acc[a]), &amount).is_ok();
                desc = std::format!("self-transfer {a} {amount}"); expect_ok = exp;
            }
        }
        if actual_ok && op <= 5 { okc += 1; }
        if actual_ok != expect_ok { return Err(std::format!("seed {seed} step {step}: {desc}: contract ok={actual_ok}, model ok={expect_ok}")); }
        // global invariants
        let sum: i128 = (0..6).map(|i| c.balance(&acc[i])).sum();
        if sum != c.total_supply() { return Err(std::format!("seed {seed} step {step}: Σbalances {sum} != total_supply {}", c.total_supply())); }
        if c.total_supply() != m.supply { return Err(std::format!("seed {seed} step {step}: supply {} != model {}", c.total_supply(), m.supply)); }
        if c.total_supply() > c.cap() { return Err(std::format!("seed {seed} step {step}: supply > cap")); }
        for i in 0..6 { if c.balance(&acc[i]) != *m.bal.get(&i).unwrap_or(&0) { return Err(std::format!("seed {seed} step {step}: balance {i} mismatch")); } }
        for i in 0..6 { for j in 0..6 { let al = *m.allow.get(&(i, j)).unwrap_or(&0);
            if c.allowance(&acc[i], &acc[j]) != al { return Err(std::format!("seed {seed} step {step}: allowance ({i},{j}) {} != model {al}", c.allowance(&acc[i], &acc[j]))); } } }
    }
    Ok(okc)
}

#[test]
fn token_invariants() {
    let seeds: u64 = std::env::var("SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(300); let steps = 80usize;
    let mut fails = Vec::new(); let mut okc = 0;
    for s in 1..=seeds { match run(s.wrapping_mul(0x9E37_79B9_7F4A_7C15), steps) { Ok(n) => okc += n, Err(msg) => fails.push(msg) } }
    println!("token: {} runs x {} steps, {} successful token operations (mint/transfer/approve/transfer_from/burn/burn_from), {} failures", seeds, steps, okc, fails.len());
    for f in fails.iter().take(10) { println!("  {f}"); }
    assert!(fails.is_empty());
}
