// Fix-review regression tests for the v1.1 audit findings (FR-01..FR-06).
// Adapted from the auditor's PoCs in poc-fix-review.zip: the positive cases
// asserted the *vulnerable* behavior at 2d72dd1 — here they assert the fixed
// behavior instead. Run: cargo test -p payout fr0 -- --nocapture
#![cfg(test)]
extern crate std;
use crate::{DataKey, DistributionState, PayoutContract, PayoutContractClient, PayoutMethod};
use soroban_sdk::{
    testutils::{storage::{Instance as _, Persistent as _}, Address as _, Ledger},
    token, Address, Env, Vec,
};

fn setup<'a>(e: &Env) -> (Address, token::Client<'a>, PayoutContractClient<'a>, Address) {
    let admin = Address::generate(e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let tok = token::Client::new(e, &sac.address());
    token::StellarAssetClient::new(e, &tok.address).mint(&admin, &1_000_000);
    let owner = Address::generate(e);
    let id = e.register(PayoutContract, (&owner, &tok.address, None::<bool>));
    (admin, tok, PayoutContractClient::new(e, &id), owner)
}

/// FR-01 (fixed): set_payout_deadline rejects a deadline in the past and can
/// only move a deadline later, so the owner can no longer expire every unpaid
/// Claim investor at once and take their entitlement.
#[test]
fn fr01_past_deadline_rejected_and_monotonic() {
    let e = Env::default();
    e.mock_all_auths();
    e.ledger().set_timestamp(1_000_000);
    let (admin, tok, c, _owner) = setup(&e);
    let a = Address::generate(&e);
    let b = Address::generate(&e);

    let id = c.create_distribution(&0, &tok.address);
    c.set_investor_balances(
        &id,
        &Vec::from_array(&e, [a.clone(), b.clone()]),
        &Vec::from_array(&e, [1i128, 1i128]),
        &Vec::from_array(&e, [PayoutMethod::Claim, PayoutMethod::Claim]),
    );
    c.set_total_distribution_amount(&id, &1000);
    c.finalize_snapshot(&id, &2);
    c.advance_distribution_state(&id, &DistributionState::Compute);
    c.fund_payout_token(&admin, &id, &1000, &tok.address);
    c.compute_payout_amounts(&id, &60);
    // FR-01 (follow-up): a deadline cannot be set during Compute — it could
    // pass before investors are able to claim.
    assert!(c
        .try_set_payout_deadline(&id, &(1_000_000 + 30 * 86_400))
        .is_err());
    c.advance_distribution_state(&id, &DistributionState::Payout);
    c.claim_payout(&a, &id); // a claims 500

    // A deadline in the past is rejected outright.
    assert!(c.try_set_payout_deadline(&id, &0).is_err());
    assert!(c.try_set_payout_deadline(&id, &999_999).is_err());
    // A deadline must include a minimum claim period from now.
    assert!(c.try_set_payout_deadline(&id, &(1_000_000 + 60)).is_err());
    // A valid deadline is accepted, and can only move later.
    c.set_payout_deadline(&id, &(1_000_000 + 30 * 86_400));
    assert!(c.try_set_payout_deadline(&id, &(1_000_000 + 10 * 86_400)).is_err());
    c.set_payout_deadline(&id, &(1_000_000 + 40 * 86_400));

    // b stays un-expired and can still claim.
    assert!(c.try_expire_payout(&id, &b).is_err());
    c.claim_payout(&b, &id);
    assert_eq!(tok.balance(&b), 500);
}

/// FR-09 (fixed): a deadline too far in the future is rejected — the setter is
/// monotonic-later, so a deadline entered in milliseconds could never be
/// corrected. The upper bound is ~1 year from now.
#[test]
fn fr09_deadline_horizon_capped() {
    let e = Env::default();
    e.mock_all_auths();
    e.ledger().set_timestamp(1_000_000);
    let (_admin, _tok, c, _owner, _a, _b, id) = claim_pair(&e);

    // Inside the horizon still works.
    c.set_payout_deadline(&id, &(1_000_000 + 300 * 86_400));
    // Beyond ~366 days is rejected — including the milliseconds typo.
    assert!(c
        .try_set_payout_deadline(&id, &(1_000_000 + 400 * 86_400))
        .is_err());
    assert!(c
        .try_set_payout_deadline(&id, &((1_000_000 + 30 * 86_400) * 1_000))
        .is_err());
    // A valid extension inside the horizon is still accepted.
    c.set_payout_deadline(&id, &(1_000_000 + 350 * 86_400));
}

