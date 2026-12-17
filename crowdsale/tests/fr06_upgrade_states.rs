//! FR-06 regression: a distribution created by the LIVE v1 payout and still
//! open when the contract upgrades to v2 lacks v2 index/counter records. v2
//! must not read the missing records as "nothing to do" and close it unpaid —
//! every v2 entry point rejects the legacy distribution instead. Runbook rule:
//! upgrade only when every distribution is Done (true on live).
//! Live Wasm: tests/wasm/live/ (downloaded from mainnet).
//! v2 Wasm: tests/wasm/v2/ (built from this tree).
//! Run: cargo test -p crowdsale --test fr06_upgrade_states -- --nocapture
extern crate std;
use ::payout::{DistributionState as St, PayoutContractClient, PayoutMethod as Pm};
use soroban_sdk::{testutils::Address as _, token as sac, vec, Address, Env, IntoVal, String, Symbol, Val, Vec};
use std::println;
const TK1: &[u8] = include_bytes!("wasm/live/token.wasm");
const PO1: &[u8] = include_bytes!("wasm/live/payout.wasm");
const PO2: &[u8] = include_bytes!("wasm/v2/payout.wasm");

struct W { e: Env, po: Address, usdc: Address, owner: Address, a: Address, b: Address, d: u64 }
impl W {
    fn c(&self) -> PayoutContractClient<'_> { PayoutContractClient::new(&self.e, &self.po) }
    fn bal(&self, x: &Address) -> i128 { sac::Client::new(&self.e, &self.usdc).balance(x) }
    fn v1_compute(&self) {
        let args: Vec<Val> = vec![&self.e, self.d.into_val(&self.e), 400i128.into_val(&self.e)];
        self.e.invoke_contract::<()>(&self.po, &Symbol::new(&self.e, "compute_payout_amounts"), args);
    }
    fn upgrade(&self) { let h = self.e.deployer().upload_contract_wasm(PO2); self.c().upgrade(&h, &self.owner); assert_eq!(self.c().version(), 3); }
}
/// v1 distribution in Setup: A holds 300, B holds 100 (both Claim), total 400, funded 400.
fn v1_setup() -> W {
    let e = Env::default(); e.mock_all_auths(); e.cost_estimate().budget().reset_unlimited();
    let (owner, a, b) = (Address::generate(&e), Address::generate(&e), Address::generate(&e));
    let tk = e.register(TK1, (&owner, &1_000_000i128, String::from_str(&e, "T"), String::from_str(&e, "T"), 8u32, Some(false)));
    let t = ::token::TokenContractClient::new(&e, &tk); t.mint(&owner, &a, &300); t.mint(&owner, &b, &100);
    let usdc = e.register_stellar_asset_contract_v2(Address::generate(&e)).address();
    sac::StellarAssetClient::new(&e, &usdc).mint(&owner, &400);
    let po = e.register(PO1, (&owner, &tk, Some(false)));
    let c = PayoutContractClient::new(&e, &po);
    let d = c.create_distribution(&0, &usdc);
    c.take_onchain_snapshot(&d, &vec![&e, a.clone(), b.clone()], &vec![&e, Pm::Claim, Pm::Claim]);
    c.set_total_distribution_amount(&d, &400);
    c.fund_payout_token(&owner, &d, &400, &usdc);
    W { e: e.clone(), po, usdc, owner, a, b, d }
}
fn v1_payout() -> W { let w = v1_setup(); w.c().advance_distribution_state(&w.d, &St::Compute); w.v1_compute(); w.c().advance_distribution_state(&w.d, &St::Payout); w }

