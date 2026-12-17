//! Third-pass PoCs (compiled Wasm). Fix review v2: adapted to the v2 API.
extern crate std;
use ::payout::{DistributionState as St, PayoutContractClient, PayoutMethod as Pm};
use soroban_sdk::{testutils::{Address as _, EnvTestConfig}, token as sac, Address, Env, Vec};
use std::println;
const PO: &[u8] = include_bytes!("../../target/wasm32v1-none/release/payout.wasm");

fn run(balance_each: i128, payout: i128) -> (bool, bool) {
    let e = Env::new_with_config(EnvTestConfig { capture_snapshot_at_drop: false });
    e.mock_all_auths(); e.cost_estimate().budget().reset_unlimited();
    let owner = Address::generate(&e);
    let base = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    let usdc = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    sac::StellarAssetClient::new(&e, &usdc).mint(&owner, &payout);
    let po = PayoutContractClient::new(&e, &e.register(PO, (&owner, &base, Some(false))));
    let id = po.create_distribution(&(e.ledger().sequence() as u64), &usdc);
    let (a, b) = (Address::generate(&e), Address::generate(&e));
    po.set_investor_balances(&id, &Vec::from_array(&e, [a.clone(), b.clone()]), &Vec::from_array(&e, [balance_each, balance_each]), &Vec::from_array(&e, [Pm::Claim, Pm::Claim]));
    po.set_total_distribution_amount(&id, &payout);
    po.fund_payout_token(&owner, &id, &payout, &usdc);
    po.finalize_snapshot(&id, &(balance_each * 2));
    po.advance_distribution_state(&id, &St::Compute);
    let compute_ok = po.try_compute_payout_amounts(&id, &60).is_ok();
    // v3 (L-10 fixed): the funding view uses I256 — it must answer even for
    // balances that overflowed i128 in v2.
    let view_ok = po.try_get_required_funding_amount(&id).is_ok();
    assert!(view_ok, "L-10: get_required_funding_amount must not overflow");
    let payout_ok = po.try_advance_distribution_state(&id, &St::Payout).is_ok();
    (compute_ok, payout_ok)
}

#[test]
fn l10_proportional_math_overflows() {
    // 18-decimal base token, 1 billion tokens split between two holders; payouts in a 7-decimal stablecoin
    let half = 500_000_000i128 * 10i128.pow(18);
    for usd in [1_000i128, 10_000, 17_000, 18_000, 100_000, 1_000_000] {
        let (c, p) = run(half, usd * 10_000_000);
        println!("| 18-dec base, 1e9 tokens | {usd} USDC | compute ok: {c} | move to Payout ok: {p} |");
    }
    // the live mainnet token (8 decimals, cap 5e13 base units) for comparison
    let (c, p) = run(25_000_000_000_000, 1_000_000_000 * 10_000_000);
    println!("| 8-dec base, full cap 5e13 | 1000000000 USDC | compute ok: {c} | move to Payout ok: {p} |");
}

#[test]
fn l11_manual_amount_for_unregistered_address() {
    use ::payout::DistributionMode;
    let e = Env::new_with_config(EnvTestConfig { capture_snapshot_at_drop: false });
    e.mock_all_auths(); e.cost_estimate().budget().reset_unlimited();
    let owner = Address::generate(&e);
    let base = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    let usdc = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    sac::StellarAssetClient::new(&e, &usdc).mint(&owner, &1_000);
    let po = PayoutContractClient::new(&e, &e.register(PO, (&owner, &base, Some(false))));
    let id = po.create_distribution_with_mode(&(e.ledger().sequence() as u64), &usdc, &DistributionMode::Manual);
    let alice = Address::generate(&e); // never registered with set_investor_balance(s)
    let r = po.try_set_manual_payout_amounts(&id, &Vec::from_array(&e, [alice.clone()]), &Vec::from_array(&e, [1_000i128]));
    println!("v2: set manual amount for unregistered alice accepted? {}", r.is_ok());
    println!("alice payout amount = {}", po.get_payout_amount(&id, &alice));
}
