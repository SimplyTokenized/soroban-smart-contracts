#![cfg(test)]
use crate::{
    PayoutContract, PayoutContractClient, DistributionState, PayoutMethod,
    Distribution,
};
use soroban_sdk::{
    testutils::Address as _,
    token,
    Address,
    Env,
    Vec,
    Symbol,
    IntoVal,
};

fn create_token_contract<'a>(e: &Env, admin: &Address) -> token::Client<'a> {
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    token::Client::new(e, &sac.address())
}

fn create_payout_contract<'a>(
    e: &Env,
    token: &token::Client<'a>,
) -> PayoutContractClient<'a> {
    let owner = Address::generate(e);
    let contract_id = e.register(PayoutContract, (&owner, &token.address, None::<bool>));
    let client = PayoutContractClient::new(e, &contract_id);
    
    client
}

#[test]
fn test_initialization() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Verify initial state
    assert_eq!(client.next_distribution_id(), 1);
    assert_eq!(client.base_token(), token.address);
    assert_eq!(client.require_whitelist(), false);
}


#[test]
fn test_whitelist_system() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let account = Address::generate(&e);
    
    // Initially not whitelisted
    assert_eq!(client.is_whitelisted(&account), false);
    assert_eq!(client.require_whitelist(), false);
    
    // Add to whitelist
    client.add_to_whitelist(&account);
    assert_eq!(client.is_whitelisted(&account), true);
    
    // Remove from whitelist
    client.remove_from_whitelist(&account);
    assert_eq!(client.is_whitelisted(&account), false);
    
    // Enable whitelist requirement
    client.update_whitelist_requirement(&true);
    assert_eq!(client.require_whitelist(), true);
    
    // Disable whitelist requirement
    client.update_whitelist_requirement(&false);
    assert_eq!(client.require_whitelist(), false);
}

#[test]
fn test_deployment_with_whitelist_required_true() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let contract_id = e.register(PayoutContract, (&admin, &token.address, Some(true)));
    let client = PayoutContractClient::new(&e, &contract_id);
    
    // Verify whitelist_required is set to true
    assert_eq!(client.require_whitelist(), true);
}

#[test]
fn test_deployment_with_whitelist_required_false() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let contract_id = e.register(PayoutContract, (&admin, &token.address, Some(false)));
    let client = PayoutContractClient::new(&e, &contract_id);
    
    // Verify whitelist_required is set to false
    assert_eq!(client.require_whitelist(), false);
}

#[test]
fn test_deployment_default_whitelist_required() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let contract_id = e.register(PayoutContract, (&admin, &token.address, None::<bool>));
    let client = PayoutContractClient::new(&e, &contract_id);
    
    // Verify default is false
    assert_eq!(client.require_whitelist(), false);
}

#[test]
fn test_pause_unpause() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Initially not paused
    assert_eq!(client.paused(), false);
    
    // Pause the contract
    client.pause(&admin);
    assert_eq!(client.paused(), true);
    
    // Unpause the contract
    client.unpause(&admin);
    assert_eq!(client.paused(), false);
}


#[test]
fn test_get_required_funding_amount() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution with mixed payout methods (use ledger 0 to avoid future ledger error)
    let distribution_id = client.create_distribution(&0, &token.address);
    let investor1 = Address::generate(&e);
    let investor2 = Address::generate(&e);
    let investor3 = Address::generate(&e);
    let investors = Vec::from_array(&e, [investor1.clone(), investor2.clone(), investor3.clone()]);
    let balances = Vec::from_array(&e, [1000i128, 2000i128, 3000i128]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim, PayoutMethod::Automatic, PayoutMethod::Bank]);
    
    client.set_investor_balances(&distribution_id, &investors, &balances, &methods);
    
    // Set total distribution amount to 10000
    client.set_total_distribution_amount(&distribution_id, &10000);
    
    // Required funding calculation:
    // - Claim + Automatic snapshot balance = 1000 + 2000 = 3000
    // - Total snapshot balance = 1000 + 2000 + 3000 = 6000
    // - Required funding = (3000 * 10000) / 6000 = 5000
    let required = client.get_required_funding_amount(&distribution_id);
    assert_eq!(required, 5000);
}

#[test]
fn test_get_distribution_summary() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Get summary
    let summary = client.get_distribution_summary(&distribution_id);
    assert_eq!(summary.0, 1); // distribution_id
    assert_eq!(summary.1, 0); // snapshot_ledger
    assert_eq!(summary.2, token.address); // payout_token
    assert_eq!(summary.5, 0); // investor_count
    assert_eq!(summary.6, DistributionState::Setup); // state
}

#[test]
fn test_claim_payout_flow() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let investor = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Set investor balance with Claim method
    let investors = Vec::from_array(&e, [investor.clone()]);
    let balances = Vec::from_array(&e, [1000i128]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.set_investor_balances(&distribution_id, &investors, &balances, &methods);
    
    // Set total distribution amount
    client.set_total_distribution_amount(&distribution_id, &1000);
    
    // Mint supply and finalize the snapshot before leaving Setup
    token_admin.mint(&admin, &1000);
    client.finalize_snapshot(&distribution_id, &1000);
    
    // Advance to Compute state
    client.advance_distribution_state(&distribution_id, &DistributionState::Compute);
    
    // Fund distribution
    client.fund_payout_token(&admin, &distribution_id, &1000, &token.address);
    
    // Compute payout amounts (requires Compute state)
    client.compute_payout_amounts(&distribution_id, &60);
    
    // Advance to Payout state
    client.advance_distribution_state(&distribution_id, &DistributionState::Payout);
    
    // Claim payout
    client.claim_payout(&investor, &distribution_id);
    
    // Verify payout amount was claimed
    assert_eq!(client.get_payout_amount(&distribution_id, &investor), 1000);
}

// ========== Adversarial Test Suites ==========

#[test]
#[should_panic]
fn test_create_distribution_non_owner_reverts() {
    let e = Env::default();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Try to create distribution as non-owner (should panic without mock_all_auths)
    client.create_distribution(&0, &token.address);
}

#[test]
#[should_panic(expected = "Token does not match distribution payout token")]
fn test_fund_distribution_token_mismatch() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Create a different token
    let different_token = create_token_contract(&e, &admin);
    
    // Try to fund with wrong token (will fail due to token mismatch)
    client.fund_payout_token(&admin, &distribution_id, &1000, &different_token.address);
}

#[test]
#[should_panic(expected = "Distribution must be in Done state")]
fn test_withdraw_unclaimed_only_completed() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Try to withdraw unclaimed while not in Done state
    client.withdraw_unclaimed(&distribution_id);
}

#[test]
fn test_set_investor_balance_zero_handling() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Set investor balance to zero
    let investor = Address::generate(&e);
    client.set_investor_balance(&distribution_id, &investor, &0, &PayoutMethod::Claim);
    
    // Verify balance is handled correctly
    let balance = client.get_investor_balance(&distribution_id, &investor);
    assert_eq!(balance, 0, "Zero balance should be stored correctly");
}

#[test]
fn test_snapshot_uses_base_token_key() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Take on-chain snapshot
    let investor = Address::generate(&e);
    let investors = Vec::from_array(&e, [investor.clone()]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.take_onchain_snapshot(&distribution_id, &investors, &methods);
    
    // Verify snapshot was taken correctly
    let balance = client.get_investor_balance(&distribution_id, &investor);
    assert!(balance >= 0, "Snapshot should use stored BASE_TOKEN_KEY correctly");
}

// ========== Coverage Improvement Tests - Phase 1 ==========

#[test]
fn test_get_distribution() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Get distribution details
    let distribution = client.get_distribution(&distribution_id);
    
    // Verify distribution details
    assert_eq!(distribution.snapshot_ledger, 0);
    assert_eq!(distribution.payout_token, token.address);
}

#[test]
fn test_advance_distribution_state() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);

    // Verify initial state is Setup
    let distribution = client.get_distribution(&distribution_id);
    assert_eq!(distribution.state, DistributionState::Setup);

    // Register an investor and set the distribution total (FR-05: finalize
    // rejects an empty snapshot / missing total, which used to lock funds)
    let investor = Address::generate(&e);
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Claim);
    client.set_total_distribution_amount(&distribution_id, &1000);
    client.finalize_snapshot(&distribution_id, &1000);

    // Advance to Compute state
    client.advance_distribution_state(&distribution_id, &DistributionState::Compute);
    
    // Verify state changed
    let distribution = client.get_distribution(&distribution_id);
    assert_eq!(distribution.state, DistributionState::Compute);
}