/// FR-02 (fixed): SnapshotFinalized is cleared when investors are registered
/// after finalize_snapshot, so the M-01 total check can no longer be bypassed
/// on the way to Compute.
#[test]
fn fr02_snapshot_change_clears_finalized_flag() {
    let e = Env::default();
    e.mock_all_auths();
    let (_admin, tok, c, _owner) = setup(&e);
    let a = Address::generate(&e);
    let x = Address::generate(&e);

    let id = c.create_distribution(&0, &tok.address);
    c.set_investor_balances(
        &id,
        &Vec::from_array(&e, [a.clone()]),
        &Vec::from_array(&e, [100i128]),
        &Vec::from_array(&e, [PayoutMethod::Claim]),
    );
    c.set_total_distribution_amount(&id, &1000);
    c.finalize_snapshot(&id, &100); // attested total = 100
    // Single-setter path — it must clear the flag exactly like the batch path.
    c.set_investor_balance(&id, &x, &900, &PayoutMethod::Claim);

    // The flag was cleared by the registration: Compute is blocked until the
    // operator re-attests the new recorded total.
    assert!(c.try_advance_distribution_state(&id, &DistributionState::Compute).is_err());
    assert!(c.try_finalize_snapshot(&id, &100).is_err(), "stale attestation rejected");
    c.finalize_snapshot(&id, &1000);
    c.advance_distribution_state(&id, &DistributionState::Compute);
    assert_eq!(c.get_distribution(&id).state, DistributionState::Compute);
}

/// FR-03 = L-06 re-test (fixed): _bump_ttl extends the bounded config keys and
/// every write path renews the records it touches, so a distribution record
/// created under mainnet TTL settings is extended at creation.
#[test]
fn fr03_l06_persistent_records_extended() {
    let e = Env::default();
    e.mock_all_auths();
    e.ledger().with_mut(|li| {
        li.sequence_number = 1_000;
        li.min_persistent_entry_ttl = 2_073_600; // mainnet, measured 2026-12-07
        li.max_entry_ttl = 3_110_400;
    });
    let (_admin, tok, c, _owner) = setup(&e);
    let id = c.create_distribution(&0, &tok.address);

    // ~104 days of activity that does not touch distribution 1.
    e.ledger().with_mut(|li| li.sequence_number += 1_500_000);
    c.add_to_whitelist(&Address::generate(&e)); // mutating call -> _bump_ttl
    let (inst, dist) = e.as_contract(&c.address, || {
        (
            e.storage().instance().get_ttl(),
            e.storage().persistent().get_ttl(&DataKey::Distribution(id)),
        )
    });
    std::println!("instance TTL {inst}, Distribution({id}) TTL {dist}");
    assert!(inst >= 3_000_000, "instance was extended");
    // Created with the target TTL (3,110,400) and untouched for 1.5M ledgers:
    // ~1.6M remain — before the fix it was ~573K and heading for archival.
    assert!(dist > 1_500_000, "distribution record was extended at creation");
}

