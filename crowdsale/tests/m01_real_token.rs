//! Fix review, M-01: the finalize_snapshot supply check with the project's
//! real token as base token (it exposes total_supply; the SAC used in unit
//! tests may not, so the check is skipped there).
//! Copy to crowdsale/tests/ (the crowdsale crate depends on token and payout).
use ::payout::{PayoutContract, PayoutContractClient, PayoutMethod};
use ::token::{TokenContract, TokenContractClient};
use soroban_sdk::{testutils::Address as _, Address, Env, String, Vec};

fn world<'a>(e: &Env, treasury_amount: i128) -> (TokenContractClient<'a>, PayoutContractClient<'a>, Address, Address, Address, Address) {
    let owner = Address::generate(e);
    let tid = e.register(TokenContract, (&owner, &1_000_000_000i128, &String::from_str(e, "T"), &String::from_str(e, "T"), &7u32, &None::<bool>));
    let tok = TokenContractClient::new(e, &tid);
    let pid = e.register(PayoutContract, (&owner, &tid, &None::<bool>));
    let pay = PayoutContractClient::new(e, &pid);
    let (alice, bob, carol, treasury) = (Address::generate(e), Address::generate(e), Address::generate(e), Address::generate(e));
    tok.mint(&owner, &alice, &100);
    tok.mint(&owner, &carol, &100);
    if treasury_amount > 0 { tok.mint(&owner, &treasury, &treasury_amount); }
    (tok, pay, alice, bob, carol, owner)
}

fn double_counted_snapshot(e: &Env, tok: &TokenContractClient, pay: &PayoutContractClient, alice: &Address, bob: &Address, carol: &Address) -> u64 {
    let id = pay.create_distribution(&0, &tok.address);
    pay.take_onchain_snapshot(&id, &Vec::from_array(e, [alice.clone()]), &Vec::from_array(e, [PayoutMethod::Claim]));
    tok.transfer(alice, bob, &100); // moved between batches
    pay.take_onchain_snapshot(&id, &Vec::from_array(e, [bob.clone(), carol.clone()]), &Vec::from_array(e, [PayoutMethod::Claim, PayoutMethod::Claim]));
    // v3 (FR-05): finalize requires a total on Proportional distributions —
    // set it so the supply check being tested is what decides the outcome.
    pay.set_total_distribution_amount(&id, &300);
    id
}

/// Supply = 200, all held by investors: the double count (300) exceeds supply
/// and finalize_snapshot rejects it. The mitigation works in this case.
#[test]
fn m01_rejected_when_double_count_exceeds_supply() {
    let e = Env::default();
    e.mock_all_auths();
    let (tok, pay, a, b, c, _o) = world(&e, 0);
    let id = double_counted_snapshot(&e, &tok, &pay, &a, &b, &c);
    let rec = pay.get_distribution(&id).total_snapshot_balance;
    let r = pay.try_finalize_snapshot(&id, &rec);
    std::println!("supply {}, recorded {rec}, finalize with expected=recorded -> rejected? {}", tok.total_supply(), r.is_err());
    assert!(r.is_err());
}

/// Supply = 1200 (treasury holds 1000 and is not an investor). The double
/// count (300 recorded, 200 real) stays below supply, so the only defence is
/// the operator's expected_total. If the operator derives it from the recorded
/// batches, finalize passes and bob's 100 is paid twice over (alice's and bob's).
#[test]
fn m01_not_caught_when_supply_held_outside_snapshot() {
    let e = Env::default();
    e.mock_all_auths();
    let (tok, pay, a, b, c, _o) = world(&e, 1000);
    let id = double_counted_snapshot(&e, &tok, &pay, &a, &b, &c);
    let rec = pay.get_distribution(&id).total_snapshot_balance;
    let r = pay.try_finalize_snapshot(&id, &rec);
    std::println!("supply {}, recorded {rec} (true 200), finalize with expected=recorded -> accepted? {}", tok.total_supply(), r.is_ok());
    assert!(r.is_ok());
}