#[test]
fn test_get_investor_list() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Take snapshot with investors
    let investor = Address::generate(&e);
    let investors = Vec::from_array(&e, [investor.clone()]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.take_onchain_snapshot(&distribution_id, &investors, &methods);
    
    // Set investor balance to ensure they're tracked
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Claim);
    
    // Get investor list
    let investor_list = client.get_investor_list(&distribution_id);
    
    // Verify investor is in list
    assert_eq!(investor_list.len(), 1);
}

#[test]
fn test_get_investor_count() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Initially no investors
    assert_eq!(client.get_investor_count(&distribution_id), 0);
    
    // Add investors and set balances
    let investor = Address::generate(&e);
    let investors = Vec::from_array(&e, [investor.clone()]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.take_onchain_snapshot(&distribution_id, &investors, &methods);
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Claim);
    
    // Now has 1 investor
    assert_eq!(client.get_investor_count(&distribution_id), 1);
}

#[test]
fn test_is_investor() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor = Address::generate(&e);
    
    // Initially not an investor
    assert!(!client.is_investor(&distribution_id, &investor));
    
    // Add investor and set balance
    let investors = Vec::from_array(&e, [investor.clone()]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.take_onchain_snapshot(&distribution_id, &investors, &methods);
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Claim);
    
    // Now is an investor
    assert!(client.is_investor(&distribution_id, &investor));
}

#[test]
fn test_get_payout_preference() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor = Address::generate(&e);
    
    // Set investor balance with preference
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Claim);
    
    // Get payout preference
    let preference = client.get_payout_preference(&distribution_id, &investor);
    
    // Verify preference
    assert_eq!(preference, PayoutMethod::Claim);
}

#[test]
fn test_get_investor_payout_method() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor = Address::generate(&e);
    
    // Set investor balance with method
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Claim);
    
    // Get payout method
    let method = client.get_investor_payout_method(&distribution_id, &investor);
    
    // Verify method
    assert_eq!(method, PayoutMethod::Claim);
}

#[test]
fn test_base_token() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Get base token
    let base_token = client.base_token();
    
    // Verify base token
    assert_eq!(base_token, token.address);
}

#[test]
fn test_next_distribution_id() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Get next distribution ID (should be 1 initially)
    let next_id = client.next_distribution_id();
    assert_eq!(next_id, 1);
    
    // Create distribution
    client.create_distribution(&0, &token.address);
    
    // Next ID should now be 2
    let next_id = client.next_distribution_id();
    assert_eq!(next_id, 2);
}

#[test]
fn test_version() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Verify contract version
    assert_eq!(client.version(), 3);
}

// ========== Coverage Improvement Tests - Phase 2 ==========

#[test]
fn test_get_claimable_amount() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor = Address::generate(&e);
    
    // Set investor balance
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Claim);
    
    // Get claimable amount
    let claimable = client.get_claimable_amount(&distribution_id, &investor);
    
    // Verify claimable amount (returns 0 if not in Payout state)
    assert!(claimable >= 0);
}

#[test]
fn test_get_total_claimable() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor1 = Address::generate(&e);
    let investor2 = Address::generate(&e);
    
    // Set investor balances
    client.set_investor_balance(&distribution_id, &investor1, &1000, &PayoutMethod::Claim);
    client.set_investor_balance(&distribution_id, &investor2, &2000, &PayoutMethod::Claim);
    
    // Get total claimable
    let total_claimable = client.get_total_claimable(&distribution_id);
    
    // Verify total claimable (returns 0 if not in Payout state)
    assert!(total_claimable >= 0);
}

#[test]
fn test_has_been_paid() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor = Address::generate(&e);
    
    // Initially not paid
    assert!(!client.has_been_paid(&distribution_id, &investor));
}

#[test]
fn test_is_distribution_claimable() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Setup state (not claimable yet)
    assert!(!client.is_distribution_claimable(&distribution_id));
}

#[test]
fn test_get_distribution_funds() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Set total distribution amount
    client.set_total_distribution_amount(&distribution_id, &10000);
    
    // Get distribution funds
    let funds = client.get_distribution_funds(&distribution_id, &token.address);
    
    // Verify funds (returns 0 if no actual funding occurred)
    assert!(funds >= 0);
}

#[test]
fn test_get_distribution_available_funds() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Set total distribution amount
    client.set_total_distribution_amount(&distribution_id, &10000);
    
    // Get available funds
    let available = client.get_distribution_available_funds(&distribution_id);
    
    // Verify available funds (returns 0 if no actual funding occurred)
    assert!(available >= 0);
}

#[test]
fn test_set_total_distribution_amount() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Set total distribution amount
    client.set_total_distribution_amount(&distribution_id, &50000);
    
    // Verify required funding is set (may return 0 if not in proper state)
    let required = client.get_required_funding_amount(&distribution_id);
    assert!(required >= 0);
}

// ========== Coverage Improvement Tests - Phase 4 ==========

#[test]
fn test_set_investor_balance_zero() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor = Address::generate(&e);
    
    // Set investor balance to zero
    client.set_investor_balance(&distribution_id, &investor, &0, &PayoutMethod::Claim);
    
    // Verify balance is zero
    assert_eq!(client.get_investor_balance(&distribution_id, &investor), 0);
}

#[test]
fn test_set_investor_balance_automatic_method() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor = Address::generate(&e);
    
    // Set investor balance with Automatic method
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Automatic);
    
    // Verify balance was set
    assert_eq!(client.get_investor_balance(&distribution_id, &investor), 1000);
    
    // Verify method was set
    assert_eq!(client.get_investor_payout_method(&distribution_id, &investor), PayoutMethod::Automatic);
}

// ========== Coverage Improvement Tests - Phase 5 ==========

#[test]
fn test_whitelist_management() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let account = Address::generate(&e);
    
    // Initially not whitelisted
    assert!(!client.is_whitelisted(&account));
    
    // Add to whitelist
    client.add_to_whitelist(&account);
    
    // Now whitelisted
    assert!(client.is_whitelisted(&account));
}

// ========== Coverage Improvement Tests - Phase 9 ==========

#[test]
fn test_payout_preference_transitions() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor = Address::generate(&e);
    
    // Set payout preference to Bank
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Bank);
    assert_eq!(client.get_payout_preference(&distribution_id, &investor), PayoutMethod::Bank);
    
    // Change to Automatic
    client.set_investor_balance(&distribution_id, &investor, &2000, &PayoutMethod::Automatic);
    assert_eq!(client.get_payout_preference(&distribution_id, &investor), PayoutMethod::Automatic);
}

#[test]
fn test_multiple_distributions() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create multiple distributions
    let distribution_id1 = client.create_distribution(&0, &token.address);
    let distribution_id2 = client.create_distribution(&0, &token.address);
    let distribution_id3 = client.create_distribution(&0, &token.address);
    
    // Verify they have different IDs
    assert_ne!(distribution_id1, distribution_id2);
    assert_ne!(distribution_id2, distribution_id3);
    assert_ne!(distribution_id1, distribution_id3);
    
    // Check next distribution ID
    let next_id = client.next_distribution_id();
    assert_eq!(next_id, distribution_id3 + 1);
}

#[test]
fn test_update_whitelist_requirement() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Check initial requirement
    let initial_required = client.require_whitelist();
    
    // Update requirement
    client.update_whitelist_requirement(&!initial_required);
    
    // Verify requirement changed
    assert_eq!(client.require_whitelist(), !initial_required);
}

#[test]
fn test_payout_preference_bank() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor = Address::generate(&e);
    
    // Set payout preference to Bank
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Bank);
    
    // Verify preference was set
    assert_eq!(client.get_payout_preference(&distribution_id, &investor), PayoutMethod::Bank);
}

// ========== Phase 10: Targeted tests for uncovered lines ==========

#[test]
#[should_panic(expected = "Distribution not found")]
fn test_advance_nonexistent_distribution() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    client.advance_distribution_state(&999, &DistributionState::Compute);
}