/// FR-04 (fixed): batch_mark_payout_as_paid no longer counts a Bank investor
/// whose payout amount is 0 towards PaidCount. The O(1) Done check therefore
/// still blocks while the Claim investor is unpaid.
#[test]
fn fr04_zero_amount_bank_mark_does_not_close() {
    let e = Env::default();
    e.mock_all_auths();
    let (admin, tok, c, _owner) = setup(&e);
    let a = Address::generate(&e); // Claim, real entitlement
    let b = Address::generate(&e); // Bank, tiny balance -> amount rounds to 0

    let id = c.create_distribution(&0, &tok.address);
    c.set_investor_balances(
        &id,
        &Vec::from_array(&e, [a.clone(), b.clone()]),
        &Vec::from_array(&e, [1_000_000i128, 1i128]),
        &Vec::from_array(&e, [PayoutMethod::Claim, PayoutMethod::Bank]),
    );
    c.set_total_distribution_amount(&id, &1000);
    c.finalize_snapshot(&id, &1_000_001);
    c.advance_distribution_state(&id, &DistributionState::Compute);
    c.fund_payout_token(&admin, &id, &1000, &tok.address);
    c.compute_payout_amounts(&id, &60);
    c.advance_distribution_state(&id, &DistributionState::Payout);

    // a has NOT claimed. The zero-amount Bank mark still resolves b (so it is
    // not double-marked) but does not count towards the paid total.
    c.batch_mark_payout_as_paid(&id, &Vec::from_array(&e, [b.clone()]));
    assert!(c.has_been_paid(&id, &b));
    assert!(c.try_advance_distribution_state(&id, &DistributionState::Done).is_err());

    // Once a claims, the distribution closes normally and nothing is lost.
    c.claim_payout(&a, &id);
    c.advance_distribution_state(&id, &DistributionState::Done);
    assert_eq!(tok.balance(&a), 999, "a keeps its entitlement");
}

/// FR-05 (fixed): finalize_snapshot rejects a Proportional distribution whose
/// total distribution amount was never set, and rejects an empty snapshot —
/// the distribution can no longer reach Compute in a configuration that
/// would lock funded tokens.
#[test]
fn fr05_missing_total_rejected_at_finalize() {
    let e = Env::default();
    e.mock_all_auths();
    let (admin, tok, c, _owner) = setup(&e);
    let a = Address::generate(&e);
    let id = c.create_distribution(&0, &tok.address);

    // Empty snapshot rejected.
    assert!(c.try_finalize_snapshot(&id, &0).is_err());

    c.set_investor_balances(
        &id,
        &Vec::from_array(&e, [a.clone()]),
        &Vec::from_array(&e, [100i128]),
        &Vec::from_array(&e, [PayoutMethod::Claim]),
    );
    // Proportional distribution without a total amount: finalize rejected.
    assert!(c.try_finalize_snapshot(&id, &100).is_err());

    // Still recoverable in Setup: set the total, finalize, complete normally.
    c.set_total_distribution_amount(&id, &1000);
    c.finalize_snapshot(&id, &100);
    c.advance_distribution_state(&id, &DistributionState::Compute);
    c.fund_payout_token(&admin, &id, &1000, &tok.address);
    c.compute_payout_amounts(&id, &60);
    c.advance_distribution_state(&id, &DistributionState::Payout);
    c.claim_payout(&a, &id);
    c.advance_distribution_state(&id, &DistributionState::Done);
    assert_eq!(tok.balance(&a), 1000);
}

/// FR-05 (follow-up): the total can still be changed after finalize_snapshot —
/// setting it to 0 afterwards is caught when moving to Compute, so the
/// distribution can no longer be locked.
#[test]
fn fr05_total_zeroed_after_finalize_blocked_at_compute() {
    let e = Env::default();
    e.mock_all_auths();
    let (_admin, tok, c, _owner) = setup(&e);
    let a = Address::generate(&e);
    let id = c.create_distribution(&0, &tok.address);
    c.set_investor_balances(
        &id,
        &Vec::from_array(&e, [a.clone()]),
        &Vec::from_array(&e, [100i128]),
        &Vec::from_array(&e, [PayoutMethod::Claim]),
    );
    c.set_total_distribution_amount(&id, &1000);
    c.finalize_snapshot(&id, &100);

    // The total is set to 0 after finalizing — the Compute gate re-checks.
    c.set_total_distribution_amount(&id, &0);
    assert!(c
        .try_advance_distribution_state(&id, &DistributionState::Compute)
        .is_err());
    c.set_total_distribution_amount(&id, &500);
    c.advance_distribution_state(&id, &DistributionState::Compute);
    assert_eq!(c.get_distribution(&id).state, DistributionState::Compute);
}

