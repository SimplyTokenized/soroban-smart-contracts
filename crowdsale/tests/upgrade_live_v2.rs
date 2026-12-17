//! Fix review (L-13, H-01/L-15 config meaning): upgrade from the LIVE mainnet Wasm (saved 8 Dec 2026,
//! evidence/live-wasm-2026-12-08: token a184b039, crowdsale 70469cb9, payout 1563a016) to the client's
//! v2 build (commit 2d72dd1). Live-like state: 8-decimal token, sale price 5/1, USDC (7 decimals)
//! priced through a Reflector-style oracle (D-02), plus one manual-rate asset and one asset that relies
//! on the v1 global-price fallback. A payout distribution is in Payout with one investor still unpaid.
//! v1 functions whose signature changed in v2 are called raw.
//! v3 (this tree): the open v1 distribution hits the FR-06 guard — readable
//! but frozen (claims/transitions blocked); new v3 distributions work.
extern crate std;
use ::crowdsale::{Asset, CrowdsaleContractClient, PriceData};
use ::payout::{DistributionState as St, PayoutContractClient, PayoutMethod as Pm};
use ::token::TokenContractClient;
use soroban_sdk::{contract, contractimpl, testutils::{Address as _, EnvTestConfig, Ledger as _}, token as sac, vec, Address, Env, IntoVal, String, Symbol, Val, Vec};
use std::println;

const TK1: &[u8] = include_bytes!("wasm/live/token.wasm");
const CS1: &[u8] = include_bytes!("wasm/live/crowdsale.wasm");
const PO1: &[u8] = include_bytes!("wasm/live/payout.wasm");
const TK2: &[u8] = include_bytes!("wasm/v2/token.wasm");
const CS2: &[u8] = include_bytes!("wasm/v2/crowdsale.wasm");
const PO2: &[u8] = include_bytes!("wasm/v2/payout.wasm");

#[contract] pub struct Reflector;
#[contractimpl] impl Reflector {
    pub fn lastprice(e: Env, _a: Asset) -> Option<PriceData> { Some(PriceData { price: 100_000_000_000_000, timestamp: e.ledger().timestamp() - 60 }) } // 1.0, 14 decimals (USDC = base asset)
    pub fn decimals(_e: Env) -> u32 { 14 }
}

fn ok<T, E>(r: &Result<T, E>) -> &'static str { if r.is_ok() { "ok" } else { "**FAILS**" } }
fn v1_buy(e: &Env, cs: &Address, buyer: &Address, asset: &Address, amount: i128) {
    let args: Vec<Val> = vec![e, buyer.into_val(e), asset.into_val(e), amount.into_val(e)];
    e.invoke_contract::<()>(cs, &Symbol::new(e, "buy"), args);
}