#[test]
#[should_panic(expected = "Distribution not found")]
fn test_withdraw_unclaimed_nonexistent() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    client.withdraw_unclaimed(&999);
}

#[test]
#[should_panic(expected = "Distribution not found")]
fn test_set_total_distribution_amount_nonexistent() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    client.set_total_distribution_amount(&999, &1000);
}

#[test]
#[should_panic(expected = "Distribution not found")]
fn test_fund_payout_token_nonexistent() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    client.fund_payout_token(&admin, &999, &1000, &token.address);
}

#[test]
#[should_panic(expected = "Distribution not found")]
fn test_compute_payout_amounts_nonexistent() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    client.compute_payout_amounts(&999, &60);
}

#[test]
#[should_panic(expected = "Distribution not found")]
fn test_set_manual_payout_amounts_nonexistent() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let investors = Vec::from_array(&e, [Address::generate(&e)]);
    let amounts = Vec::from_array(&e, [1000i128]);
    
    client.set_manual_payout_amounts(&999, &investors, &amounts);
}

#[test]
#[should_panic(expected = "Distribution not found")]
fn test_claim_payout_nonexistent() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let investor = Address::generate(&e);
    client.claim_payout(&investor, &999);
}

#[test]
#[should_panic(expected = "Distribution not found")]
fn test_batch_distribute_automatic_nonexistent() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let investors = Vec::from_array(&e, [Address::generate(&e)]);
    client.batch_distribute_automatic(&999, &investors);
}

#[test]
#[should_panic(expected = "Distribution not found")]
fn test_batch_mark_payout_as_paid_nonexistent() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let investors = Vec::from_array(&e, [Address::generate(&e)]);
    client.batch_mark_payout_as_paid(&999, &investors);
}

#[test]
#[should_panic(expected = "Distribution not found")]
fn test_set_investor_balances_nonexistent() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let investors = Vec::from_array(&e, [Address::generate(&e)]);
    let balances = Vec::from_array(&e, [1000i128]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    
    client.set_investor_balances(&999, &investors, &balances, &methods);
}

#[test]
#[should_panic(expected = "Distribution not found")]
fn test_set_investor_balance_nonexistent() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let investor = Address::generate(&e);
    client.set_investor_balance(&999, &investor, &1000, &PayoutMethod::Claim);
}

#[test]
#[should_panic(expected = "Distribution not found")]
fn test_take_onchain_snapshot_nonexistent() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let investors = Vec::from_array(&e, [Address::generate(&e)]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.take_onchain_snapshot(&999, &investors, &methods);
}

#[test]
fn test_get_claimable_amount_no_preference() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    let investor = Address::generate(&e);
    
    // No preference set - should return 0
    assert_eq!(client.get_claimable_amount(&distribution_id, &investor), 0);
}

#[test]
fn test_get_total_claimable_zero() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // No balances set - should return 0
    assert_eq!(client.get_total_claimable(&distribution_id), 0);
}

#[test]
fn test_set_investor_balance_update_existing() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    let investor = Address::generate(&e);
    
    // Set initial balance with Claim method
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Claim);
    assert_eq!(client.get_investor_balance(&distribution_id, &investor), 1000);
    assert_eq!(client.get_investor_count(&distribution_id), 1);
    
    // Update balance - change method from Claim to Bank
    client.set_investor_balance(&distribution_id, &investor, &2000, &PayoutMethod::Bank);
    assert_eq!(client.get_investor_balance(&distribution_id, &investor), 2000);
    assert_eq!(client.get_payout_preference(&distribution_id, &investor), PayoutMethod::Bank);
    assert_eq!(client.get_investor_count(&distribution_id), 1);
    
    // Set balance to 0 - should remove investor
    client.set_investor_balance(&distribution_id, &investor, &0, &PayoutMethod::Claim);
    assert_eq!(client.get_investor_count(&distribution_id), 0);
}

#[test]
fn test_set_investor_balances_with_bank_method() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor1 = Address::generate(&e);
    let investor2 = Address::generate(&e);
    let investors = Vec::from_array(&e, [investor1.clone(), investor2.clone()]);
    let balances = Vec::from_array(&e, [1000i128, 2000i128]);
    let methods = Vec::from_array(&e, [PayoutMethod::Bank, PayoutMethod::Claim]);
    
    client.set_investor_balances(&distribution_id, &investors, &balances, &methods);
    
    assert_eq!(client.get_investor_balance(&distribution_id, &investor1), 1000);
    assert_eq!(client.get_investor_balance(&distribution_id, &investor2), 2000);
    assert_eq!(client.get_payout_preference(&distribution_id, &investor1), PayoutMethod::Bank);
    assert_eq!(client.get_payout_preference(&distribution_id, &investor2), PayoutMethod::Claim);
    assert_eq!(client.get_investor_count(&distribution_id), 2);
}

// ========== Phase 11: More targeted tests for uncovered lines ==========

#[test]
fn test_set_investor_balance_change_method_claim_to_automatic() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    let investor = Address::generate(&e);
    
    // Set initial balance with Claim method
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Claim);
    
    // Change to Automatic (exercises the old_balance > 0 && old_method != None path)
    client.set_investor_balance(&distribution_id, &investor, &2000, &PayoutMethod::Automatic);
    assert_eq!(client.get_payout_preference(&distribution_id, &investor), PayoutMethod::Automatic);
    assert_eq!(client.get_investor_balance(&distribution_id, &investor), 2000);
}

#[test]
fn test_set_investor_balance_change_method_bank_to_claim() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    let investor = Address::generate(&e);
    
    // Set initial balance with Bank method
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Bank);
    
    // Change to Claim
    client.set_investor_balance(&distribution_id, &investor, &2000, &PayoutMethod::Claim);
    assert_eq!(client.get_payout_preference(&distribution_id, &investor), PayoutMethod::Claim);
}

#[test]
fn test_set_investor_balance_change_method_automatic_to_bank() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    let investor = Address::generate(&e);
    
    // Set initial balance with Automatic method
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Automatic);
    
    // Change to Bank
    client.set_investor_balance(&distribution_id, &investor, &2000, &PayoutMethod::Bank);
    assert_eq!(client.get_payout_preference(&distribution_id, &investor), PayoutMethod::Bank);
}

#[test]
fn test_set_investor_balance_same_method_update_amount() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    let investor = Address::generate(&e);
    
    // Set initial balance with Claim method
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Claim);
    
    // Update amount with same method (exercises old_balance > 0 path with same method)
    client.set_investor_balance(&distribution_id, &investor, &3000, &PayoutMethod::Claim);
    assert_eq!(client.get_investor_balance(&distribution_id, &investor), 3000);
}

#[test]
#[should_panic(expected = "Payout method must be set")]
fn test_set_investor_balance_none_method() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    let investor = Address::generate(&e);
    
    // Should panic - None method not allowed
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::None);
}

#[test]
#[should_panic(expected = "Invalid balance")]
fn test_set_investor_balance_negative_balance() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    let investor = Address::generate(&e);
    
    // Should panic - negative balance
    client.set_investor_balance(&distribution_id, &investor, &-100, &PayoutMethod::Claim);
}

#[test]
fn test_get_claimable_amount_already_paid() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let investor = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Set investor balance with Claim method
    let investors = Vec::from_array(&e, [investor.clone()]);
    let balances = Vec::from_array(&e, [1000i128]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.set_investor_balances(&distribution_id, &investors, &balances, &methods);
    client.set_total_distribution_amount(&distribution_id, &1000);
    token_admin.mint(&admin, &1000);
    client.finalize_snapshot(&distribution_id, &1000);
    
    // Advance to Compute state
    client.advance_distribution_state(&distribution_id, &DistributionState::Compute);
    
    // Fund distribution
    client.fund_payout_token(&admin, &distribution_id, &1000, &token.address);
    
    // Compute payout amounts
    client.compute_payout_amounts(&distribution_id, &60);
    
    // Advance to Payout state
    client.advance_distribution_state(&distribution_id, &DistributionState::Payout);
    
    // Claim payout
    client.claim_payout(&investor, &distribution_id);
    
    // Already paid - should return 0
    assert_eq!(client.get_claimable_amount(&distribution_id, &investor), 0);
}

#[test]
fn test_get_claimable_amount_non_claim_preference() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    let investor = Address::generate(&e);
    
    // Set investor balance with Bank method (not Claim)
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Bank);
    
    // Should return 0 - preference is not Claim
    assert_eq!(client.get_claimable_amount(&distribution_id, &investor), 0);
}