/// FR-05 boundary: the empty-snapshot gate applies to Proportional only — a
/// Manual distribution pays from per-investor amounts, so an empty snapshot
/// can still finalize (auditor's round4 L-11 scenario).
#[test]
fn fr05_manual_mode_empty_snapshot_finalizes() {
    let e = Env::default();
    e.mock_all_auths();
    let (admin, tok, c, _owner) = setup(&e);
    let bob = Address::generate(&e);

    let id = c.create_distribution_with_mode(&0, &tok.address, &crate::DistributionMode::Manual);
    c.set_investor_balance(&id, &bob, &1, &PayoutMethod::Claim);
    c.set_manual_payout_amounts(&id, &Vec::from_array(&e, [bob.clone()]), &Vec::from_array(&e, [1_000i128]));
    c.set_investor_balance(&id, &bob, &0, &PayoutMethod::Claim); // removed again
    c.fund_payout_token(&admin, &id, &1_000, &tok.address);
    c.finalize_snapshot(&id, &0); // Manual: empty snapshot is valid
    c.advance_distribution_state(&id, &DistributionState::Compute);
    c.advance_distribution_state(&id, &DistributionState::Payout);
    c.advance_distribution_state(&id, &DistributionState::Done);
    assert_eq!(c.withdraw_unclaimed(&id), 1000);
}

// ---------------------------------------------------------------------------
// Negative PoCs (fp-check, fix review): the same scenarios without the trigger.
// ---------------------------------------------------------------------------

fn claim_pair<'a>(e: &Env) -> (Address, token::Client<'a>, PayoutContractClient<'a>, Address, Address, Address, u64) {
    let (admin, tok, c, owner) = setup(e);
    let a = Address::generate(e);
    let b = Address::generate(e);
    let id = c.create_distribution(&0, &tok.address);
    c.set_investor_balances(&id, &Vec::from_array(e, [a.clone(), b.clone()]), &Vec::from_array(e, [1i128, 1i128]),
        &Vec::from_array(e, [PayoutMethod::Claim, PayoutMethod::Claim]));
    c.set_total_distribution_amount(&id, &1000);
    c.finalize_snapshot(&id, &2);
    c.advance_distribution_state(&id, &DistributionState::Compute);
    c.fund_payout_token(&admin, &id, &1000, &tok.address);
    c.compute_payout_amounts(&id, &60);
    c.advance_distribution_state(&id, &DistributionState::Payout);
    (admin, tok, c, owner, a, b, id)
}

/// FR-01 negative: with a FUTURE deadline, expire is rejected until it passes, and Done stays
/// blocked while b is unpaid.
#[test]
fn fr01neg_future_deadline_protects_until_it_passes() {
    let e = Env::default();
    e.mock_all_auths();
    e.ledger().set_timestamp(1_000_000);
    let (_admin, _tok, c, _owner, a, b, id) = claim_pair(&e);
    c.claim_payout(&a, &id);
    c.set_payout_deadline(&id, &(1_000_000 + 30 * 86_400));
    assert!(c.try_expire_payout(&id, &b).is_err(), "expire before deadline rejected");
    assert!(c.try_advance_distribution_state(&id, &DistributionState::Done).is_err(), "Done blocked while b unpaid");
    assert!(c.try_claim_payout(&b, &id).is_ok(), "b can still claim before the deadline");
}

/// FR-02 negative: when nothing is registered after finalize_snapshot, a wrong expected total is
/// rejected and Compute needs the flag.
#[test]
fn fr02neg_finalize_checks_hold_without_later_registration() {
    let e = Env::default();
    e.mock_all_auths();
    let (_admin, tok, c, _owner) = setup(&e);
    let a = Address::generate(&e);
    let id = c.create_distribution(&0, &tok.address);
    c.set_investor_balances(&id, &Vec::from_array(&e, [a.clone()]), &Vec::from_array(&e, [100i128]), &Vec::from_array(&e, [PayoutMethod::Claim]));
    c.set_total_distribution_amount(&id, &1000);
    assert!(c.try_advance_distribution_state(&id, &DistributionState::Compute).is_err(), "Compute needs finalize");
    assert!(c.try_finalize_snapshot(&id, &99).is_err(), "wrong expected total rejected");
    let recorded = c.get_distribution(&id).total_snapshot_balance;
    assert!(c.try_finalize_snapshot(&id, &recorded).is_ok(), "owner can attest the recorded total");
}

