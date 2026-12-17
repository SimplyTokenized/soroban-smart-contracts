//! Differential / invariant testing of crowdsale + token together.
//! Fix review v2 (2d72dd1): model updated to the INTENDED v2 semantics: no global-price fallback (L-15),
//! oracle multiplies by price (H-01), future oracle timestamps rejected (L-04), quotes 0 for unsupported
//! assets, negative user caps rejected (L-03), reset only while paused (L-02), buy has min_tokens_out (L-14).
extern crate std;
use ::crowdsale::{Asset, CrowdsaleContract, CrowdsaleContractClient, PriceData};
use ::token::{TokenContract, TokenContractClient};
use soroban_sdk::{contract, contractimpl, testutils::{Address as _, EnvTestConfig, Ledger}, token as sac, Address, Env, String, Symbol};
use std::{collections::HashMap, println, vec::Vec};

#[contract] pub struct Oracle;
#[contractimpl] impl Oracle {
    pub fn lastprice(e: Env, _a: Asset) -> Option<PriceData> {
        let p: i128 = e.storage().instance().get(&Symbol::new(&e, "p")).unwrap();
        let t: u64 = e.storage().instance().get(&Symbol::new(&e, "t")).unwrap();
        Some(PriceData { price: p, timestamp: t })
    }
    pub fn decimals(_e: Env) -> u32 { 7 }
    pub fn set(e: Env, p: i128, t: u64) { e.storage().instance().set(&Symbol::new(&e, "p"), &p); e.storage().instance().set(&Symbol::new(&e, "t"), &t); }
}

struct Rng(u64);
impl Rng { fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
           fn below(&mut self, n: u64) -> u64 { self.next() % n } }