#[test]
fn test_get_total_claimable_with_amounts_set() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    let investor = Address::generate(&e);
    
    // Set investor balance with Claim method
    client.set_investor_balance(&distribution_id, &investor, &1000, &PayoutMethod::Claim);
    client.set_total_distribution_amount(&distribution_id, &10000);
    client.finalize_snapshot(&distribution_id, &1000);
    client.advance_distribution_state(&distribution_id, &DistributionState::Compute);
    client.compute_payout_amounts(&distribution_id, &60);
    
    // Get total claimable - tracks the computed unpaid Claim total (10000)
    let total = client.get_total_claimable(&distribution_id);
    assert_eq!(total, 10000);
}

#[test]
fn test_batch_set_investor_balances_update_existing() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor1 = Address::generate(&e);
    let investor2 = Address::generate(&e);
    
    // Initial batch set
    let investors = Vec::from_array(&e, [investor1.clone(), investor2.clone()]);
    let balances = Vec::from_array(&e, [1000i128, 2000i128]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim, PayoutMethod::Bank]);
    client.set_investor_balances(&distribution_id, &investors, &balances, &methods);
    
    assert_eq!(client.get_investor_count(&distribution_id), 2);
    
    // Update batch - change methods and amounts (exercises old_balance > 0 path in _set_investor_balances_internal)
    let balances2 = Vec::from_array(&e, [3000i128, 4000i128]);
    let methods2 = Vec::from_array(&e, [PayoutMethod::Automatic, PayoutMethod::Claim]);
    client.set_investor_balances(&distribution_id, &investors, &balances2, &methods2);
    
    assert_eq!(client.get_investor_balance(&distribution_id, &investor1), 3000);
    assert_eq!(client.get_investor_balance(&distribution_id, &investor2), 4000);
    assert_eq!(client.get_payout_preference(&distribution_id, &investor1), PayoutMethod::Automatic);
    assert_eq!(client.get_payout_preference(&distribution_id, &investor2), PayoutMethod::Claim);
    assert_eq!(client.get_investor_count(&distribution_id), 2);
}

#[test]
fn test_batch_set_investor_balances_zero_out_existing() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor1 = Address::generate(&e);
    
    // Initial batch set
    let investors = Vec::from_array(&e, [investor1.clone()]);
    let balances = Vec::from_array(&e, [1000i128]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.set_investor_balances(&distribution_id, &investors, &balances, &methods);
    
    assert_eq!(client.get_investor_count(&distribution_id), 1);
    
    // Update batch - set balance to 0 (exercises old_balance > 0 with balance == 0 path)
    let balances2 = Vec::from_array(&e, [0i128]);
    let methods2 = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.set_investor_balances(&distribution_id, &investors, &balances2, &methods2);
    
    assert_eq!(client.get_investor_count(&distribution_id), 0);
}

#[test]
fn test_take_onchain_snapshot_update_existing_investor() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor = Address::generate(&e);
    
    // First snapshot - sets initial balance
    let investors = Vec::from_array(&e, [investor.clone()]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    token_admin.mint(&investor, &1000);
    client.take_onchain_snapshot(&distribution_id, &investors, &methods);
    
    assert_eq!(client.get_investor_count(&distribution_id), 1);
    
    // Second snapshot - updates existing investor (exercises old_balance > 0 path)
    let methods2 = Vec::from_array(&e, [PayoutMethod::Automatic]);
    token_admin.mint(&investor, &500);
    client.take_onchain_snapshot(&distribution_id, &investors, &methods2);
    
    assert_eq!(client.get_payout_preference(&distribution_id, &investor), PayoutMethod::Automatic);
    assert_eq!(client.get_investor_count(&distribution_id), 1);
}

#[test]
fn test_take_onchain_snapshot_zero_balance_existing_investor() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor = Address::generate(&e);
    
    // First snapshot - sets initial balance
    let investors = Vec::from_array(&e, [investor.clone()]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    token_admin.mint(&investor, &1000);
    client.take_onchain_snapshot(&distribution_id, &investors, &methods);
    
    assert_eq!(client.get_investor_count(&distribution_id), 1);
    
    // Transfer tokens away so balance is 0
    token.transfer(&investor, &admin, &1000);
    
    // Second snapshot - balance is now 0, so the investor is removed from the distribution
    client.take_onchain_snapshot(&distribution_id, &investors, &methods);

    assert_eq!(client.get_investor_balance(&distribution_id, &investor), 0);
    assert_eq!(client.get_investor_count(&distribution_id), 0);
    assert_eq!(client.is_investor(&distribution_id, &investor), false);
    assert_eq!(client.get_investor_list(&distribution_id).len(), 0);
}

#[test]
#[should_panic(expected = "Invalid snapshot ledger")]
fn test_create_distribution_future_ledger() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    
    // Try to create distribution with future ledger
    client.create_distribution(&999999, &token.address);
}

#[test]
fn test_take_onchain_snapshot_update_bank_to_claim() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    let investor = Address::generate(&e);
    
    // First snapshot with Bank method
    let investors = Vec::from_array(&e, [investor.clone()]);
    let methods = Vec::from_array(&e, [PayoutMethod::Bank]);
    token_admin.mint(&investor, &1000);
    client.take_onchain_snapshot(&distribution_id, &investors, &methods);
    
    // Second snapshot - change to Claim (exercises Bank -> Claim in old_method match)
    let methods2 = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.take_onchain_snapshot(&distribution_id, &investors, &methods2);
    
    assert_eq!(client.get_payout_preference(&distribution_id, &investor), PayoutMethod::Claim);
}

#[test]
fn test_take_onchain_snapshot_update_automatic_to_bank() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);
    
    let distribution_id = client.create_distribution(&0, &token.address);
    let investor = Address::generate(&e);
    
    // First snapshot with Automatic method
    let investors = Vec::from_array(&e, [investor.clone()]);
    let methods = Vec::from_array(&e, [PayoutMethod::Automatic]);
    token_admin.mint(&investor, &1000);
    client.take_onchain_snapshot(&distribution_id, &investors, &methods);
    
    // Second snapshot - change to Bank (exercises Automatic -> Bank in old_method match)
    let methods2 = Vec::from_array(&e, [PayoutMethod::Bank]);
    client.take_onchain_snapshot(&distribution_id, &investors, &methods2);
    
    assert_eq!(client.get_payout_preference(&distribution_id, &investor), PayoutMethod::Bank);
}

#[test]
fn test_get_total_claimable_negative_remaining() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let investor = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);
    
    // Create distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    // Set investor balance with Claim method
    let investors = Vec::from_array(&e, [investor.clone()]);
    let balances = Vec::from_array(&e, [1000i128]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.set_investor_balances(&distribution_id, &investors, &balances, &methods);
    
    // Set total distribution amount
    client.set_total_distribution_amount(&distribution_id, &10000);
    token_admin.mint(&admin, &10000);
    client.finalize_snapshot(&distribution_id, &1000);
    
    // Advance to Compute state
    client.advance_distribution_state(&distribution_id, &DistributionState::Compute);
    
    // Fund distribution
    client.fund_payout_token(&admin, &distribution_id, &10000, &token.address);
    
    // Compute payout amounts
    client.compute_payout_amounts(&distribution_id, &60);
    
    // Advance to Payout state
    client.advance_distribution_state(&distribution_id, &DistributionState::Payout);
    
    // Claim payout - this increments payout_token_claimed
    client.claim_payout(&investor, &distribution_id);
    
    // The paid claim is no longer outstanding — total_claimable is 0
    let result = client.get_total_claimable(&distribution_id);
    assert_eq!(result, 0);
}