// ---- positive cases: a legacy distribution is frozen; nothing may close it unpaid ----
/// `from` labels the v1 state the distribution was in at upgrade.
fn assert_legacy_frozen(w: &W, from: &str) {
    let c = w.c();
    let compute = c.try_compute_payout_amounts(&w.d, &60).is_ok();
    let to_payout = c.try_advance_distribution_state(&w.d, &St::Payout).is_ok();
    let claim_rejected = c.try_claim_payout(&w.a, &w.d).is_err();
    let to_done = c.try_advance_distribution_state(&w.d, &St::Done).is_ok();
    let wd = c.try_withdraw_unclaimed(&w.d).ok().and_then(|x| x.ok());
    println!("{from} at upgrade: v2 compute={compute} ->Payout={to_payout} claimA_rejected={claim_rejected} ->Done={to_done} withdraw={wd:?}");
    assert!(!compute && !to_payout && !to_done && wd.is_none(),
        "{from}: every v2 path must reject the legacy distribution");
    assert!(claim_rejected, "claims on legacy distributions are blocked, not paid-empty");
}
#[test] fn fr06_open_in_payout_is_frozen() {
    let w = v1_payout(); w.c().claim_payout(&w.a, &w.d); w.upgrade();
    assert!(w.c().try_claim_payout(&w.b, &w.d).is_err(), "v2 refuses claims on legacy records");
    assert!(w.c().try_advance_distribution_state(&w.d, &St::Done).is_err(), "cannot close unpaid");
    println!("Payout at upgrade: legacy distribution frozen, B cannot be silently zeroed");
}
#[test] fn fr06_open_in_compute_before_amounts_is_frozen() { let w = v1_setup(); w.c().advance_distribution_state(&w.d, &St::Compute); w.upgrade(); assert_legacy_frozen(&w, "Compute"); }
#[test] fn fr06_open_in_setup_is_frozen() {
    let w = v1_setup(); w.upgrade();
    assert!(w.c().try_finalize_snapshot(&w.d, &400).is_err(), "finalize on legacy rejected");
    assert!(w.c().try_advance_distribution_state(&w.d, &St::Compute).is_err(), "advance on legacy rejected");
    assert_legacy_frozen(&w, "Setup");
}
#[test] fn fr06_open_in_compute_after_amounts_is_frozen() { let w = v1_setup(); w.c().advance_distribution_state(&w.d, &St::Compute); w.v1_compute(); w.upgrade(); assert_legacy_frozen(&w, "Compute (v1 amounts set)"); }

// ---- negative cases ----
/// Same distribution, no upgrade: v1 refuses Done while B is unpaid.
#[test] fn fr06neg_without_upgrade_gate_holds() {
    let w = v1_payout(); w.c().claim_payout(&w.a, &w.d);
    assert!(w.c().try_advance_distribution_state(&w.d, &St::Done).is_err());
    w.c().claim_payout(&w.b, &w.d); assert_eq!(w.bal(&w.b), 100); w.c().advance_distribution_state(&w.d, &St::Done);
}
/// Everyone paid and Done before the upgrade: nothing is left to lose, and the
/// owner can still recover the pool afterwards (withdraw_unclaimed is not gated).
#[test] fn fr06neg_done_before_upgrade_is_safe() {
    let w = v1_payout(); w.c().claim_payout(&w.a, &w.d); w.c().claim_payout(&w.b, &w.d); w.c().advance_distribution_state(&w.d, &St::Done); w.upgrade();
    assert_eq!((w.bal(&w.a), w.bal(&w.b), w.bal(&w.po)), (300, 100, 0)); assert!(w.c().has_been_paid(&w.d, &w.b));
}
/// Same shape created after the upgrade: v2 has counters and refuses Done while B is unpaid.
#[test] fn fr06neg_created_after_upgrade_gate_holds() {
    let w = v1_setup(); w.upgrade(); let c = w.c();
    sac::StellarAssetClient::new(&w.e, &w.usdc).mint(&w.owner, &400);
    let d = c.create_distribution(&0, &w.usdc);
    c.take_onchain_snapshot(&d, &vec![&w.e, w.a.clone(), w.b.clone()], &vec![&w.e, Pm::Claim, Pm::Claim]);
    c.set_total_distribution_amount(&d, &400); c.fund_payout_token(&w.owner, &d, &400, &w.usdc);
    c.finalize_snapshot(&d, &400); c.advance_distribution_state(&d, &St::Compute); c.compute_payout_amounts(&d, &60); c.advance_distribution_state(&d, &St::Payout);
    c.claim_payout(&w.a, &d); assert!(c.try_advance_distribution_state(&d, &St::Done).is_err());
    c.claim_payout(&w.b, &d); c.advance_distribution_state(&d, &St::Done);
}
/// Open in Payout at upgrade: the runbook requires all distributions Done before
/// upgrade precisely because v2 freezes stragglers instead of paying them nothing.
#[test] fn fr06neg_straggler_claims_are_blocked_not_emptied() {
    let w = v1_payout(); w.c().claim_payout(&w.a, &w.d); w.upgrade();
    assert!(w.c().try_claim_payout(&w.b, &w.d).is_err(), "legacy claims rejected, not zeroed");
    assert_eq!(w.bal(&w.b), 0, "b is unpaid but never marked paid");
    assert!(!w.c().has_been_paid(&w.d, &w.b));
}