fn run(seed: u64, steps: usize, with_reset: bool) -> Result<(usize, usize), std::string::String> {
    let mut r = Rng(seed | 1);
    let e = Env::new_with_config(EnvTestConfig { capture_snapshot_at_drop: false });
    e.mock_all_auths(); e.cost_estimate().budget().reset_unlimited();
    let owner = Address::generate(&e); let treasury = Address::generate(&e);
    let tok_cap: i128 = 50_000 + r.below(200_000) as i128;
    let tok_wl_req = r.below(3) == 0;
    let tk_id = e.register(TokenContract, (&owner, &tok_cap, String::from_str(&e, "T"), String::from_str(&e, "T"), 7u32, Some(tok_wl_req)));
    let tk = TokenContractClient::new(&e, &tk_id);
    let cs_wl_req = r.below(2) == 0;
    let cs_id = e.register(CrowdsaleContract, (&owner, &tk_id, &treasury, Some(cs_wl_req)));
    let cs = CrowdsaleContractClient::new(&e, &cs_id);
    tk.set_minter(&cs_id, &true);
    tk.set_whitelist(&treasury, &true);

    let issuer = Address::generate(&e);
    let assets: Vec<Address> = (0..4).map(|_| e.register_stellar_asset_contract_v2(issuer.clone()).address()).collect();
    // asset0: own manual rate; asset1: global-price fallback; asset2: oracle; asset3: never supported
    let buyers: Vec<Address> = (0..4).map(|_| Address::generate(&e)).collect();
    let mut cash: HashMap<(usize, usize), i128> = HashMap::new();
    for (bi, b) in buyers.iter().enumerate() { for ai in 0..4 { let v = r.below(200_000) as i128; sac::StellarAssetClient::new(&e, &assets[ai]).mint(b, &v); cash.insert((bi, ai), v); } }

    let t0: u64 = 1_000_000; e.ledger().set_timestamp(t0);
    let (start, end) = (t0 + r.below(500), t0 + 1_000 + r.below(5_000));
    let (pn, pd) = (1 + r.below(5) as i128, 1 + r.below(5) as i128);
    let gcap: i128 = 1_000 + r.below(300_000) as i128;
    let min_t: i128 = r.below(50) as i128;
    cs.open_sale(&start, &end, &pn, &pd, &gcap, &min_t);
    let mut supported = [true, true, true, false];
    for ai in 0..3 { cs.support_asset(&assets[ai], &true); }
    let (mut rn, mut rd) = (1 + r.below(9) as i128, 1 + r.below(9) as i128);
    cs.set_asset_rate(&assets[0], &rn, &rd, &7);
    let oracle = e.register(Oracle, ()); let oc = OracleClient::new(&e, &oracle);
    let (mut op_price, mut op_ts) = (1_000_000 + r.below(30_000_000) as i128, t0);
    oc.set(&op_price, &op_ts);
    cs.set_asset_oracle(&assets[2], &oracle, &Asset::Stellar(assets[2].clone()));

    let mut cs_wl = [false; 4]; let mut tk_wl = [false; 4];
    for bi in 0..4 { if r.below(8) != 0 { cs.set_whitelist(&buyers[bi], &true); cs_wl[bi] = true; }
                     if r.below(8) != 0 { tk.set_whitelist(&buyers[bi], &true); tk_wl[bi] = true; } }
    e.ledger().set_timestamp(start);
    let mut ucap: [i128; 4] = [i128::MAX; 4];
    let mut alloc = [0i128; 4]; let mut sold = 0i128; let mut minted = 0i128; let mut paused = false;
    let mut treas = [0i128; 4]; let mut ok_buys = 0usize; let mut reset_breaks = 0usize;

    for step in 0..steps {
        let now = e.ledger().timestamp();
        let expected_tokens = |ai: usize, amount: i128| -> Option<i128> {
            match ai {
                0 => Some(amount * rn / rd),
                1 => None, // v2: no global-price fallback; asset1 has no rate configured
                2 => { if op_ts > now || now - op_ts > 3600 || op_price <= 0 { None } else { Some(amount * op_price * pn / (10_000_000 * pd)) } }
                _ => None, // never configured
            }
        };
        match r.below(10) {
            0..=4 => {
                let (bi, ai) = (r.below(4) as usize, r.below(4) as usize);
                let amount: i128 = match r.below(8) { 0 => -(r.below(100) as i128), 1 => 0, 2 => r.below(60_000) as i128, _ => r.below(4_000) as i128 };
                let et = expected_tokens(ai, amount);
                // quote consistency
                let q = cs.calculate_tokens(&assets[ai], &amount);
                let eq = if amount <= 0 || !supported[ai] { 0 } else { et.unwrap_or(0) };
                if q != eq { return Err(std::format!("seed {seed} step {step}: calculate_tokens({ai},{amount})={q}, model {eq}")); }
                let exp = !paused && now >= start && now < end && supported[ai] && (!cs_wl_req || cs_wl[bi])
                    && matches!(et, Some(t) if t > 0 && t >= min_t && alloc[bi] + t <= ucap[bi] && sold + t <= gcap)
                    && amount <= cash[&(bi, ai)]
                    && (!tok_wl_req || tk_wl[bi]) && minted + et.unwrap_or(0) <= tok_cap;
                // min_tokens_out: sometimes the exact quote (must pass), sometimes quote+1 (must fail)
                let floor_plus = r.below(4) == 0;
                let mto = if floor_plus { et.unwrap_or(0) + 1 } else if r.below(2) == 0 { et.unwrap_or(0) } else { 0 };
                let exp = exp && !floor_plus;
                let act = cs.try_buy(&buyers[bi], &assets[ai], &amount, &mto).is_ok();
                if act != exp { return Err(std::format!("seed {seed} step {step}: buy(b{bi}, a{ai}, {amount}) tokens={et:?} contract ok={act}, model ok={exp} [t={now} {start}..{end} paused={paused} sold={sold}/{gcap} alloc={} ucap={} min={min_t}]", alloc[bi], ucap[bi])); }
                if act { let t = et.unwrap(); alloc[bi] += t; sold += t; minted += t; treas[ai] += amount; *cash.get_mut(&(bi, ai)).unwrap() -= amount; ok_buys += 1; }
            }
            5 => { let t = if r.below(5) != 0 { start + r.below(end - start) } else { t0 + r.below(7_000) }; e.ledger().set_timestamp(t); }
            6 => { let bi = r.below(4) as usize; let c: i128 = match r.below(4) { 0 => -1, 1 => alloc[bi], _ => alloc[bi] + r.below(100_000) as i128 }; let ok = cs.try_set_user_cap(&buyers[bi], &c).is_ok();
                 if ok != (c >= 0) { return Err(std::format!("seed {seed} step {step}: set_user_cap({c}) ok={ok}")); }
                 if ok { ucap[bi] = c; } }
            7 => { match r.below(4) {
                    0 => { let bi = r.below(4) as usize; let v = !cs_wl[bi]; cs.set_whitelist(&buyers[bi], &v); cs_wl[bi] = v; }
                    1 => { let ai = r.below(3) as usize; let v = !supported[ai]; cs.support_asset(&assets[ai], &v); supported[ai] = v; }
                    2 => { rn = 1 + r.below(9) as i128; rd = 1 + r.below(9) as i128; cs.set_asset_rate(&assets[0], &rn, &rd, &7); }
                    _ => { op_price = 1_000_000 + r.below(30_000_000) as i128; op_ts = now.saturating_sub(r.below(5_000)); oc.set(&op_price, &op_ts); } } }
            8 => { if paused { cs.unpause(&owner); paused = false; } else if r.below(4) == 0 { cs.pause(&owner); paused = true; } }
            _ => { if with_reset && r.below(5) == 0 {
                    let ok = cs.try_emergency_reset_sale(&String::from_str(&e, "inv")).is_ok();
                    if ok != paused { return Err(std::format!("seed {seed} step {step}: reset ok={ok} while paused={paused}")); }
                    if ok { sold = 0; } } }
        }
        // invariants
        if cs.total_sold() != sold { return Err(std::format!("seed {seed} step {step}: total_sold {} != model {sold}", cs.total_sold())); }
        let sum_alloc: i128 = (0..4).map(|i| cs.user_allocation(&buyers[i])).sum();
        if tk.total_supply() != minted { return Err(std::format!("seed {seed} step {step}: token supply {} != minted {minted}", tk.total_supply())); }
        for i in 0..4 { if cs.user_allocation(&buyers[i]) != alloc[i] || tk.balance(&buyers[i]) != alloc[i] { return Err(std::format!("seed {seed} step {step}: allocation/balance mismatch for b{i}")); } }
        for ai in 0..4 { if sac::Client::new(&e, &assets[ai]).balance(&treasury) != treas[ai] { return Err(std::format!("seed {seed} step {step}: treasury a{ai} mismatch")); } }
        if !with_reset {
            if sum_alloc != sold { return Err(std::format!("seed {seed} step {step}: Σalloc {sum_alloc} != total_sold {sold}")); }
            if minted > gcap { return Err(std::format!("seed {seed} step {step}: minted {minted} > global cap {gcap}")); }
        } else if minted > gcap { reset_breaks += 1; }
    }
    Ok((ok_buys, reset_breaks))
}

#[test]
fn crowdsale_invariants() {
    let seeds: u64 = std::env::var("SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let mut fails = Vec::new(); let mut ok = 0;
    for s in 1..=seeds { match run(s.wrapping_mul(0x9E37_79B9_7F4A_7C15), 80, false) { Ok((n, _)) => ok += n, Err(m) => fails.push(m) } }
    println!("crowdsale: {seeds} runs x 80 steps, {ok} successful buys, {} failures", fails.len());
    for f in fails.iter().take(10) { println!("  {f}"); }
    // L-02 demonstration: with emergency_reset_sale in the mix, minted supply can exceed the global cap
    let (mut runs_broken, mut total) = (0, 0);
    for s in 1..=seeds.min(100) { total += 1; if let Ok((_, b)) = run(s.wrapping_mul(0xD1B5_4A32_D192_ED03), 120, true) { if b > 0 { runs_broken += 1; } } }
    println!("crowdsale with emergency_reset_sale: minted > global cap in {runs_broken}/{total} runs (L-02)");
    assert!(fails.is_empty());
}