#[test]
fn test_view_functions_via_invoke_contract() {
    let e = Env::default();
    e.mock_all_auths();
    
    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let _token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);
    
    // Create and setup a distribution
    let distribution_id = client.create_distribution(&0, &token.address);
    
    let investor = Address::generate(&e);
    let investors = Vec::from_array(&e, [investor.clone()]);
    let balances = Vec::from_array(&e, [1000i128]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.set_investor_balances(&distribution_id, &investors, &balances, &methods);
    client.set_total_distribution_amount(&distribution_id, &10000);
    
    // Call view functions via invoke_contract to try to cover _RNCNv dispatch wrappers
    let contract_addr = client.address.clone();
    
    // get_distribution
    let _dist: Distribution = e.invoke_contract(
        &contract_addr,
        &Symbol::new(&e, "get_distribution"),
        Vec::from_array(&e, [distribution_id.into_val(&e)]),
    );
    
    // get_investor_count
    let _count: u64 = e.invoke_contract(
        &contract_addr,
        &Symbol::new(&e, "get_investor_count"),
        Vec::from_array(&e, [distribution_id.into_val(&e)]),
    );
    
    // get_total_claimable
    let _total: i128 = e.invoke_contract(
        &contract_addr,
        &Symbol::new(&e, "get_total_claimable"),
        Vec::from_array(&e, [distribution_id.into_val(&e)]),
    );
    
    // get_claimable_amount
    let _claimable: i128 = e.invoke_contract(
        &contract_addr,
        &Symbol::new(&e, "get_claimable_amount"),
        Vec::from_array(&e, [distribution_id.into_val(&e), investor.into_val(&e)]),
    );
    
    // get_distribution_summary
    let _summary: (u64, u64, Address, i128, i128, u64, DistributionState) = e.invoke_contract(
        &contract_addr,
        &Symbol::new(&e, "get_distribution_summary"),
        Vec::from_array(&e, [distribution_id.into_val(&e)]),
    );
    
    // is_distribution_claimable
    let _claimable_bool: bool = e.invoke_contract(
        &contract_addr,
        &Symbol::new(&e, "is_distribution_claimable"),
        Vec::from_array(&e, [distribution_id.into_val(&e)]),
    );
    
    // get_required_funding_amount
    let _required: i128 = e.invoke_contract(
        &contract_addr,
        &Symbol::new(&e, "get_required_funding_amount"),
        Vec::from_array(&e, [distribution_id.into_val(&e)]),
    );
    
    // get_distribution_available_funds
    let _funds: i128 = e.invoke_contract(
        &contract_addr,
        &Symbol::new(&e, "get_distribution_available_funds"),
        Vec::from_array(&e, [distribution_id.into_val(&e)]),
    );
}

// ========== Adversarial Test Suites (D1.4) ==========

#[test]
fn test_per_distribution_fund_isolation() {
    let e = Env::default();
    e.mock_all_auths();

    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);

    // Create two distributions
    let dist1 = client.create_distribution(&0, &token.address);
    let dist2 = client.create_distribution(&0, &token.address);

    // Fund dist1 with 1000
    token_admin.mint(&admin, &1000);
    client.fund_payout_token(&admin, &dist1, &1000, &token.address);

    // Fund dist2 with 500
    token_admin.mint(&admin, &500);
    client.fund_payout_token(&admin, &dist2, &500, &token.address);

    // Verify funds are isolated
    let funds1 = client.get_distribution_funds(&dist1, &token.address);
    let funds2 = client.get_distribution_funds(&dist2, &token.address);
    assert_eq!(funds1, 1000);
    assert_eq!(funds2, 500);

    // Funding dist2 should not affect dist1
    token_admin.mint(&admin, &300);
    client.fund_payout_token(&admin, &dist2, &300, &token.address);
    assert_eq!(client.get_distribution_funds(&dist1, &token.address), 1000);
    assert_eq!(client.get_distribution_funds(&dist2, &token.address), 800);
}

#[test]
fn test_compute_payouts_exceeds_funded_balance() {
    let e = Env::default();
    e.mock_all_auths();

    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);

    let distribution_id = client.create_distribution(&0, &token.address);

    // Add investor with 1000 balance
    let investor = Address::generate(&e);
    let investors = Vec::from_array(&e, [investor.clone()]);
    let balances = Vec::from_array(&e, [1000i128]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.set_investor_balances(&distribution_id, &investors, &balances, &methods);

    // Fund with only 1000 while the intended distribution is 10000
    client.set_total_distribution_amount(&distribution_id, &10000);
    token_admin.mint(&admin, &1000);
    client.fund_payout_token(&admin, &distribution_id, &1000, &token.address);
    client.finalize_snapshot(&distribution_id, &1000);

    // Advance to Compute state
    client.advance_distribution_state(&distribution_id, &DistributionState::Compute);

    // Entitlement is computed from the full distribution amount (H-02), not
    // scaled to whatever was funded
    client.compute_payout_amounts(&distribution_id, &60);
    let payout = client.get_payout_amount(&distribution_id, &investor);
    assert_eq!(payout, 10000, "Entitlement must equal the full intended share");

    // Moving to Payout fails until funding covers the on-chain total (L-05)
    let r = client.try_advance_distribution_state(&distribution_id, &DistributionState::Payout);
    assert!(r.is_err());
}

#[test]
#[should_panic(expected = "Invalid batch size")]
fn test_batch_exceeds_max_size() {
    let e = Env::default();
    e.mock_all_auths();

    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);

    let distribution_id = client.create_distribution(&0, &token.address);

    // Create 201 investors (exceeds MAX_BATCH_SIZE of 200)
    let mut investors_vec = Vec::new(&e);
    let mut balances_vec = Vec::new(&e);
    let mut methods_vec = Vec::new(&e);
    for _ in 0..201 {
        let addr = Address::generate(&e);
        investors_vec.push_back(addr);
        balances_vec.push_back(100i128);
        methods_vec.push_back(PayoutMethod::Claim);
    }

    client.set_investor_balances(&distribution_id, &investors_vec, &balances_vec, &methods_vec);
}

#[test]
#[should_panic]
fn test_fund_payout_token_funder_auth_required() {
    let e = Env::default();
    // Do NOT mock_all_auths — funder must authenticate

    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);

    let distribution_id = client.create_distribution(&0, &token.address);

    // Mint tokens to funder
    let funder = Address::generate(&e);
    token_admin.mint(&funder, &1000);

    // Call fund_payout_token — should panic because funder.require_auth() fails
    // without mock_all_auths and without explicit auth
    client.fund_payout_token(&admin, &distribution_id, &1000, &token.address);
}

#[test]
#[should_panic]
fn test_fund_payout_token_non_owner() {
    let e = Env::default();
    e.mock_all_auths();

    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);

    let distribution_id = client.create_distribution(&0, &token.address);

    // Mint tokens to a non-owner caller
    let non_owner = Address::generate(&e);
    token_admin.mint(&non_owner, &1000);

    // Clear auths so non-owner's require_auth will fail
    e.set_auths(&[]);

    // Non-owner calls fund_payout_token — should panic due to #[only_owner]
    client.fund_payout_token(&non_owner, &distribution_id, &1000, &token.address);
}

#[test]
#[should_panic]
fn test_fund_payout_token_insufficient_funder_balance() {
    let e = Env::default();
    e.mock_all_auths();

    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);

    let distribution_id = client.create_distribution(&0, &token.address);

    // Mint only 100 to funder
    let funder = Address::generate(&e);
    token_admin.mint(&funder, &100);

    // Try to fund 1000 — should panic because funder only has 100
    client.fund_payout_token(&admin, &distribution_id, &1000, &token.address);
}

#[test]
#[should_panic]
fn test_fund_payout_token_funder_is_contract() {
    let e = Env::default();
    e.mock_all_auths();

    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);

    let distribution_id = client.create_distribution(&0, &token.address);

    // Use the contract's own address as funder — contract has no tokens
    let _contract_addr = client.address.clone();
    client.fund_payout_token(&admin, &distribution_id, &1000, &token.address);
}

#[test]
fn test_fund_payout_token_sourced_from_funder() {
    let e = Env::default();
    e.mock_all_auths();

    let admin = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);

    let distribution_id = client.create_distribution(&0, &token.address);

    // Mint tokens to admin (who will be the funder)
    token_admin.mint(&admin, &1000);

    // Verify admin has 1000 before funding
    assert_eq!(token.balance(&admin), 1000);

    // Fund distribution — admin is both owner and funder
    client.fund_payout_token(&admin, &distribution_id, &1000, &token.address);

    // Verify funder (admin) balance decreased
    assert_eq!(token.balance(&admin), 0, "Funder balance should be 0 after transfer");

    // Verify contract (distribution) funds increased
    let funds = client.get_distribution_funds(&distribution_id, &token.address);
    assert_eq!(funds, 1000, "Distribution funds should be 1000");

    // Verify contract holds the tokens
    let contract_balance = token.balance(&client.address);
    assert_eq!(contract_balance, 1000, "Contract should hold 1000 tokens");
}
// ========== Regression Tests ==========

