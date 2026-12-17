//! Fourth-pass PoCs (compiled Wasm). Fix review v2: adapted to the v2 API.
extern crate std;
use ::payout::{DistributionMode, DistributionState as St, PayoutContractClient, PayoutMethod as Pm};
use soroban_sdk::{testutils::{Address as _, EnvTestConfig}, token as sac, Address, Env, Vec};
use std::println;
const PO: &[u8] = include_bytes!("../../target/wasm32v1-none/release/payout.wasm");
fn env() -> Env { let e = Env::new_with_config(EnvTestConfig { capture_snapshot_at_drop: false }); e.mock_all_auths(); e.cost_estimate().budget().reset_unlimited(); e }

#[test]
fn l11_variant_removed_investor_keeps_manual_amount() {
    let e = env();
    let owner = Address::generate(&e);
    let base = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    let usdc = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    sac::StellarAssetClient::new(&e, &usdc).mint(&owner, &1_000);
    let po = PayoutContractClient::new(&e, &e.register(PO, (&owner, &base, Some(false))));
    let id = po.create_distribution_with_mode(&(e.ledger().sequence() as u64), &usdc, &DistributionMode::Manual);
    let bob = Address::generate(&e);
    po.set_investor_balance(&id, &bob, &1, &Pm::Claim);                       // registered
    po.set_manual_payout_amounts(&id, &Vec::from_array(&e, [bob.clone()]), &Vec::from_array(&e, [1_000i128]));
    po.set_investor_balance(&id, &bob, &0, &Pm::Claim);                       // removed again
    po.fund_payout_token(&owner, &id, &1_000, &usdc);
    po.finalize_snapshot(&id, &0);
    po.advance_distribution_state(&id, &St::Compute);
    po.advance_distribution_state(&id, &St::Payout);
    println!("bob payout amount after removal = {}", po.get_payout_amount(&id, &bob));
    println!("bob claim ok? {}", po.try_claim_payout(&bob, &id).is_ok());
    println!("Done ok? {}  owner withdrew = {}", po.try_advance_distribution_state(&id, &St::Done).is_ok(), po.withdraw_unclaimed(&id));
}

#[test]
fn l12_constructor_accepts_account_as_base_token() {
    // Mirrors the live mainnet payout (base_token = an account, team item O2)
    let e = env();
    let owner = Address::generate(&e);
    let account_not_token = Address::generate(&e);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| { e.register(PO, (&owner, &account_not_token, Some(false))); }));
    println!("v2: deploy with an account as base_token accepted? {}", r.is_ok());
}

#[test]
fn views_ignore_state() {
    let e = env();
    let owner = Address::generate(&e);
    let base = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    let usdc = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    let po = PayoutContractClient::new(&e, &e.register(PO, (&owner, &base, Some(false))));
    let id = po.create_distribution_with_mode(&(e.ledger().sequence() as u64), &usdc, &DistributionMode::Manual);
    let a = Address::generate(&e);
    po.set_investor_balance(&id, &a, &1, &Pm::Claim);
    po.set_manual_payout_amounts(&id, &Vec::from_array(&e, [a.clone()]), &Vec::from_array(&e, [500i128]));
    println!("Setup state, nothing funded: get_claimable_amount = {}", po.get_claimable_amount(&id, &a));
}