/// FR-03 negative control: keys touched by a call are renewed. fund_payout_token
/// rewrites and extends Distribution(id), and take_onchain_snapshot extends
/// BASE_TOKEN_KEY — after a 1.5M-ledger jump both are at the target TTL.
#[test]
fn fr03neg_extended_keys_are_renewed_on_write() {
    let e = Env::default();
    e.mock_all_auths();
    e.ledger().with_mut(|li| { li.sequence_number = 1_000; li.min_persistent_entry_ttl = 2_073_600; li.max_entry_ttl = 3_110_400; });
    let (admin, tok, c, _owner) = setup(&e);
    let id = c.create_distribution(&0, &tok.address);
    e.ledger().with_mut(|li| li.sequence_number += 1_500_000);
    c.fund_payout_token(&admin, &id, &10, &tok.address); // rewrites Distribution(id)
    c.take_onchain_snapshot(&id, &Vec::from_array(&e, [Address::generate(&e)]), &Vec::from_array(&e, [PayoutMethod::Claim])); // extends BASE_TOKEN_KEY
    let (base_ttl, dist_ttl) = e.as_contract(&c.address, || {
        (e.storage().persistent().get_ttl(&soroban_sdk::Bytes::from_slice(&e, b"base_token")),
         e.storage().persistent().get_ttl(&DataKey::Distribution(id)))
    });
    std::println!("BASE_TOKEN_KEY TTL {base_ttl}, Distribution({id}) TTL after rewrite {dist_ttl}");
    assert!(base_ttl >= 3_000_000 && dist_ttl >= 3_000_000);
}

/// FR-04 negatives: (a) same set-up without marking the zero-amount Bank investor: Done is
/// rejected; (b) marking a Bank investor with a POSITIVE amount while a Claim investor is unpaid:
/// Done is rejected.
#[test]
fn fr04neg_done_gate_holds_without_zero_amount_mark() {
    for bank_balance in [1i128, 500_000i128] {
        let e = Env::default();
        e.mock_all_auths();
        let (admin, tok, c, _owner) = setup(&e);
        let a = Address::generate(&e);
        let b = Address::generate(&e);
        let id = c.create_distribution(&0, &tok.address);
        c.set_investor_balances(&id, &Vec::from_array(&e, [a.clone(), b.clone()]), &Vec::from_array(&e, [1_000_000i128, bank_balance]),
            &Vec::from_array(&e, [PayoutMethod::Claim, PayoutMethod::Bank]));
        c.set_total_distribution_amount(&id, &1000);
        c.finalize_snapshot(&id, &(1_000_000 + bank_balance));
        c.advance_distribution_state(&id, &DistributionState::Compute);
        c.fund_payout_token(&admin, &id, &1000, &tok.address);
        c.compute_payout_amounts(&id, &60);
        c.advance_distribution_state(&id, &DistributionState::Payout);
        if bank_balance == 1 {
            assert!(c.try_advance_distribution_state(&id, &DistributionState::Done).is_err(), "(a) no mark: Done blocked");
        } else {
            assert!(c.get_payout_amount(&id, &b) > 0);
            c.batch_mark_payout_as_paid(&id, &Vec::from_array(&e, [b.clone()]));
            assert!(c.try_advance_distribution_state(&id, &DistributionState::Done).is_err(), "(b) positive-amount mark: Done blocked");
        }
    }
}

/// FR-05 negative: following INTEGRATION.md (set_total_distribution_amount before finalize), the
/// same distribution computes, pays and completes.
#[test]
fn fr05neg_documented_order_completes() {
    let e = Env::default();
    e.mock_all_auths();
    let (admin, tok, c, _owner) = setup(&e);
    let a = Address::generate(&e);
    let id = c.create_distribution(&0, &tok.address);
    c.set_investor_balances(&id, &Vec::from_array(&e, [a.clone()]), &Vec::from_array(&e, [100i128]), &Vec::from_array(&e, [PayoutMethod::Claim]));
    c.set_total_distribution_amount(&id, &1000);
    c.finalize_snapshot(&id, &100);
    c.fund_payout_token(&admin, &id, &1000, &tok.address);
    c.advance_distribution_state(&id, &DistributionState::Compute);
    c.compute_payout_amounts(&id, &60);
    c.advance_distribution_state(&id, &DistributionState::Payout);
    c.claim_payout(&a, &id);
    c.advance_distribution_state(&id, &DistributionState::Done);
    assert_eq!(tok.balance(&a), 1000);
}