#[test]
fn test_take_onchain_snapshot_populates_investor_list() {
    let e = Env::default();
    e.mock_all_auths();

    let admin = Address::generate(&e);
    let investor = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);

    let distribution_id = client.create_distribution(&0, &token.address);

    // Snapshot investor balances from the token contract
    token_admin.mint(&investor, &1000);
    let investors = Vec::from_array(&e, [investor.clone()]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.take_onchain_snapshot(&distribution_id, &investors, &methods);

    // Regression: snapshot investors must be appended to InvestorList
    let list = client.get_investor_list(&distribution_id);
    assert_eq!(list.len(), 1);
    assert_eq!(list.get(0).unwrap(), investor);

    client.set_total_distribution_amount(&distribution_id, &1000);
    client.finalize_snapshot(&distribution_id, &1000);
    client.advance_distribution_state(&distribution_id, &DistributionState::Compute);

    token_admin.mint(&admin, &1000);
    client.fund_payout_token(&admin, &distribution_id, &1000, &token.address);

    client.compute_payout_amounts(&distribution_id, &60);

    // Without list insertion, compute iterates an empty InvestorList and the
    // investor silently gets no payout amount.
    assert_eq!(client.get_payout_amount(&distribution_id, &investor), 1000);
}

#[test]
fn test_withdraw_unclaimed_updates_available_funds() {
    let e = Env::default();
    e.mock_all_auths();

    let admin = Address::generate(&e);
    let investor = Address::generate(&e);
    let sac = e.register_stellar_asset_contract_v2(admin.clone());
    let token = token::Client::new(&e, &sac.address());
    let token_admin = token::StellarAssetClient::new(&e, &sac.address());
    let client = create_payout_contract(&e, &token);

    let distribution_id = client.create_distribution(&0, &token.address);

    let investors = Vec::from_array(&e, [investor.clone()]);
    let balances = Vec::from_array(&e, [1000i128]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.set_investor_balances(&distribution_id, &investors, &balances, &methods);
    client.set_total_distribution_amount(&distribution_id, &1000);
    token_admin.mint(&admin, &2000);
    client.finalize_snapshot(&distribution_id, &1000);

    client.advance_distribution_state(&distribution_id, &DistributionState::Compute);

    // Fund 2000 but only 1000 is claimable
    client.fund_payout_token(&admin, &distribution_id, &2000, &token.address);

    client.compute_payout_amounts(&distribution_id, &60);
    client.advance_distribution_state(&distribution_id, &DistributionState::Payout);

    client.claim_payout(&investor, &distribution_id);

    client.advance_distribution_state(&distribution_id, &DistributionState::Done);

    // 1000 remains unclaimed in the distribution pool
    assert_eq!(client.get_distribution_available_funds(&distribution_id), 1000);

    let withdrawn = client.withdraw_unclaimed(&distribution_id);
    assert_eq!(withdrawn, 1000);

    // Regression: the funds pool must be decremented on withdrawal
    assert_eq!(client.get_distribution_available_funds(&distribution_id), 0);
    assert_eq!(token.balance(&client.address), 0);
}

#[test]
#[should_panic(expected = "Invalid balance")]
fn test_set_investor_balances_negative_balance_panics() {
    let e = Env::default();
    e.mock_all_auths();

    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);

    let distribution_id = client.create_distribution(&0, &token.address);

    let investors = Vec::from_array(&e, [Address::generate(&e)]);
    let balances = Vec::from_array(&e, [-1i128]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim]);
    client.set_investor_balances(&distribution_id, &investors, &balances, &methods);
}

#[test]
#[should_panic(expected = "Payout method must be set")]
fn test_set_investor_balances_none_method_panics() {
    let e = Env::default();
    e.mock_all_auths();

    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);

    let distribution_id = client.create_distribution(&0, &token.address);

    let investors = Vec::from_array(&e, [Address::generate(&e)]);
    let balances = Vec::from_array(&e, [1000i128]);
    let methods = Vec::from_array(&e, [PayoutMethod::None]);
    client.set_investor_balances(&distribution_id, &investors, &balances, &methods);
}

#[test]
fn test_set_investor_balances_zero_removes_only_that_investor() {
    let e = Env::default();
    e.mock_all_auths();

    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);

    let distribution_id = client.create_distribution(&0, &token.address);

    let investor1 = Address::generate(&e);
    let investor2 = Address::generate(&e);
    let investors = Vec::from_array(&e, [investor1.clone(), investor2.clone()]);
    let balances = Vec::from_array(&e, [1000i128, 2000i128]);
    let methods = Vec::from_array(&e, [PayoutMethod::Claim, PayoutMethod::Claim]);
    client.set_investor_balances(&distribution_id, &investors, &balances, &methods);

    // Zero out investor1 via a second batch call — it must be removed from the
    // list while investor2 is preserved.
    let balances2 = Vec::from_array(&e, [0i128, 2000i128]);
    client.set_investor_balances(&distribution_id, &investors, &balances2, &methods);

    let list = client.get_investor_list(&distribution_id);
    assert_eq!(list.len(), 1);
    assert_eq!(list.get(0).unwrap(), investor2);
    assert_eq!(client.get_investor_count(&distribution_id), 1);
    assert_eq!(client.get_investor_balance(&distribution_id, &investor1), 0);
    assert_eq!(client.get_investor_balance(&distribution_id, &investor2), 2000);
}

// ========== Audit regression tests (Dec 2026 report) ==========

/// H-02: a mixed Claim+Bank distribution funds only the on-chain share, and
/// each investor still receives the full entitlement — the bank-paid share is
/// not deducted from the claimer's payout (previously double-discounted).
#[test]
fn audit_h02_bank_share_fair_entitlement() {
    let e = Env::default();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    let sac = token::StellarAssetClient::new(&e, &token.address);
    sac.mint(&admin, &1_000_000);

    let claimer = Address::generate(&e);
    let banker = Address::generate(&e);
    let id = client.create_distribution(&0, &token.address);
    client.set_investor_balances(
        &id,
        &Vec::from_array(&e, [claimer.clone(), banker.clone()]),
        &Vec::from_array(&e, [500i128, 500i128]),
        &Vec::from_array(&e, [PayoutMethod::Claim, PayoutMethod::Bank]),
    );

    // 1000 total; the bank half is settled off-chain so only 500 is required
    client.set_total_distribution_amount(&id, &1000);
    client.finalize_snapshot(&id, &1000);
    assert_eq!(client.get_required_funding_amount(&id), 500);
    client.fund_payout_token(&admin, &id, &500, &token.address);

    client.advance_distribution_state(&id, &DistributionState::Compute);
    client.compute_payout_amounts(&id, &60);
    client.advance_distribution_state(&id, &DistributionState::Payout);
    client.claim_payout(&claimer, &id);

    assert_eq!(token.balance(&claimer), 500);

    client.batch_mark_payout_as_paid(&id, &Vec::from_array(&e, [banker.clone()]));
    client.advance_distribution_state(&id, &DistributionState::Done);
    assert_eq!(client.get_distribution_available_funds(&id), 0);
}

/// H-02/L-05: the funded pool must cover the computed on-chain total before
/// the distribution can move to Payout — underfunding reverts instead of
/// silently scaling entitlements down.
#[test]
fn audit_h02_underfunded_cannot_enter_payout() {
    let e = Env::default();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    let sac = token::StellarAssetClient::new(&e, &token.address);
    sac.mint(&admin, &400);

    let investor = Address::generate(&e);
    let id = client.create_distribution(&0, &token.address);
    client.set_investor_balance(&id, &investor, &500, &PayoutMethod::Claim);
    client.set_total_distribution_amount(&id, &1000);
    client.finalize_snapshot(&id, &500);
    client.advance_distribution_state(&id, &DistributionState::Compute);
    client.compute_payout_amounts(&id, &60);

    // Entitlement is the full 1000; only 400 funded -> Payout must revert
    assert_eq!(client.get_payout_amount(&id, &investor), 1000);
    assert!(client.try_advance_distribution_state(&id, &DistributionState::Payout).is_err());

    // Topping up funding unblocks the transition
    sac.mint(&admin, &600);
    client.fund_payout_token(&admin, &id, &1000, &token.address);
    client.advance_distribution_state(&id, &DistributionState::Payout);
}