#[test]
fn upgrade_live_v1_to_client_v2() {
    let e = Env::new_with_config(EnvTestConfig { capture_snapshot_at_drop: false });
    e.mock_all_auths(); e.cost_estimate().budget().reset_unlimited();
    e.ledger().with_mut(|l| l.timestamp = 1_796_662_276);
    let owner = Address::generate(&e); let buyer = Address::generate(&e); let treasury = Address::generate(&e);
    let (inv1, inv2) = (Address::generate(&e), Address::generate(&e));

    // ---- v1 (live Wasm) with live-like state ----
    let tk_id = e.register(TK1, (&owner, &50_000_000_000_000i128, String::from_str(&e, "T"), String::from_str(&e, "T"), 8u32, Some(false)));
    let tk = TokenContractClient::new(&e, &tk_id);
    let cs_id = e.register(CS1, (&owner, &tk_id, &treasury, Some(false)));
    let cs = CrowdsaleContractClient::new(&e, &cs_id);
    tk.set_minter(&cs_id, &true);
    let issuer = Address::generate(&e);
    let usdc = e.register_stellar_asset_contract_v2(issuer.clone()).address();      // oracle-priced (live)
    let eurc = e.register_stellar_asset_contract_v2(issuer.clone()).address();      // manual rate 1/1, 7 decimals
    let other = e.register_stellar_asset_contract_v2(issuer.clone()).address();     // supported, no rate: v1 global fallback
    for a in [&usdc, &eurc, &other] { sac::StellarAssetClient::new(&e, a).mint(&buyer, &10_000_0000000); }
    sac::StellarAssetClient::new(&e, &usdc).mint(&owner, &10_000_0000000);
    let t = e.ledger().timestamp();
    cs.open_sale(&(t - 10), &(t + 10_000_000), &5, &1, &50_000_000_000_000, &0);
    for a in [&usdc, &eurc, &other] { cs.support_asset(a, &true); }
    let oracle = e.register(Reflector, ());
    cs.set_asset_oracle(&usdc, &oracle, &Asset::Stellar(usdc.clone()));
    cs.set_asset_rate(&eurc, &1, &1, &7);
    let q1 = [cs.calculate_tokens(&usdc, &1_0000000), cs.calculate_tokens(&eurc, &1_0000000), cs.calculate_tokens(&other, &1_0000000)];
    v1_buy(&e, &cs_id, &buyer, &usdc, 100_0000000);
    tk.mint(&owner, &inv1, &300); tk.mint(&owner, &inv2, &100);
    let (sold, bal_buyer, supply) = (cs.total_sold(), tk.balance(&buyer), tk.total_supply());

    let po_id = e.register(PO1, (&owner, &tk_id, Some(false)));
    let po = PayoutContractClient::new(&e, &po_id);
    let d = po.create_distribution(&0, &usdc);
    po.take_onchain_snapshot(&d, &Vec::from_array(&e, [inv1.clone(), inv2.clone()]), &Vec::from_array(&e, [Pm::Claim, Pm::Claim]));
    po.set_total_distribution_amount(&d, &400);
    po.fund_payout_token(&owner, &d, &400, &usdc);
    po.advance_distribution_state(&d, &St::Compute);
    { let args: Vec<Val> = vec![&e, d.into_val(&e), 400i128.into_val(&e)];
      e.invoke_contract::<()>(&po_id, &Symbol::new(&e, "compute_payout_amounts"), args); }
    po.advance_distribution_state(&d, &St::Payout);
    po.claim_payout(&inv1, &d); // inv2 (100) still owed at upgrade time

    // ---- upgrade all three to the client's v2 ----
    let (h_tk, h_cs, h_po) = (e.deployer().upload_contract_wasm(TK2), e.deployer().upload_contract_wasm(CS2), e.deployer().upload_contract_wasm(PO2));
    tk.upgrade(&h_tk, &owner); cs.upgrade(&h_cs, &owner); po.upgrade(&h_po, &owner);
    let q2 = [cs.calculate_tokens(&usdc, &1_0000000), cs.calculate_tokens(&eurc, &1_0000000), cs.calculate_tokens(&other, &1_0000000)];

    println!("\n| Check after upgrading live v1 → client v2 | Result |\n|---|---|");
    println!("| token: balances, supply, cap, crowdsale minter role unchanged | {} |", if tk.balance(&buyer) == bal_buyer && tk.total_supply() == supply && tk.cap() == 50_000_000_000_000 && tk.is_minter(&cs_id) { "ok" } else { "**CHANGED**" });
    println!("| token / crowdsale / payout `version()` | {} / {} / {} |", tk.version(), cs.version(), po.version());
    println!("| crowdsale: total_sold and allocation unchanged | {} |", if cs.total_sold() == sold && cs.user_allocation(&buyer) == sold { "ok" } else { "**CHANGED**" });
    println!("| crowdsale: quote for 1 USDC (oracle, stored price 5/1): before → after (token base units, 8 dec) | {} → {} (×{}) |", q1[0], q2[0], if q1[0] > 0 { q2[0] as f64 / q1[0] as f64 } else { 0.0 });
    println!("| crowdsale: quote for 1 EURC (manual rate 1/1): before → after | {} → {} (×{}) |", q1[1], q2[1], if q1[1] > 0 { q2[1] as f64 / q1[1] as f64 } else { 0.0 });
    println!("| crowdsale: quote for 1 unit of an asset using the v1 global-price fallback: before → after | {} → {} |", q1[2], q2[2]);
    println!("| crowdsale: buy with USDC after upgrade | {} |", ok(&cs.try_buy(&buyer, &usdc, &1_0000000, &0)));
    println!("| crowdsale: buy with the fallback asset after upgrade | {} |", ok(&cs.try_buy(&buyer, &other, &1_0000000, &0)));
    println!("| payout: existing distribution readable | {} |", ok(&po.try_get_distribution(&d)));
    println!("| payout: `get_investor_list` (legacy list) has 2 investors | {} |", po.try_get_investor_list(&d).map(|r| r.map(|l| l.len() == 2).unwrap_or(false)).unwrap_or(false));
    println!("| payout: `get_total_claimable` (100 still owed to inv2) | {} |", po.get_total_claimable(&d));
    let done_before_inv2 = po.try_advance_distribution_state(&d, &St::Done).is_ok();
    println!("| payout: owner can move to Done **before** inv2 has claimed (v1 distribution has no counters) | {} |", done_before_inv2);
    if done_before_inv2 {
        let w = po.try_withdraw_unclaimed(&d);
        println!("| payout: owner withdraws unclaimed (inv2's 100) | {} ({:?}) |", ok(&w), w.ok().map(|x| x.ok()));
        println!("| payout: inv2 claims afterwards | {} |", ok(&po.try_claim_payout(&inv2, &d)));
    } else {
        // v3 (FR-06): the pre-v2 distribution is frozen — the claim and every
        // transition are rejected; only the views above still answer.
        let inv2_claim = po.try_claim_payout(&inv2, &d);
        println!("| payout: inv2 claims the 100 still owed (v3: blocked, FR-06) | {} |", ok(&inv2_claim));
        assert!(inv2_claim.is_err(), "FR-06: pre-v2 distributions must be frozen");
    }
    assert!(!done_before_inv2, "FR-06: Done must be blocked while a claim is open");
    println!("| payout: create and run a new v2 distribution | {} |", ok(&po.try_create_distribution(&0, &usdc)));
    println!("| inv2 USDC balance at the end | {} |", sac::Client::new(&e, &usdc).balance(&inv2));
}