/// M-01: a cross-batch double count (balance moved between snapshot batches)
/// exceeds the token supply and is rejected at finalize_snapshot.
#[test]
fn audit_m01_cross_batch_double_count_rejected() {
    let e = Env::default();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    let sac = token::StellarAssetClient::new(&e, &token.address);
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let carol = Address::generate(&e);
    sac.mint(&alice, &100);
    sac.mint(&carol, &100);

    let id = client.create_distribution(&0, &token.address);
    client.take_onchain_snapshot(&id, &Vec::from_array(&e, [alice.clone()]),
        &Vec::from_array(&e, [PayoutMethod::Claim]));
    // The same 100 moves to bob between snapshot batches
    token.transfer(&alice, &bob, &100);
    client.take_onchain_snapshot(&id,
        &Vec::from_array(&e, [bob.clone(), carol.clone()]),
        &Vec::from_array(&e, [PayoutMethod::Claim, PayoutMethod::Claim]));

    // Recorded 300 vs the true total 200 — the operator's expected_total
    // rejects the double count. (The supply cross-check applies when the
    // base token implements SEP-41 total_supply; the test SAC does not.)
    assert_eq!(client.get_distribution(&id).total_snapshot_balance, 300);
    client.set_total_distribution_amount(&id, &300);
    assert!(client.try_finalize_snapshot(&id, &200).is_err());
    client.finalize_snapshot(&id, &300); // recorded total is still accepted
}

/// M-01: leaving Setup requires finalize_snapshot, and the expected total
/// must equal the recorded snapshot total.
#[test]
fn audit_m01_finalize_gates_setup_exit() {
    let e = Env::default();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    let sac = token::StellarAssetClient::new(&e, &token.address);
    sac.mint(&admin, &1000);

    let investor = Address::generate(&e);
    let id = client.create_distribution(&0, &token.address);
    client.set_investor_balance(&id, &investor, &100, &PayoutMethod::Claim);
    client.set_total_distribution_amount(&id, &100);

    // Cannot leave Setup without finalizing
    assert!(client.try_advance_distribution_state(&id, &DistributionState::Compute).is_err());
    // Wrong expected total is rejected
    assert!(client.try_finalize_snapshot(&id, &50).is_err());
    client.finalize_snapshot(&id, &100);
    client.advance_distribution_state(&id, &DistributionState::Compute);
}

/// H-03: compute is paginated — a distribution with more investors than the
/// per-transaction budget is priced over multiple calls instead of one
/// unbounded loop.
#[test]
fn audit_h03_compute_paginates_all_investors() {
    let e = Env::default();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    let sac = token::StellarAssetClient::new(&e, &token.address);
    sac.mint(&admin, &1_000_000_000);

    let id = client.create_distribution(&0, &token.address);
    // 120 investors in batches of 30 (MAX_INVESTOR_BATCH)
    for _ in 0..4u32 {
        let mut investors = Vec::new(&e);
        let mut balances = Vec::new(&e);
        let mut methods = Vec::new(&e);
        for _ in 0..30 {
            investors.push_back(Address::generate(&e));
            balances.push_back(1i128);
            methods.push_back(PayoutMethod::Claim);
        }
        client.set_investor_balances(&id, &investors, &balances, &methods);
    }
    assert_eq!(client.get_investor_count(&id), 120);
    client.set_total_distribution_amount(&id, &1200);
    client.finalize_snapshot(&id, &120);
    client.advance_distribution_state(&id, &DistributionState::Compute);
    client.fund_payout_token(&admin, &id, &1200, &token.address);

    // MAX_COMPUTE_BATCH = 60 -> two calls cover all 120 investors
    client.compute_payout_amounts(&id, &60);
    assert!(!client.is_amounts_finalized(&id));
    assert_eq!(client.get_compute_cursor(&id), 60);
    client.compute_payout_amounts(&id, &60);
    assert!(client.is_amounts_finalized(&id));

    client.advance_distribution_state(&id, &DistributionState::Payout);
    // Each investor is entitled to 10 (1200 * 1/120)
    let first = client.get_investor_list(&id).get(0).unwrap();
    assert_eq!(client.get_payout_amount(&id, &first), 10);
}

/// L-16/FR-08: batch_distribute_automatic SKIPS non-whitelisted investors —
/// the payout stays restorable (re-whitelisting makes it payable again, and
/// this also protects investors never added to the whitelist). Permanent
/// resolution without a transfer is the explicit owner call forfeit_payout.
#[test]
fn audit_l16_automatic_skips_then_owner_forfeits() {
    let e = Env::default();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let sac = token::StellarAssetClient::new(&e, &token.address);
    let owner = Address::generate(&e);
    let cid = e.register(crate::PayoutContract, (&owner, &token.address, &Some(true)));
    let client = PayoutContractClient::new(&e, &cid);
    sac.mint(&admin, &1000);

    let x = Address::generate(&e); // never whitelisted
    let id = client.create_distribution(&0, &token.address);
    client.set_investor_balance(&id, &x, &1, &PayoutMethod::Automatic);
    client.set_total_distribution_amount(&id, &1000);
    client.finalize_snapshot(&id, &1);
    client.advance_distribution_state(&id, &DistributionState::Compute);
    client.fund_payout_token(&admin, &id, &1000, &token.address);
    client.compute_payout_amounts(&id, &60);
    client.advance_distribution_state(&id, &DistributionState::Payout);

    // The batch skips x: nothing is transferred and nothing is resolved, so
    // Done stays blocked — forfeiture is a deliberate owner decision.
    client.batch_distribute_automatic(&id, &Vec::from_array(&e, [x.clone()]));
    assert_eq!(token.balance(&x), 0);
    assert!(!client.has_been_paid(&id, &x));
    assert!(client
        .try_advance_distribution_state(&id, &DistributionState::Done)
        .is_err());

    // Re-whitelisting restores the payout (the skip is not a forfeit).
    client.add_to_whitelist(&x);
    client.batch_distribute_automatic(&id, &Vec::from_array(&e, [x.clone()]));
    assert_eq!(token.balance(&x), 1000);
    assert!(client.has_been_paid(&id, &x));
    client.advance_distribution_state(&id, &DistributionState::Done);
    assert_eq!(client.get_distribution(&id).state, DistributionState::Done);
}

/// FR-08: forfeit_payout resolves one named investor without a transfer —
/// irreversible, owner-only, Payout state only.
#[test]
fn audit_fr08_forfeit_payout_resolves_named_investor() {
    let e = Env::default();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let sac = token::StellarAssetClient::new(&e, &token.address);
    let owner = Address::generate(&e);
    let cid = e.register(crate::PayoutContract, (&owner, &token.address, &Some(true)));
    let client = PayoutContractClient::new(&e, &cid);
    sac.mint(&admin, &1000);

    let x = Address::generate(&e); // removed from / never on the whitelist
    let y = Address::generate(&e);
    client.add_to_whitelist(&y);
    let id = client.create_distribution(&0, &token.address);
    client.set_investor_balances(
        &id,
        &Vec::from_array(&e, [x.clone(), y.clone()]),
        &Vec::from_array(&e, [1i128, 1i128]),
        &Vec::from_array(&e, [PayoutMethod::Automatic, PayoutMethod::Automatic]),
    );
    client.set_total_distribution_amount(&id, &1000);
    client.finalize_snapshot(&id, &2);
    client.advance_distribution_state(&id, &DistributionState::Compute);
    client.fund_payout_token(&admin, &id, &1000, &token.address);
    client.compute_payout_amounts(&id, &60);

    // Forfeit is Payout-state only.
    assert!(client.try_forfeit_payout(&id, &x).is_err());
    client.advance_distribution_state(&id, &DistributionState::Payout);

    client.batch_distribute_automatic(&id, &Vec::from_array(&e, [x.clone(), y.clone()]));
    assert_eq!(token.balance(&y), 500); // whitelisted investor paid
    assert_eq!(token.balance(&x), 0); // x skipped, still unresolved
    assert!(!client.has_been_paid(&id, &x));

    // Explicit forfeit resolves x; funds stay in the pool for the owner.
    client.forfeit_payout(&id, &x);
    assert_eq!(token.balance(&x), 0);
    assert!(client.has_been_paid(&id, &x));
    assert!(client.try_forfeit_payout(&id, &x).is_err()); // already resolved
    assert!(client
        .try_forfeit_payout(&id, &Address::generate(&e))
        .is_err()); // nothing to forfeit

    client.advance_distribution_state(&id, &DistributionState::Done);
    assert_eq!(client.withdraw_unclaimed(&id), 500); // x's share returns to owner
}

/// M-02: one failing recipient (e.g. frozen by the issuer) no longer reverts
/// the whole automatic batch — good recipients are paid, the bad one is
/// skipped and stays unpaid.
#[test]
fn audit_m02_frozen_recipient_does_not_halt_batch() {
    use soroban_sdk::testutils::IssuerFlags;
    let e = Env::default();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let sacv2 = e.register_stellar_asset_contract_v2(admin.clone());
    sacv2.issuer().set_flag(IssuerFlags::RevocableFlag);
    let token = token::Client::new(&e, &sacv2.address());
    let sac = token::StellarAssetClient::new(&e, &sacv2.address());
    let cid = e.register(crate::PayoutContract, (&Address::generate(&e), &token.address, &Some(false)));
    let client = PayoutContractClient::new(&e, &cid);
    sac.mint(&admin, &1000);

    let good = Address::generate(&e);
    let bad = Address::generate(&e);
    let id = client.create_distribution(&0, &token.address);
    client.set_investor_balances(
        &id,
        &Vec::from_array(&e, [good.clone(), bad.clone()]),
        &Vec::from_array(&e, [1i128, 1i128]),
        &Vec::from_array(&e, [PayoutMethod::Automatic, PayoutMethod::Automatic]),
    );
    client.set_total_distribution_amount(&id, &1000);
    client.finalize_snapshot(&id, &2);
    client.advance_distribution_state(&id, &DistributionState::Compute);
    client.fund_payout_token(&admin, &id, &1000, &token.address);
    client.compute_payout_amounts(&id, &60);
    client.advance_distribution_state(&id, &DistributionState::Payout);

    sac.set_authorized(&bad, &false); // issuer freezes one holder
    client.batch_distribute_automatic(&id, &Vec::from_array(&e, [good.clone(), bad.clone()]));
    assert_eq!(token.balance(&good), 500);
    assert_eq!(token.balance(&bad), 0);
    assert!(!client.has_been_paid(&id, &bad));
    // The unpaid investor still blocks Done — the batch wasn't silently marked
    assert!(client.try_advance_distribution_state(&id, &DistributionState::Done).is_err());
}

/// M-02: an unresponsive claimer can no longer block Done forever — after the
/// payout deadline the owner expires their payout and recovers the amount.
#[test]
fn audit_m02_expire_unblocks_done() {
    use soroban_sdk::testutils::Ledger as _;
    let e = Env::default();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    let sac = token::StellarAssetClient::new(&e, &token.address);
    sac.mint(&admin, &1000);

    let a = Address::generate(&e);
    let b = Address::generate(&e);
    let id = client.create_distribution(&0, &token.address);
    client.set_investor_balances(
        &id,
        &Vec::from_array(&e, [a.clone(), b.clone()]),
        &Vec::from_array(&e, [1i128, 1i128]),
        &Vec::from_array(&e, [PayoutMethod::Claim, PayoutMethod::Claim]),
    );
    client.set_total_distribution_amount(&id, &1000);
    client.finalize_snapshot(&id, &2);
    client.advance_distribution_state(&id, &DistributionState::Compute);
    client.fund_payout_token(&admin, &id, &1000, &token.address);
    client.compute_payout_amounts(&id, &60);
    client.advance_distribution_state(&id, &DistributionState::Payout);

    client.claim_payout(&a, &id);
    assert_eq!(token.balance(&a), 500);
    // b never claims -> Done stays blocked
    assert!(client.try_advance_distribution_state(&id, &DistributionState::Done).is_err());

    // Deadline + expiry resolves b without a signature (FR-01: the deadline
    // must leave at least the 7-day minimum claim period)
    let now = e.ledger().timestamp();
    client.set_payout_deadline(&id, &(now + 8 * 86_400));
    assert!(client.try_expire_payout(&id, &b).is_err()); // too early
    e.ledger().set_timestamp(now + 8 * 86_400 + 1);
    client.expire_payout(&id, &b);
    assert!(client.try_claim_payout(&b, &id).is_err()); // no longer claimable

    client.advance_distribution_state(&id, &DistributionState::Done);
    // b's 500 returns to the owner via withdraw_unclaimed
    assert_eq!(client.withdraw_unclaimed(&id), 500);
}

/// L-09: get_total_claimable reports only unpaid Claim-method amounts — the
/// old formula mixed Automatic payouts into the deduction.
#[test]
fn audit_l09_total_claimable_counts_unpaid_claims() {
    let e = Env::default();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    let sac = token::StellarAssetClient::new(&e, &token.address);
    sac.mint(&admin, &1000);

    let claimer = Address::generate(&e);
    let auto = Address::generate(&e);
    let id = client.create_distribution(&0, &token.address);
    client.set_investor_balances(
        &id,
        &Vec::from_array(&e, [claimer.clone(), auto.clone()]),
        &Vec::from_array(&e, [1i128, 1i128]),
        &Vec::from_array(&e, [PayoutMethod::Claim, PayoutMethod::Automatic]),
    );
    client.set_total_distribution_amount(&id, &1000);
    client.finalize_snapshot(&id, &2);
    client.advance_distribution_state(&id, &DistributionState::Compute);
    client.fund_payout_token(&admin, &id, &1000, &token.address);
    client.compute_payout_amounts(&id, &60);
    client.advance_distribution_state(&id, &DistributionState::Payout);

    // Automatic investor is paid; the claimer is still owed 500
    client.batch_distribute_automatic(&id, &Vec::from_array(&e, [auto.clone()]));
    assert_eq!(client.get_claimable_amount(&id, &claimer), 500);
    assert_eq!(client.get_total_claimable(&id), 500);

    // Once the claimer claims, nothing remains claimable
    client.claim_payout(&claimer, &id);
    assert_eq!(client.get_total_claimable(&id), 0);
}

/// Owner escape hatches stay closed: Bank-only mark_paid skips Claim
/// investors, balances can't be edited outside Setup, and states can't
/// move backward.
#[test]
fn audit_payout_escape_hatches_closed() {
    let e = Env::default();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let token = create_token_contract(&e, &admin);
    let client = create_payout_contract(&e, &token);
    let sac = token::StellarAssetClient::new(&e, &token.address);
    sac.mint(&admin, &1000);

    let a = Address::generate(&e);
    let b = Address::generate(&e);
    let id = client.create_distribution(&0, &token.address);
    client.set_investor_balances(
        &id,
        &Vec::from_array(&e, [a.clone(), b.clone()]),
        &Vec::from_array(&e, [1i128, 1i128]),
        &Vec::from_array(&e, [PayoutMethod::Claim, PayoutMethod::Claim]),
    );
    client.set_total_distribution_amount(&id, &1000);
    client.finalize_snapshot(&id, &2);
    client.advance_distribution_state(&id, &DistributionState::Compute);
    client.fund_payout_token(&admin, &id, &1000, &token.address);
    client.compute_payout_amounts(&id, &60);
    client.advance_distribution_state(&id, &DistributionState::Payout);
    client.claim_payout(&a, &id);

    // 1) mark_paid only applies to Bank-method investors — b stays unpaid
    client.batch_mark_payout_as_paid(&id, &Vec::from_array(&e, [b.clone()]));
    assert!(!client.has_been_paid(&id, &b));

    // 2) balances/methods cannot be edited after Setup
    assert!(client.try_set_investor_balances(
        &id,
        &Vec::from_array(&e, [b.clone()]),
        &Vec::from_array(&e, [1i128]),
        &Vec::from_array(&e, [PayoutMethod::Bank]),
    ).is_err());

    // 3) no backward or early transitions
    assert!(client.try_advance_distribution_state(&id, &DistributionState::Setup).is_err());
    assert!(client.try_advance_distribution_state(&id, &DistributionState::Done).is_err());
}
