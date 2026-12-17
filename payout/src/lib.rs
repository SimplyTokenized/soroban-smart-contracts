#![no_std]

use soroban_sdk::{contract, contractevent, contractimpl, contracttype, token, Address, Bytes, BytesN, Env, I256, InvokeError, MuxedAddress, Symbol, Val, Vec};
use stellar_access::ownable::{self as ownable, Ownable};
use stellar_contract_utils::pausable::{self as pausable, Pausable};
use stellar_contract_utils::upgradeable::{self as upgradeable, Upgradeable};
use stellar_macros::{only_owner, when_not_paused};

// TTL constants for persistent storage (ledger-based)
// Mainnet max entry TTL is 3,110,400 ledgers. Every touched entry is renewed
// to the maximum — a lower threshold silently fails on fresh entries, which
// start at min persistent TTL (~2.07M) and would age out anyway (L-06).
const TARGET_TTL: u32 = 3_110_400;

// Storage keys
const BASE_TOKEN_KEY: &str = "base_token";
const NEXT_DISTRIBUTION_ID_KEY: &str = "next_distribution_id";
const REQUIRE_WHITELIST_KEY: &str = "require_whitelist";
const CONTRACT_VERSION_KEY: &str = "contract_version";

// Contract version - increment on upgrades
const CONTRACT_VERSION: u32 = 3;

// Per-operation batch limits (H-03). Soroban limits every transaction to 400
// footprint entries, 200 written entries and 16,384 bytes of events, so each
// operation gets its own bound measured against the tightest limit it hits:
// - registering investors writes ~3 entries per investor
// - computing payouts touches ~4 entries per investor
// - automatic payouts emit ~404 bytes of events per investor
// - marking Bank payouts emits ~168 bytes of events per investor
// set_investor_balances writes ~5 ledger entries per investor and the
// transaction footprint limit is 400 entries / 200 writes — 50 investors
// would exceed both (measured: 557 reads, 252 writes).
const MAX_INVESTOR_BATCH: u64 = 30;
// compute_payout_amounts touches ~6 ledger entries per investor; 80 would
// exceed the 400-entry transaction footprint limit (measured: 494).
const MAX_COMPUTE_BATCH: u64 = 60;
const MAX_AUTOMATIC_BATCH: u64 = 30;
const MAX_MARK_PAID_BATCH: u64 = 80;
const MAX_MANUAL_BATCH: u64 = 50;
// FR-07: a removal writes ~7 entries (swap-with-last in the index, three
// removes, amount unwind) versus ~5 for an add. Measured: 29 removals exceed
// the 200-write network limit, so removals are capped separately per batch.
const MAX_REMOVAL_BATCH: u64 = 20;
// L-06: extend_distribution_ttl touches 8 persistent entries per investor plus
// ~11 per-distribution entries; 20 investors stay well under the 200-write /
// 400-entry footprint limits.
const MAX_TTL_BATCH: u64 = 20;
// FR-01: a payout deadline must leave investors at least this long to claim.
// Without a floor, a deadline only seconds in the future is equivalent to the
// past-deadline attack: set it, wait a moment, expire every unclaimed payout.
const MIN_CLAIM_PERIOD_SECS: u64 = 7 * 86_400;
// FR-09: the deadline setter is monotonic-later, so a deadline entered too
// far ahead (e.g. in milliseconds) could never be corrected — cap the horizon.
const MAX_DEADLINE_HORIZON_SECS: u64 = 366 * 86_400;

// Distribution modes
#[derive(Clone, Copy, PartialEq, Debug)]
#[contracttype]
pub enum DistributionMode {
    Proportional = 0,  // Snapshot-proportional payout calculation
    Manual = 1,        // Exact per-investor amounts set by admin
}

// Distribution state lifecycle
#[derive(Clone, Copy, PartialEq, Debug)]
#[contracttype]
pub enum DistributionState {
    Setup = 0,   // Configuring investors and amounts
    Compute = 1, // Pre-computing payout amounts
    Payout = 2,  // Payouts active
    Done = 3,    // Distribution finished
}

// Payout methods
#[derive(Clone, Copy, PartialEq, Debug)]
#[contracttype]
pub enum PayoutMethod {
    None = 0,        // Not set
    Claim = 1,       // Investor claims directly
    Automatic = 2,   // Automatic distribution
    Bank = 3,        // Bank transfer
}

// Distribution structure
#[derive(Clone)]
#[contracttype]
pub struct Distribution {
    pub distribution_id: u64,
    pub snapshot_ledger: u64,           // Ledger height for snapshot
    pub total_snapshot_balance: i128,   // Total balance across all investors
    pub payout_token: Address,          // Payout token address
    pub payout_token_amount: i128,      // Total funded on-chain (Claim + Automatic)
    pub claim_balance: i128,            // Total snapshot balance for Claim investors
    pub automatic_balance: i128,        // Total snapshot balance for Automatic investors
    pub bank_balance: i128,             // Total snapshot balance for Bank investors
    pub investor_count: u64,            // Number of investors
    pub payout_token_claimed: i128,     // Total amount claimed so far
    pub total_distribution_amount: i128,// Full intended distribution amount
    pub distribution_mode: DistributionMode,
    pub state: DistributionState,
    pub initialized: bool,
}

// Data keys for storage
#[derive(Clone)]
#[contracttype]
pub enum DataKey {
    Distribution(u64),
    SnapshotBalance(u64, Address),
    IsInvestor(u64, Address),
    PayoutPreference(u64, Address),
    PaidOut(u64, Address),
    PayoutAmount(u64, Address),
    DistributionFunds(u64, Address),
    InvestorList(u64),            // legacy: kept for reading pre-v2 distributions
    Whitelist(Address),
    // v2: indexed investor list and per-distribution counters so no
    // transaction ever loops over the full investor set (H-03)
    InvestorAt(u64, u64),         // (distribution_id, index) -> Address
    InvestorIndex(u64, Address),  // (distribution_id, address) -> index
    ComputeCursor(u64),           // next investor index to price (Proportional)
    PayableCount(u64),            // investors with a payout amount > 0
    PaidCount(u64),               // investors marked paid (incl. expired)
    OnchainPayoutTotal(u64),      // sum of payouts needing on-chain funding
    ClaimOutstanding(u64),        // unpaid Claim-method payout total
    AmountsFinalized(u64),        // all payout amounts computed
    SnapshotFinalized(u64),       // snapshot total verified by owner
    PayoutDeadline(u64),          // timestamp after which payouts may expire
}

// Event structs
#[derive(Clone)]
#[contracttype]
pub struct DistributionCreatedEvent {
    pub distribution_id: u64,
    pub snapshot_ledger: u64,
    pub payout_token: Address,
}

#[derive(Clone)]
#[contracttype]
pub struct DistributionStateAdvancedEvent {
    pub distribution_id: u64,
    pub new_state: DistributionState,
}

#[derive(Clone)]
#[contracttype]
pub struct WhitelistUpdatedEvent {
    pub account: Address,
    pub enabled: bool,
}

#[derive(Clone)]
#[contracttype]
pub struct WhitelistRequirementUpdatedEvent {
    pub required: bool,
}

// Typed contract events (preserve the legacy topics/data wire format)
#[contractevent(topics = ["distribution_created"], data_format = "single-value")]
#[derive(Clone)]
pub struct DistributionCreated {
    #[topic]
    pub distribution_id: u64,
    pub data: DistributionCreatedEvent,
}

#[contractevent(topics = ["distribution_state_advanced"], data_format = "single-value")]
#[derive(Clone)]
pub struct DistributionStateAdvanced {
    #[topic]
    pub distribution_id: u64,
    pub data: DistributionStateAdvancedEvent,
}

#[contractevent(topics = ["unclaimed_withdrawn"], data_format = "single-value")]
#[derive(Clone)]
pub struct UnclaimedWithdrawn {
    #[topic]
    pub distribution_id: u64,
    pub amount: i128,
}

#[contractevent(topics = ["investor_balances_set"], data_format = "vec")]
#[derive(Clone)]
pub struct InvestorBalancesSet {
    #[topic]
    pub distribution_id: u64,
    pub investor_count: u64,
    pub total_snapshot_balance: i128,
}

#[contractevent(topics = ["investor_balance_added"], data_format = "vec")]
#[derive(Clone)]
pub struct InvestorBalanceAdded {
    #[topic]
    pub distribution_id: u64,
    pub investor: Address,
    pub balance: i128,
    pub total_snapshot_balance: i128,
}

#[contractevent(topics = ["payout_token_funded"], data_format = "vec")]
#[derive(Clone)]
pub struct PayoutTokenFunded {
    #[topic]
    pub distribution_id: u64,
    pub amount: i128,
    pub payout_token_amount: i128,
}

#[contractevent(topics = ["distribution_total_amount_set"], data_format = "single-value")]
#[derive(Clone)]
pub struct DistributionTotalAmountSet {
    #[topic]
    pub distribution_id: u64,
    pub amount: i128,
}

#[contractevent(topics = ["payout_amount_scaled"], data_format = "vec")]
#[derive(Clone)]
pub struct PayoutAmountScaled {
    #[topic]
    pub distribution_id: u64,
    pub total_payout_amount: i128,
    pub actual_payout_amount: i128,
}

#[contractevent(topics = ["payout_amounts_computed"], data_format = "single-value")]
#[derive(Clone)]
pub struct PayoutAmountsComputed {
    #[topic]
    pub distribution_id: u64,
    pub total_payout_amount: i128,
}

#[contractevent(topics = ["manual_payout_amounts_set"], data_format = "single-value")]
#[derive(Clone)]
pub struct ManualPayoutAmountsSet {
    #[topic]
    pub distribution_id: u64,
    pub investor_count: u32,
}

#[contractevent(topics = ["payout_claimed"], data_format = "vec")]
#[derive(Clone)]
pub struct PayoutClaimed {
    #[topic]
    pub distribution_id: u64,
    pub investor: Address,
    pub amount: i128,
}

#[contractevent(topics = ["payout_marked_as_paid"], data_format = "vec")]
#[derive(Clone)]
pub struct PayoutMarkedAsPaid {
    #[topic]
    pub distribution_id: u64,
    pub investor: Address,
    pub amount: i128,
}

#[contractevent(topics = ["whitelist_updated"], data_format = "single-value")]
#[derive(Clone)]
pub struct WhitelistUpdated {
    #[topic]
    pub account: Address,
    pub data: WhitelistUpdatedEvent,
}

#[contractevent(topics = ["whitelist_requirement_updated"], data_format = "single-value")]
#[derive(Clone)]
pub struct WhitelistRequirementUpdated {
    pub data: WhitelistRequirementUpdatedEvent,
}

#[contractevent(topics = ["snapshot_finalized"], data_format = "single-value")]
#[derive(Clone)]
pub struct SnapshotFinalized {
    #[topic]
    pub distribution_id: u64,
    pub total_snapshot_balance: i128,
}

#[contractevent(topics = ["payout_deadline_set"], data_format = "single-value")]
#[derive(Clone)]
pub struct PayoutDeadlineSet {
    #[topic]
    pub distribution_id: u64,
    pub deadline: u64,
}

#[contractevent(topics = ["payout_expired"], data_format = "vec")]
#[derive(Clone)]
pub struct PayoutExpired {
    #[topic]
    pub distribution_id: u64,
    pub investor: Address,
    pub amount: i128,
}

#[contractevent(topics = ["payout_skipped"], data_format = "vec")]
#[derive(Clone)]
pub struct PayoutSkipped {
    #[topic]
    pub distribution_id: u64,
    pub investor: Address,
    pub amount: i128,
}

#[contractevent(topics = ["payout_forfeited"], data_format = "vec")]
#[derive(Clone)]
pub struct PayoutForfeited {
    #[topic]
    pub distribution_id: u64,
    pub investor: Address,
    pub amount: i128,
}

#[contractevent(topics = ["payout_failed"], data_format = "vec")]
#[derive(Clone)]
pub struct PayoutFailed {
    #[topic]
    pub distribution_id: u64,
    pub investor: Address,
    pub amount: i128,
}

#[contract]
pub struct PayoutContract;

#[contractimpl]
impl PayoutContract {
    /// Initialize the payout contract
    pub fn __constructor(
        e: &Env,
        owner: Address,
        base_token: Address,
        whitelist_required: Option<bool>,
    ) {
        // Validate inputs (L-12): base_token must actually be a token contract
        token::Client::new(e, &base_token).decimals();

        Self::_bump_ttl(e);

        // Set ownership
        ownable::set_owner(e, &owner);
        
        // Store base token address (used to determine allocations)
        e.storage()
            .persistent()
            .set(
                &Bytes::from_slice(e, BASE_TOKEN_KEY.as_bytes()),
                &base_token,
            );
        
        // Initialize distribution ID counter
        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, NEXT_DISTRIBUTION_ID_KEY.as_bytes()), &1u64);

        // Whitelist requirement (configurable at deployment, defaults to false)
        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, REQUIRE_WHITELIST_KEY.as_bytes()), &whitelist_required.unwrap_or(false));

        // Set contract version for upgrade tracking
        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, CONTRACT_VERSION_KEY.as_bytes()), &CONTRACT_VERSION);
    }

    // ========== Phase 1: Distribution Management ==========

    /// Create a new distribution in Proportional mode
    #[only_owner]
    #[when_not_paused]
    pub fn create_distribution(
        e: &Env,
        snapshot_ledger: u64,
        payout_token: Address,
    ) -> u64 {
        Self::_create_distribution(e, snapshot_ledger, payout_token, DistributionMode::Proportional)
    }

    /// Create a new distribution with specific mode
    #[only_owner]
    #[when_not_paused]
    pub fn create_distribution_with_mode(
        e: &Env,
        snapshot_ledger: u64,
        payout_token: Address,
        mode: DistributionMode,
    ) -> u64 {
        Self::_create_distribution(e, snapshot_ledger, payout_token, mode)
    }

    fn _create_distribution(
        e: &Env,
        snapshot_ledger: u64,
        payout_token: Address,
        mode: DistributionMode,
    ) -> u64 {
        Self::_bump_ttl(e);

        // Validate snapshot ledger is not in the future
        let current_ledger = e.ledger().sequence() as u64;
        if snapshot_ledger > current_ledger {
            panic!("Invalid snapshot ledger: cannot be in the future");
        }

        // Validate payout_token is actually a token contract (L-12)
        token::Client::new(e, &payout_token).decimals();

        let distribution_id: u64 = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, NEXT_DISTRIBUTION_ID_KEY.as_bytes()))
            .unwrap_or(1u64);
        
        let distribution = Distribution {
            distribution_id,
            snapshot_ledger,
            total_snapshot_balance: 0,
            payout_token: payout_token.clone(),
            payout_token_amount: 0,
            claim_balance: 0,
            automatic_balance: 0,
            bank_balance: 0,
            investor_count: 0,
            payout_token_claimed: 0,
            total_distribution_amount: 0,
            distribution_mode: mode,
            state: DistributionState::Setup,
            initialized: true,
        };
        
        e.storage()
            .persistent()
            .set(&DataKey::Distribution(distribution_id), &distribution);
        Self::_extend_key(e, &DataKey::Distribution(distribution_id));
        
        e.storage()
            .persistent()
            .set(
                &Bytes::from_slice(e, NEXT_DISTRIBUTION_ID_KEY.as_bytes()),
                &(distribution_id + 1),
            );
        
        // Emit event
        DistributionCreated {
            distribution_id,
            data: DistributionCreatedEvent {
                distribution_id,
                snapshot_ledger,
                payout_token: payout_token.clone(),
            },
        }
        .publish(e);
        
        distribution_id
    }

    /// Get distribution details
    pub fn get_distribution(e: &Env, distribution_id: u64) -> Distribution {
        e.storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"))
    }

    /// Advance distribution state (admin only)
    #[only_owner]
    pub fn advance_distribution_state(
        e: &Env,
        distribution_id: u64,
        new_state: DistributionState,
    ) {
        let mut distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        // Validate state transition
        let current_state = distribution.state;
        let valid_transition = match (current_state, new_state) {
            (DistributionState::Setup, DistributionState::Compute) => true,
            (DistributionState::Compute, DistributionState::Payout) => true,
            (DistributionState::Payout, DistributionState::Done) => true,
            _ => false,
        };

        if !valid_transition {
            panic!("Invalid state transition");
        }

        // FR-06: a pre-v2 distribution must never advance under v2 — its missing
        // counters read as zero, which would let it close unpaid.
        Self::_reject_legacy_distribution(e, distribution_id, &distribution);

        Self::_bump_ttl(e);

        // Leaving Setup requires the owner to have verified the snapshot
        // totals against the token supply (M-01).
        if new_state == DistributionState::Compute {
            let finalized: bool = e
                .storage()
                .persistent()
                .get(&DataKey::SnapshotFinalized(distribution_id))
                .unwrap_or(false);
            if !finalized {
                panic!("Snapshot not finalized: call finalize_snapshot first");
            }
            // FR-05 (follow-up): the totals can be changed again after
            // finalize_snapshot, so re-check them at the gate — a Proportional
            // distribution entering Compute with an empty snapshot or a
            // missing total locks its funds permanently.
            if distribution.distribution_mode == DistributionMode::Proportional {
                if distribution.total_snapshot_balance <= 0 {
                    panic!("Snapshot total is zero: register investors first");
                }
                if distribution.total_distribution_amount <= 0 {
                    panic!("Total distribution amount not set");
                }
            }
        }

        // Validate computation and funding before transitioning to Payout
        if new_state == DistributionState::Payout {
            // Proportional mode must have computed every investor's amount
            // (L-05: the step cannot be skipped).
            if distribution.distribution_mode == DistributionMode::Proportional {
                let finalized: bool = e
                    .storage()
                    .persistent()
                    .get(&DataKey::AmountsFinalized(distribution_id))
                    .unwrap_or(false);
                if !finalized {
                    panic!("Payout amounts not computed");
                }
            }

            // The funded pool must cover the actual on-chain payouts
            // (Claim + Automatic), for both modes (H-02, L-05).
            let onchain_total: i128 = e
                .storage()
                .persistent()
                .get(&DataKey::OnchainPayoutTotal(distribution_id))
                .unwrap_or(0i128);
            if distribution.payout_token_amount < onchain_total {
                panic!("Insufficient funding for payout. Required: {}, Funded: {}", onchain_total, distribution.payout_token_amount);
            }
        }

        // O(1) completion check before transitioning to Done (H-03):
        // every investor owed a payout must be marked paid.
        if new_state == DistributionState::Done {
            let payable: u64 = e
                .storage()
                .persistent()
                .get(&DataKey::PayableCount(distribution_id))
                .unwrap_or(0);
            let paid: u64 = e
                .storage()
                .persistent()
                .get(&DataKey::PaidCount(distribution_id))
                .unwrap_or(0);
            if paid < payable {
                panic!("Cannot complete distribution: investor has not been paid out");
            }
        }

        distribution.state = new_state;
        e.storage()
            .persistent()
            .set(&DataKey::Distribution(distribution_id), &distribution);
        Self::_extend_key(e, &DataKey::Distribution(distribution_id));

        // Emit event
        DistributionStateAdvanced {
            distribution_id,
            data: DistributionStateAdvancedEvent {
                distribution_id,
                new_state,
            },
        }
        .publish(e);
    }

    /// Withdraw unclaimed funds from a completed distribution (owner only)
    #[only_owner]
    pub fn withdraw_unclaimed(e: &Env, distribution_id: u64) -> i128 {
        let mut distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        // Only allow withdrawal from Done distributions
        if distribution.state != DistributionState::Done {
            panic!("Distribution must be in Done state to withdraw unclaimed funds");
        }

        // Calculate unclaimed amount
        let unclaimed_amount = distribution.payout_token_amount - distribution.payout_token_claimed;
        
        if unclaimed_amount <= 0 {
            panic!("No unclaimed funds to withdraw");
        }

        // Get owner address
        let owner = ownable::get_owner(e)
            .expect("Owner not set");

        Self::_bump_ttl(e);

        // Transfer unclaimed funds to owner
        let token_client = token::Client::new(e, &distribution.payout_token);
        token_client.transfer(
            &e.current_contract_address(),
            &MuxedAddress::from(&owner),
            &unclaimed_amount,
        );

        // Decrement the distribution funds pool so available-funds
        // accounting reflects the withdrawal
        let funds_key = DataKey::DistributionFunds(distribution_id, distribution.payout_token.clone());
        let current_funds: i128 = e
            .storage()
            .persistent()
            .get(&funds_key)
            .unwrap_or(0i128);
        Self::_set_and_extend(e, &funds_key, &(current_funds - unclaimed_amount));

        // Update distribution to prevent double-withdrawal
        distribution.payout_token_claimed = distribution.payout_token_amount;
        e.storage()
            .persistent()
            .set(&DataKey::Distribution(distribution_id), &distribution);
        Self::_extend_key(e, &DataKey::Distribution(distribution_id));

        // Emit event
        UnclaimedWithdrawn {
            distribution_id,
            amount: unclaimed_amount,
        }
        .publish(e);

        unclaimed_amount
    }

    // ========== Phase 2: Snapshot & Investor Management ==========

    /// Get investor list for distribution
    /// Get investor list for distribution
    /// Reads the legacy Vec for pre-v2 distributions; for new distributions it
    /// is rebuilt from the indexed entries. This view loads every entry and is
    /// only practical below the read footprint limit (~390 investors); UIs
    /// should page with get_investor_at() instead.
    pub fn get_investor_list(e: &Env, distribution_id: u64) -> Vec<Address> {
        if let Some(list) = e
            .storage()
            .persistent()
            .get::<DataKey, Vec<Address>>(&DataKey::InvestorList(distribution_id))
        {
            return list;
        }
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));
        let mut list = Vec::new(e);
        for i in 0..distribution.investor_count {
            if let Some(addr) = Self::_investor_at(e, distribution_id, i) {
                list.push_back(addr);
            }
        }
        list
    }

    /// Get the investor stored at an index (paged alternative to
    /// get_investor_list, works for any list size).
    pub fn get_investor_at(e: &Env, distribution_id: u64, index: u64) -> Option<Address> {
        Self::_investor_at(e, distribution_id, index)
    }

    /// Set investor balances and payout methods in batch
    #[only_owner]
    pub fn set_investor_balances(
        e: &Env,
        distribution_id: u64,
        investors: Vec<Address>,
        balances: Vec<i128>,
        methods: Vec<PayoutMethod>,
    ) {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        // Validate distribution is in Setup state
        if distribution.state != DistributionState::Setup {
            panic!("Distribution not in Setup state");
        }

        // Validate array lengths
        if investors.len() != balances.len() {
            panic!("Investors and balances length mismatch");
        }
        if investors.len() != methods.len() {
            panic!("Investors and methods length mismatch");
        }

        // Validate batch size
        if investors.is_empty() || investors.len() as u64 > MAX_INVESTOR_BATCH {
            panic!("Invalid batch size");
        }

        Self::_bump_ttl(e);
        Self::_set_investor_balances_internal(e, distribution_id, investors, balances, methods);
    }

    /// Set a single investor balance and payout method
    #[only_owner]
    pub fn set_investor_balance(
        e: &Env,
        distribution_id: u64,
        investor: Address,
        balance: i128,
        method: PayoutMethod,
    ) {
        let mut distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        // Validate distribution is in Setup state
        if distribution.state != DistributionState::Setup {
            panic!("Distribution not in Setup state");
        }

        Self::_bump_ttl(e);
        Self::_apply_investor(e, &mut distribution, distribution_id, investor.clone(), balance, method);
        Self::_clear_snapshot_finalized(e, distribution_id);
        e.storage()
            .persistent()
            .set(&DataKey::Distribution(distribution_id), &distribution);
        Self::_extend_key(e, &DataKey::Distribution(distribution_id));

        // Emit event
        InvestorBalanceAdded {
            distribution_id,
            investor: investor.clone(),
            balance,
            total_snapshot_balance: distribution.total_snapshot_balance,
        }
        .publish(e);
    }

    /// Take on-chain snapshot by reading token balances
    ///
    /// Balances are read live at each call — a holder moving tokens between
    /// batches can be counted twice (M-01). Operators MUST keep the base
    /// token's transfers paused for the whole snapshot window; the
    /// finalize_snapshot() supply check before leaving Setup catches
    /// double-counting regardless.
    #[only_owner]
    pub fn take_onchain_snapshot(
        e: &Env,
        distribution_id: u64,
        investors: Vec<Address>,
        methods: Vec<PayoutMethod>,
    ) {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        // Validate distribution is in Setup state
        if distribution.state != DistributionState::Setup {
            panic!("Distribution not in Setup state");
        }

        // Validate array lengths
        if investors.len() != methods.len() {
            panic!("Investors and methods length mismatch");
        }

        // Validate batch size
        if investors.is_empty() || investors.len() as u64 > MAX_INVESTOR_BATCH {
            panic!("Invalid batch size");
        }

        Self::_bump_ttl(e);

        // Read base token from storage
        let base_token: Address = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, BASE_TOKEN_KEY.as_bytes()))
            .unwrap_or_else(|| panic!("Base token not set"));
        e.storage()
            .persistent()
            .extend_ttl(&Bytes::from_slice(e, BASE_TOKEN_KEY.as_bytes()), TARGET_TTL, TARGET_TTL);

        let token_client = token::Client::new(e, &base_token);
        let mut balances = Vec::new(e);

        for i in 0..investors.len() {
            let investor = investors.get(i).unwrap();
            let method = methods.get(i).unwrap();

            if method == PayoutMethod::None {
                panic!("Payout method must be set");
            }

            // Read balance from token contract
            let balance = token_client.balance(&investor);
            balances.push_back(balance);
        }

        // Use the same logic as set_investor_balances
        Self::_set_investor_balances_internal(e, distribution_id, investors, balances, methods);
    }

    /// Finalize the snapshot after all investor batches are registered (M-01).
    /// The recorded total must equal the operator-computed expected_total and
    /// can never exceed the base token's total supply — a double count between
    /// batches would push the recorded total above the supply.
    /// expected_total should normally equal the base token's total_supply
    /// minus the balances of intentionally excluded holders (e.g. treasury).
    #[only_owner]
    pub fn finalize_snapshot(e: &Env, distribution_id: u64, expected_total: i128) {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        if distribution.state != DistributionState::Setup {
            panic!("Distribution not in Setup state");
        }
        Self::_reject_legacy_distribution(e, distribution_id, &distribution);
        if expected_total < 0 {
            panic!("Invalid expected total");
        }
        // FR-05: an empty Proportional snapshot or one without a total can
        // never leave Compute — the setter is Setup-only and there is no way
        // back. Reject the finalize instead of locking any funded pool. A
        // Manual distribution pays from per-investor amounts, so an empty
        // snapshot there is valid and cannot get stuck.
        if distribution.distribution_mode == DistributionMode::Proportional {
            if distribution.total_snapshot_balance <= 0 {
                panic!("Snapshot total is zero: register investors first");
            }
            if distribution.total_distribution_amount <= 0 {
                panic!("Total distribution amount not set");
            }
        }

        Self::_bump_ttl(e);

        // A double-counted snapshot exceeds what the token could ever hold.
        // total_supply is enforced when the base token exposes it (SEP-41
        // total-supply extension); SAC base tokens may not implement it.
        let base_token: Address = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, BASE_TOKEN_KEY.as_bytes()))
            .unwrap_or_else(|| panic!("Base token not set"));
        let no_args: Vec<Val> = Vec::new(e);
        if let Ok(Ok(supply)) = e.try_invoke_contract::<i128, InvokeError>(
            &base_token,
            &Symbol::new(e, "total_supply"),
            no_args,
        ) {
            if distribution.total_snapshot_balance > supply {
                panic!("Snapshot total exceeds token supply: possible double count");
            }
        }
        if distribution.total_snapshot_balance != expected_total {
            panic!("Snapshot total does not match expected total");
        }

        Self::_set_and_extend(e, &DataKey::SnapshotFinalized(distribution_id), &true);

        SnapshotFinalized {
            distribution_id,
            total_snapshot_balance: distribution.total_snapshot_balance,
        }
        .publish(e);
    }

    /// Apply one investor balance+method change during Setup: add, update or
    /// remove. Maintains the indexed list, per-method totals and the payout
    /// accounting keys.
    fn _apply_investor(
        e: &Env,
        distribution: &mut Distribution,
        distribution_id: u64,
        investor: Address,
        balance: i128,
        method: PayoutMethod,
    ) -> bool {
        if balance < 0 {
            panic!("Invalid balance");
        }
        if method == PayoutMethod::None {
            panic!("Payout method must be set");
        }

        let old_balance: i128 = e
            .storage()
            .persistent()
            .get(&DataKey::SnapshotBalance(distribution_id, investor.clone()))
            .unwrap_or(0i128);

        let old_method: PayoutMethod = e
            .storage()
            .persistent()
            .get(&DataKey::PayoutPreference(distribution_id, investor.clone()))
            .unwrap_or(PayoutMethod::None);

        // Subtract the old balance from its method bucket
        if old_balance > 0 && old_method != PayoutMethod::None {
            match old_method {
                PayoutMethod::Claim => distribution.claim_balance -= old_balance,
                PayoutMethod::Automatic => distribution.automatic_balance -= old_balance,
                PayoutMethod::Bank => distribution.bank_balance -= old_balance,
                PayoutMethod::None => {}
            }
        }

        if balance > 0 {
            if old_balance == 0 {
                // New investor in this distribution
                Self::_set_and_extend(e, &DataKey::IsInvestor(distribution_id, investor.clone()), &true);
                Self::_add_investor_index(e, distribution, distribution_id, investor.clone());
            } else {
                distribution.total_snapshot_balance -= old_balance;
            }

            Self::_set_and_extend(e, &DataKey::SnapshotBalance(distribution_id, investor.clone()), &balance);
            Self::_set_and_extend(e, &DataKey::PayoutPreference(distribution_id, investor.clone()), &method);
            distribution.total_snapshot_balance += balance;

            // Update per-method totals
            match method {
                PayoutMethod::Claim => distribution.claim_balance += balance,
                PayoutMethod::Automatic => distribution.automatic_balance += balance,
                PayoutMethod::Bank => distribution.bank_balance += balance,
                PayoutMethod::None => {}
            }

            // If the method changed after a payout amount was already set
            // (Manual mode allows this in Setup), move the amount between the
            // accounting buckets.
            if old_method != method {
                Self::_reclassify_amount(e, distribution_id, investor, old_method, method);
            }
        } else if balance == 0 && old_balance > 0 {
            // Balance set to zero - remove investor from distribution
            e.storage()
                .persistent()
                .remove(&DataKey::SnapshotBalance(distribution_id, investor.clone()));
            e.storage()
                .persistent()
                .remove(&DataKey::PayoutPreference(distribution_id, investor.clone()));
            e.storage()
                .persistent()
                .remove(&DataKey::IsInvestor(distribution_id, investor.clone()));
            Self::_remove_investor_index(e, distribution, distribution_id, investor.clone());
            distribution.total_snapshot_balance -= old_balance;

            // L-11: a removed investor must not keep a payout amount — clear
            // it and unwind the accounting so Done is not blocked and the
            // funds are not stranded.
            Self::_set_payout_amount(e, distribution_id, investor, old_method, 0);
            return true;
        }
        false
    }

    /// Insert investor into the indexed list at position investor_count.
    fn _add_investor_index(
        e: &Env,
        distribution: &mut Distribution,
        distribution_id: u64,
        investor: Address,
    ) {
        let index = distribution.investor_count;
        Self::_set_and_extend(e, &DataKey::InvestorAt(distribution_id, index), &investor);
        Self::_set_and_extend(e, &DataKey::InvestorIndex(distribution_id, investor), &index);
        distribution.investor_count += 1;
    }

    /// Remove investor from the indexed list via swap-with-last.
    fn _remove_investor_index(
        e: &Env,
        distribution: &mut Distribution,
        distribution_id: u64,
        investor: Address,
    ) {
        let index: u64 = e
            .storage()
            .persistent()
            .get(&DataKey::InvestorIndex(distribution_id, investor.clone()))
            .unwrap_or_else(|| panic!("Investor index not found"));
        let last_index = distribution.investor_count - 1;
        if index != last_index {
            let last: Address = e
                .storage()
                .persistent()
                .get(&DataKey::InvestorAt(distribution_id, last_index))
                .unwrap_or_else(|| panic!("Investor entry not found"));
            Self::_set_and_extend(e, &DataKey::InvestorAt(distribution_id, index), &last);
            Self::_set_and_extend(e, &DataKey::InvestorIndex(distribution_id, last), &index);
        }
        e.storage()
            .persistent()
            .remove(&DataKey::InvestorAt(distribution_id, last_index));
        e.storage()
            .persistent()
            .remove(&DataKey::InvestorIndex(distribution_id, investor));
        distribution.investor_count -= 1;
    }

    /// Move an already-stored payout amount between the on-chain accounting
    /// buckets when an investor's method changes.
    fn _reclassify_amount(
        e: &Env,
        distribution_id: u64,
        investor: Address,
        old_method: PayoutMethod,
        new_method: PayoutMethod,
    ) {
        let amount: i128 = e
            .storage()
            .persistent()
            .get(&DataKey::PayoutAmount(distribution_id, investor.clone()))
            .unwrap_or(0i128);
        if amount <= 0 {
            return;
        }
        let paid: bool = e
            .storage()
            .persistent()
            .get(&DataKey::PaidOut(distribution_id, investor.clone()))
            .unwrap_or(false);
        let old_onchain = Self::_is_onchain_method(old_method);
        let new_onchain = Self::_is_onchain_method(new_method);
        if old_onchain != new_onchain {
            let key = DataKey::OnchainPayoutTotal(distribution_id);
            let total: i128 = e.storage().persistent().get(&key).unwrap_or(0);
            e.storage().persistent().set(
                &key,
                &(if new_onchain { total + amount } else { total - amount }),
            );
        }
        if !paid {
            let old_claim = old_method == PayoutMethod::Claim;
            let new_claim = new_method == PayoutMethod::Claim;
            if old_claim != new_claim {
                let key = DataKey::ClaimOutstanding(distribution_id);
                let total: i128 = e.storage().persistent().get(&key).unwrap_or(0);
                e.storage().persistent().set(
                    &key,
                    &(if new_claim { total + amount } else { (total - amount).max(0) }),
                );
            }
        }
    }

    fn _is_onchain_method(method: PayoutMethod) -> bool {
        method == PayoutMethod::Claim || method == PayoutMethod::Automatic
    }

    /// Store an investor's payout amount while maintaining the counters used
    /// by the O(1) Done check and the funding validation (H-02, H-03, L-05).
    fn _set_payout_amount(
        e: &Env,
        distribution_id: u64,
        investor: Address,
        method: PayoutMethod,
        amount: i128,
    ) {
        let old: i128 = e
            .storage()
            .persistent()
            .get(&DataKey::PayoutAmount(distribution_id, investor.clone()))
            .unwrap_or(0i128);
        if old == amount {
            return;
        }

        let payable_key = DataKey::PayableCount(distribution_id);
        let payable: u64 = e.storage().persistent().get(&payable_key).unwrap_or(0);
        if old <= 0 && amount > 0 {
            Self::_set_and_extend(e, &payable_key, &(payable + 1));
        } else if old > 0 && amount <= 0 {
            Self::_set_and_extend(e, &payable_key, &(payable.saturating_sub(1)));
        }

        let delta = amount - old;
        if Self::_is_onchain_method(method) {
            let key = DataKey::OnchainPayoutTotal(distribution_id);
            let total: i128 = e.storage().persistent().get(&key).unwrap_or(0);
            Self::_set_and_extend(e, &key, &(total + delta));
        }
        let paid: bool = e
            .storage()
            .persistent()
            .get(&DataKey::PaidOut(distribution_id, investor.clone()))
            .unwrap_or(false);
        if method == PayoutMethod::Claim && !paid {
            let key = DataKey::ClaimOutstanding(distribution_id);
            let total: i128 = e.storage().persistent().get(&key).unwrap_or(0);
            Self::_set_and_extend(e, &key, &((total + delta).max(0)));
        }

        Self::_set_and_extend(e, &DataKey::PayoutAmount(distribution_id, investor), &amount);
    }

    /// Mark an investor as paid: sets PaidOut, bumps the paid counter and
    /// unwinds the outstanding-claim accounting.
    ///
    /// PaidCount only counts investors whose PayoutAmount is above zero —
    /// PayableCount likewise counts only amounts above zero (FR-04). Marking a
    /// zero-amount investor resolves them but must not inflate the counter,
    /// otherwise the O(1) Done check can pass while investors are still unpaid.
    fn _mark_paid(e: &Env, distribution_id: u64, investor: &Address) {
        Self::_set_and_extend(e, &DataKey::PaidOut(distribution_id, investor.clone()), &true);
        let payout_amount: i128 = e
            .storage()
            .persistent()
            .get(&DataKey::PayoutAmount(distribution_id, investor.clone()))
            .unwrap_or(0i128);
        if payout_amount > 0 {
            let key = DataKey::PaidCount(distribution_id);
            let paid: u64 = e.storage().persistent().get(&key).unwrap_or(0);
            Self::_set_and_extend(e, &key, &(paid + 1));
        }

        let method: PayoutMethod = e
            .storage()
            .persistent()
            .get(&DataKey::PayoutPreference(distribution_id, investor.clone()))
            .unwrap_or(PayoutMethod::None);
        if method == PayoutMethod::Claim {
            let key = DataKey::ClaimOutstanding(distribution_id);
            let total: i128 = e.storage().persistent().get(&key).unwrap_or(0);
            Self::_set_and_extend(e, &key, &((total - payout_amount).max(0)));
        }
    }

    /// Read investor address at an index in the indexed list.
    fn _investor_at(e: &Env, distribution_id: u64, index: u64) -> Option<Address> {
        e.storage()
            .persistent()
            .get(&DataKey::InvestorAt(distribution_id, index))
    }

    /// FR-06: a distribution created before v2 has investors but no indexed
    /// list or counters — v2 reads the missing records as "nothing to do" and
    /// could close it unpaid. Every v2-registered distribution has InvestorAt
    /// at index 0 whenever investor_count > 0; reject anything else. Such
    /// distributions cannot be computed, paid or closed under v2.
    fn _reject_legacy_distribution(e: &Env, distribution_id: u64, distribution: &Distribution) {
        if distribution.investor_count > 0
            && Self::_investor_at(e, distribution_id, 0).is_none()
        {
            panic!("Pre-v2 distribution cannot continue under v2: create a new distribution");
        }
    }

    /// FR-02 helper: invalidate a prior finalize_snapshot attestation when the
    /// snapshot mutates. Used by every investor-write path.
    fn _clear_snapshot_finalized(e: &Env, distribution_id: u64) {
        if e.storage()
            .persistent()
            .has(&DataKey::SnapshotFinalized(distribution_id))
        {
            e.storage()
                .persistent()
                .remove(&DataKey::SnapshotFinalized(distribution_id));
        }
    }

    fn _set_investor_balances_internal(
        e: &Env,
        distribution_id: u64,
        investors: Vec<Address>,
        balances: Vec<i128>,
        methods: Vec<PayoutMethod>,
    ) {
        let mut distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        // FR-06: registering into a pre-v2 distribution would build a partial
        // index over its legacy records — refuse.
        Self::_reject_legacy_distribution(e, distribution_id, &distribution);

        let mut removals: u64 = 0;
        for i in 0..investors.len() {
            let investor = investors.get(i).unwrap();
            let balance = balances.get(i).unwrap();
            let method = methods.get(i).unwrap();
            if Self::_apply_investor(e, &mut distribution, distribution_id, investor, balance, method) {
                removals += 1;
            }
        }
        // FR-07: removal-heavy batches exceed the per-transaction write limit;
        // the transaction reverts entirely when the cap is passed.
        if removals > MAX_REMOVAL_BATCH {
            panic!("Too many removals in one batch (max 20)");
        }

        // FR-02: any change to the snapshot invalidates a previous
        // finalize_snapshot approval — the total must be re-attested.
        Self::_clear_snapshot_finalized(e, distribution_id);

        e.storage()
            .persistent()
            .set(&DataKey::Distribution(distribution_id), &distribution);
        Self::_extend_key(e, &DataKey::Distribution(distribution_id));

        InvestorBalancesSet {
            distribution_id,
            investor_count: distribution.investor_count,
            total_snapshot_balance: distribution.total_snapshot_balance,
        }
        .publish(e);
    }

    // ========== Investor Query Functions ==========

    pub fn get_investor_balance(e: &Env, distribution_id: u64, investor: Address) -> i128 {
        e.storage()
            .persistent()
            .get(&DataKey::SnapshotBalance(distribution_id, investor))
            .unwrap_or(0i128)
    }

    pub fn get_payout_preference(e: &Env, distribution_id: u64, investor: Address) -> PayoutMethod {
        e.storage()
            .persistent()
            .get(&DataKey::PayoutPreference(distribution_id, investor))
            .unwrap_or(PayoutMethod::None)
    }

    pub fn get_investor_count(e: &Env, distribution_id: u64) -> u64 {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));
        distribution.investor_count
    }

    pub fn is_investor(e: &Env, distribution_id: u64, investor: Address) -> bool {
        e.storage()
            .persistent()
            .get(&DataKey::IsInvestor(distribution_id, investor))
            .unwrap_or(false)
    }

    // ========== Phase 3: Distribution Funding ==========

    /// Fund distribution with payout tokens
    #[only_owner]
    pub fn fund_payout_token(
        e: &Env,
        funder: Address,
        distribution_id: u64,
        amount: i128,
        token: Address,
    ) {
        let mut distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        if amount <= 0 {
            panic!("Invalid amount");
        }
        // FR-06: funding a pre-v2 distribution locks the funds — it can never
        // proceed under v2.
        Self::_reject_legacy_distribution(e, distribution_id, &distribution);

        Self::_bump_ttl(e);

        // Validate token matches distribution's payout_token
        if token != distribution.payout_token {
            panic!("Token does not match distribution payout token");
        }

        // Transfer tokens from funder to contract
        funder.require_auth();
        let token_client = token::Client::new(e, &token);
        token_client.transfer(
            &funder,
            &MuxedAddress::from(&e.current_contract_address()),
            &amount,
        );

        // Update distribution funding
        distribution.payout_token_amount += amount;
        e.storage()
            .persistent()
            .set(&DataKey::Distribution(distribution_id), &distribution);
        Self::_extend_key(e, &DataKey::Distribution(distribution_id));

        // Update distribution-specific funds pool
        let current_funds: i128 = e
            .storage()
            .persistent()
            .get(&DataKey::DistributionFunds(distribution_id, token.clone()))
            .unwrap_or(0i128);
        Self::_set_and_extend(e, &DataKey::DistributionFunds(distribution_id, token), &(current_funds + amount));

        // Emit event
        PayoutTokenFunded {
            distribution_id,
            amount,
            payout_token_amount: distribution.payout_token_amount,
        }
        .publish(e);
    }

    /// Set total distribution amount (includes Bank method payouts)
    /// Must be set during Setup: the amount is fixed once computation or
    /// funding begins so the funded and computed totals cannot diverge (L-05).
    #[only_owner]
    pub fn set_total_distribution_amount(
        e: &Env,
        distribution_id: u64,
        amount: i128,
    ) {
        let mut distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        if distribution.state != DistributionState::Setup {
            panic!("Distribution not in Setup state");
        }
        Self::_reject_legacy_distribution(e, distribution_id, &distribution);

        if amount < 0 {
            panic!("Invalid amount");
        }

        Self::_bump_ttl(e);

        distribution.total_distribution_amount = amount;
        e.storage()
            .persistent()
            .set(&DataKey::Distribution(distribution_id), &distribution);
        Self::_extend_key(e, &DataKey::Distribution(distribution_id));

        // Emit event
        DistributionTotalAmountSet {
            distribution_id,
            amount,
        }
        .publish(e);
    }

    /// Get required funding amount (O(1) calculation for Claim + Automatic only)
    pub fn get_required_funding_amount(e: &Env, distribution_id: u64) -> i128 {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));
        
        // Return 0 if division would be invalid
        if distribution.total_snapshot_balance == 0 || distribution.total_distribution_amount == 0 {
            return 0;
        }
        
        // Calculate required funding: (claim_balance + automatic_balance) * total_distribution_amount / total_snapshot_balance.
        // I256 so high-decimal base tokens don't overflow i128 (L-10).
        let snapshot_shares = distribution.claim_balance + distribution.automatic_balance;
        I256::from_i128(e, snapshot_shares)
            .mul(&I256::from_i128(e, distribution.total_distribution_amount))
            .div(&I256::from_i128(e, distribution.total_snapshot_balance))
            .to_i128()
            .expect("Required funding overflow")
    }

    /// Get distribution funds for specific token
    pub fn get_distribution_funds(e: &Env, distribution_id: u64, token: Address) -> i128 {
        e.storage()
            .persistent()
            .get(&DataKey::DistributionFunds(distribution_id, token))
            .unwrap_or(0i128)
    }

    /// Get available funds in distribution-specific pool
    pub fn get_distribution_available_funds(e: &Env, distribution_id: u64) -> i128 {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));
        
        e.storage()
            .persistent()
            .get(&DataKey::DistributionFunds(distribution_id, distribution.payout_token))
            .unwrap_or(0i128)
    }

    // ========== Phase 4: Payout Calculations ==========

    /// Compute payout amounts for a batch of investors (Proportional mode).
    /// Processes up to `count` investors starting at the stored cursor; call
    /// repeatedly until is_amounts_finalized() returns true (H-03).
    ///
    /// Each investor's entitlement is their pro-rata share of the FULL
    /// total_distribution_amount — including Bank-method investors, whose
    /// share is recorded on-chain but paid off-chain (H-02). The funding check
    /// at the move to Payout only requires Claim + Automatic amounts.
    #[only_owner]
    pub fn compute_payout_amounts(
        e: &Env,
        distribution_id: u64,
        count: u64,
    ) {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        // Validate distribution is in Compute state
        if distribution.state != DistributionState::Compute {
            panic!("Distribution not in Compute state");
        }
        Self::_reject_legacy_distribution(e, distribution_id, &distribution);

        // Validate distribution mode
        if distribution.distribution_mode != DistributionMode::Proportional {
            panic!("Distribution not in Proportional mode");
        }

        if count == 0 || count > MAX_COMPUTE_BATCH {
            panic!("Invalid batch size");
        }

        if distribution.total_snapshot_balance == 0 {
            panic!("Total snapshot balance is zero");
        }

        if distribution.total_distribution_amount <= 0 {
            panic!("Total distribution amount not set");
        }

        Self::_bump_ttl(e);

        let cursor: u64 = e
            .storage()
            .persistent()
            .get(&DataKey::ComputeCursor(distribution_id))
            .unwrap_or(0);
        let end = (cursor + count).min(distribution.investor_count);
        let total = distribution.total_distribution_amount;
        let snapshot_total = distribution.total_snapshot_balance;

        for index in cursor..end {
            let investor = match Self::_investor_at(e, distribution_id, index) {
                Some(a) => a,
                None => continue,
            };

            // Get investor's snapshot balance
            let investor_balance: i128 = e
                .storage()
                .persistent()
                .get(&DataKey::SnapshotBalance(distribution_id, investor.clone()))
                .unwrap_or(0i128);

            if investor_balance <= 0 {
                continue;
            }

            let method: PayoutMethod = e
                .storage()
                .persistent()
                .get(&DataKey::PayoutPreference(distribution_id, investor.clone()))
                .unwrap_or(PayoutMethod::None);

            // Full entitlement: balance * total_distribution_amount /
            // total_snapshot_balance, computed in I256 so high-decimal base
            // tokens do not overflow i128 (L-10)
            let payout_amount = I256::from_i128(e, investor_balance)
                .mul(&I256::from_i128(e, total))
                .div(&I256::from_i128(e, snapshot_total))
                .to_i128()
                .expect("Payout amount overflow");

            Self::_set_payout_amount(e, distribution_id, investor, method, payout_amount);
        }

        Self::_set_and_extend(e, &DataKey::ComputeCursor(distribution_id), &end);

        if end >= distribution.investor_count {
            Self::_set_and_extend(e, &DataKey::AmountsFinalized(distribution_id), &true);
        }

        // Emit event with the cumulative on-chain (Claim + Automatic) total
        let onchain_total: i128 = e
            .storage()
            .persistent()
            .get(&DataKey::OnchainPayoutTotal(distribution_id))
            .unwrap_or(0i128);
        PayoutAmountsComputed {
            distribution_id,
            total_payout_amount: onchain_total,
        }
        .publish(e);
    }

    /// Whether all payout amounts have been computed (Proportional mode)
    pub fn is_amounts_finalized(e: &Env, distribution_id: u64) -> bool {
        e.storage()
            .persistent()
            .get(&DataKey::AmountsFinalized(distribution_id))
            .unwrap_or(false)
    }

    /// Get the next investor index the compute cursor will process
    pub fn get_compute_cursor(e: &Env, distribution_id: u64) -> u64 {
        e.storage()
            .persistent()
            .get(&DataKey::ComputeCursor(distribution_id))
            .unwrap_or(0)
    }

    /// Set manual payout amounts (Manual mode)
    #[only_owner]
    pub fn set_manual_payout_amounts(
        e: &Env,
        distribution_id: u64,
        investors: Vec<Address>,
        amounts: Vec<i128>,
    ) {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        // Validate distribution is in Setup state
        if distribution.state != DistributionState::Setup {
            panic!("Distribution not in Setup state");
        }

        // Validate distribution mode
        if distribution.distribution_mode != DistributionMode::Manual {
            panic!("Distribution not in Manual mode");
        }
        Self::_reject_legacy_distribution(e, distribution_id, &distribution);

        // Validate array lengths
        if investors.len() != amounts.len() {
            panic!("Investors and amounts length mismatch");
        }

        // Validate batch size
        if investors.is_empty() || investors.len() as u64 > MAX_MANUAL_BATCH {
            panic!("Invalid batch size");
        }

        Self::_bump_ttl(e);

        for i in 0..investors.len() {
            let investor = investors.get(i).unwrap();
            let amount = amounts.get(i).unwrap();

            if amount < 0 {
                panic!("Invalid amount");
            }

            // L-11: amounts may only be set for registered investors — an
            // amount on an unregistered address can never be paid and would
            // silently end up with the owner.
            let is_investor: bool = e
                .storage()
                .persistent()
                .get(&DataKey::IsInvestor(distribution_id, investor.clone()))
                .unwrap_or(false);
            if !is_investor {
                panic!("Address is not a registered investor");
            }

            let method: PayoutMethod = e
                .storage()
                .persistent()
                .get(&DataKey::PayoutPreference(distribution_id, investor.clone()))
                .unwrap_or(PayoutMethod::None);

            Self::_set_payout_amount(e, distribution_id, investor.clone(), method, amount);
        }

        // Emit event
        ManualPayoutAmountsSet {
            distribution_id,
            investor_count: investors.len(),
        }
        .publish(e);
    }

    /// Get payout amount for investor
    pub fn get_payout_amount(e: &Env, distribution_id: u64, investor: Address) -> i128 {
        e.storage()
            .persistent()
            .get(&DataKey::PayoutAmount(distribution_id, investor))
            .unwrap_or(0i128)
    }

    // ========== Phase 5: Payout Execution ==========

    /// Claim payout (Claim method - investor calls directly)
    #[when_not_paused]
    pub fn claim_payout(e: &Env, investor: Address, distribution_id: u64) {
        investor.require_auth();
        Self::_bump_ttl(e);

        let mut distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        // Validate distribution is in Payout state
        if distribution.state != DistributionState::Payout {
            panic!("Distribution not in Payout state");
        }
        Self::_reject_legacy_distribution(e, distribution_id, &distribution);

        // Check whitelist if required
        let require_whitelist: bool = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, REQUIRE_WHITELIST_KEY.as_bytes()))
            .unwrap();
        e.storage()
            .persistent()
            .extend_ttl(&Bytes::from_slice(e, REQUIRE_WHITELIST_KEY.as_bytes()), TARGET_TTL, TARGET_TTL);
        if require_whitelist {
            let whitelisted: bool = e
                .storage()
                .persistent()
                .get(&DataKey::Whitelist(investor.clone()))
                .unwrap_or(false);
            if !whitelisted {
                panic!("Not whitelisted");
            }
        }

        // Check investor has Claim preference
        let preference: PayoutMethod = e
            .storage()
            .persistent()
            .get(&DataKey::PayoutPreference(distribution_id, investor.clone()))
            .unwrap_or(PayoutMethod::None);
        if preference != PayoutMethod::Claim {
            panic!("Investor does not have Claim preference");
        }

        // Check if already paid
        let already_paid: bool = e
            .storage()
            .persistent()
            .get(&DataKey::PaidOut(distribution_id, investor.clone()))
            .unwrap_or(false);
        if already_paid {
            panic!("Already paid out");
        }

        // Get payout amount
        let payout_amount: i128 = e
            .storage()
            .persistent()
            .get(&DataKey::PayoutAmount(distribution_id, investor.clone()))
            .unwrap_or(0i128);
        if payout_amount <= 0 {
            panic!("No payout amount");
        }

        // Check sufficient funds in distribution-specific pool
        let available_funds: i128 = e
            .storage()
            .persistent()
            .get(&DataKey::DistributionFunds(distribution_id, distribution.payout_token.clone()))
            .unwrap_or(0i128);
        if available_funds < payout_amount {
            panic!("Insufficient funds in distribution pool");
        }

        // Transfer tokens from distribution pool to investor
        let token_client = token::Client::new(e, &distribution.payout_token);
        token_client.transfer(
            &e.current_contract_address(),
            &MuxedAddress::from(&investor),
            &payout_amount,
        );

        // Decrement from distribution-specific funds pool
        Self::_set_and_extend(e, &DataKey::DistributionFunds(distribution_id, distribution.payout_token.clone()), &(available_funds - payout_amount));

        // Mark as paid out and update counters for the O(1) Done check
        Self::_mark_paid(e, distribution_id, &investor);

        // Update distribution claimed amount
        distribution.payout_token_claimed += payout_amount;
        e.storage()
            .persistent()
            .set(&DataKey::Distribution(distribution_id), &distribution);
        Self::_extend_key(e, &DataKey::Distribution(distribution_id));

        // Emit event
        PayoutClaimed {
            distribution_id,
            investor: investor.clone(),
            amount: payout_amount,
        }
        .publish(e);
    }

    /// Batch distribute automatic payouts (Automatic method)
    /// Skips — never reverts on — an individual investor whose transfer fails
    /// (frozen/no trustline), emitting a payout_failed event (M-02). A
    /// non-whitelisted investor is skipped too (payout_skipped, FR-08): their
    /// payout stays claimable if re-whitelisted; forfeiting it permanently is
    /// the separate owner call forfeit_payout.
    #[only_owner]
    pub fn batch_distribute_automatic(
        e: &Env,
        distribution_id: u64,
        investors: Vec<Address>,
    ) {
        let mut distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        // Validate distribution is in Payout state
        if distribution.state != DistributionState::Payout {
            panic!("Distribution not in Payout state");
        }
        Self::_reject_legacy_distribution(e, distribution_id, &distribution);

        // Validate batch size
        if investors.is_empty() || investors.len() as u64 > MAX_AUTOMATIC_BATCH {
            panic!("Invalid batch size");
        }

        Self::_bump_ttl(e);

        let require_whitelist: bool = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, REQUIRE_WHITELIST_KEY.as_bytes()))
            .unwrap_or(false);

        let token_client = token::Client::new(e, &distribution.payout_token);

        for i in 0..investors.len() {
            let investor = investors.get(i).unwrap();

            // Check investor has Automatic preference
            let preference: PayoutMethod = e
                .storage()
                .persistent()
                .get(&DataKey::PayoutPreference(distribution_id, investor.clone()))
                .unwrap_or(PayoutMethod::None);
            if preference != PayoutMethod::Automatic {
                continue; // Skip if not Automatic
            }

            // Check if already paid
            let already_paid: bool = e
                .storage()
                .persistent()
                .get(&DataKey::PaidOut(distribution_id, investor.clone()))
                .unwrap_or(false);
            if already_paid {
                continue; // Skip if already paid
            }

            // Get payout amount
            let payout_amount: i128 = e
                .storage()
                .persistent()
                .get(&DataKey::PayoutAmount(distribution_id, investor.clone()))
                .unwrap_or(0i128);
            if payout_amount <= 0 {
                continue; // Skip if no amount
            }

            // Whitelist check, matching claim_payout: a non-whitelisted
            // investor is skipped — NOT resolved — so their payout stays
            // claimable if they are re-whitelisted (FR-08: this also covers
            // investors who were never whitelisted). Permanently resolving a
            // payout without a transfer is the explicit owner action
            // forfeit_payout.
            if require_whitelist {
                let whitelisted: bool = e
                    .storage()
                    .persistent()
                    .get(&DataKey::Whitelist(investor.clone()))
                    .unwrap_or(false);
                if !whitelisted {
                    PayoutSkipped {
                        distribution_id,
                        investor: investor.clone(),
                        amount: payout_amount,
                    }
                    .publish(e);
                    continue;
                }
            }

            // Check sufficient funds in distribution-specific pool
            let available_funds: i128 = e
                .storage()
                .persistent()
                .get(&DataKey::DistributionFunds(distribution_id, distribution.payout_token.clone()))
                .unwrap_or(0i128);
            if available_funds < payout_amount {
                continue; // Skip if insufficient funds
            }

            // Transfer tokens; a failing recipient (frozen, no trustline)
            // skips this investor instead of reverting the whole batch (M-02)
            let transfer_result = token_client.try_transfer(
                &e.current_contract_address(),
                &MuxedAddress::from(&investor),
                &payout_amount,
            );
            if transfer_result.is_err() {
                PayoutFailed {
                    distribution_id,
                    investor: investor.clone(),
                    amount: payout_amount,
                }
                .publish(e);
                continue;
            }

            // Decrement from distribution-specific funds pool
            Self::_set_and_extend(e, &DataKey::DistributionFunds(distribution_id, distribution.payout_token.clone()), &(available_funds - payout_amount));

            // Mark as paid out and update counters for the O(1) Done check
            Self::_mark_paid(e, distribution_id, &investor);

            // Update distribution claimed amount
            distribution.payout_token_claimed += payout_amount;

            // Emit event per investor
            PayoutMarkedAsPaid {
                distribution_id,
                investor: investor.clone(),
                amount: payout_amount,
            }
            .publish(e);
        }

        e.storage()
            .persistent()
            .set(&DataKey::Distribution(distribution_id), &distribution);
        Self::_extend_key(e, &DataKey::Distribution(distribution_id));
    }

    /// Batch mark payouts as paid (Bank method)
    #[only_owner]
    pub fn batch_mark_payout_as_paid(
        e: &Env,
        distribution_id: u64,
        investors: Vec<Address>,
    ) {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        // Validate distribution is in Payout state
        if distribution.state != DistributionState::Payout {
            panic!("Distribution not in Payout state");
        }
        Self::_reject_legacy_distribution(e, distribution_id, &distribution);

        // Validate batch size
        if investors.is_empty() || investors.len() as u64 > MAX_MARK_PAID_BATCH {
            panic!("Invalid batch size");
        }

        Self::_bump_ttl(e);

        for i in 0..investors.len() {
            let investor = investors.get(i).unwrap();

            // Check investor has Bank preference
            let preference: PayoutMethod = e
                .storage()
                .persistent()
                .get(&DataKey::PayoutPreference(distribution_id, investor.clone()))
                .unwrap_or(PayoutMethod::None);
            if preference != PayoutMethod::Bank {
                continue; // Skip if not Bank
            }

            // Check if already paid
            let already_paid: bool = e
                .storage()
                .persistent()
                .get(&DataKey::PaidOut(distribution_id, investor.clone()))
                .unwrap_or(false);
            if already_paid {
                continue; // Skip if already paid
            }

            // Mark as paid out (no on-chain transfer for Bank method) and
            // update the counter for the O(1) Done check
            Self::_mark_paid(e, distribution_id, &investor);

            // Emit the investor's recorded entitlement (I-01: was always 0)
            let payout_amount: i128 = e
                .storage()
                .persistent()
                .get(&DataKey::PayoutAmount(distribution_id, investor.clone()))
                .unwrap_or(0i128);
            PayoutMarkedAsPaid {
                distribution_id,
                investor: investor.clone(),
                amount: payout_amount,
            }
            .publish(e);
        }
    }

    /// Set the payout deadline for a distribution (owner only, M-02).
    /// After the deadline the owner may expire individual unpaid payouts so
    /// one unresponsive investor can no longer block the move to Done.
    #[only_owner]
    pub fn set_payout_deadline(e: &Env, distribution_id: u64, deadline: u64) {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        // FR-01 (follow-up): a deadline set during Compute can pass before
        // investors are able to claim — allow it only in the Payout state.
        if distribution.state != DistributionState::Payout {
            panic!("Deadline can only be set while Payout");
        }
        Self::_reject_legacy_distribution(e, distribution_id, &distribution);

        // FR-01: the deadline must leave at least the minimum claim period and
        // can only move later — a past or imminent deadline lets the owner
        // expire every unclaimed payout at once.
        if deadline < e.ledger().timestamp() + MIN_CLAIM_PERIOD_SECS {
            panic!("Deadline must leave the minimum claim period");
        }
        // FR-09: an upper bound — the setter is monotonic-later, so a deadline
        // accidentally set far ahead (e.g. entered in milliseconds) could
        // never be corrected.
        if deadline > e.ledger().timestamp() + MAX_DEADLINE_HORIZON_SECS {
            panic!("Deadline too far in the future");
        }
        if let Some(existing) = e
            .storage()
            .persistent()
            .get::<DataKey, u64>(&DataKey::PayoutDeadline(distribution_id))
        {
            if deadline <= existing {
                panic!("Deadline can only be moved later");
            }
        }

        Self::_bump_ttl(e);
        Self::_set_and_extend(e, &DataKey::PayoutDeadline(distribution_id), &deadline);

        PayoutDeadlineSet {
            distribution_id,
            deadline,
        }
        .publish(e);
    }

    /// Expire an individual unpaid payout after the deadline (owner only,
    /// M-02). The investor is marked as resolved (can no longer claim), the
    /// amount stays in the pool and is recoverable via withdraw_unclaimed
    /// once the distribution reaches Done.
    #[only_owner]
    pub fn expire_payout(e: &Env, distribution_id: u64, investor: Address) {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        if distribution.state != DistributionState::Payout {
            panic!("Distribution not in Payout state");
        }
        Self::_reject_legacy_distribution(e, distribution_id, &distribution);

        let deadline: u64 = e
            .storage()
            .persistent()
            .get(&DataKey::PayoutDeadline(distribution_id))
            .unwrap_or_else(|| panic!("Payout deadline not set"));
        if e.ledger().timestamp() < deadline {
            panic!("Payout deadline has not passed");
        }

        let payout_amount: i128 = e
            .storage()
            .persistent()
            .get(&DataKey::PayoutAmount(distribution_id, investor.clone()))
            .unwrap_or(0i128);
        if payout_amount <= 0 {
            panic!("No payout amount");
        }
        let already_paid: bool = e
            .storage()
            .persistent()
            .get(&DataKey::PaidOut(distribution_id, investor.clone()))
            .unwrap_or(false);
        if already_paid {
            panic!("Already paid out");
        }

        Self::_bump_ttl(e);
        Self::_mark_paid(e, distribution_id, &investor);

        PayoutExpired {
            distribution_id,
            investor: investor.clone(),
            amount: payout_amount,
        }
        .publish(e);
    }

    /// Forfeit one named investor's payout (owner only, FR-08). Resolves the
    /// investor WITHOUT a transfer: the amount stays in the pool and is
    /// recoverable via withdraw_unclaimed once the distribution is Done, and
    /// the payout_forfeited event records the decision. Use this for an
    /// investor who must no longer be paid (e.g. removed from the whitelist);
    /// the automatic batch only *skips* non-whitelisted investors, so their
    /// payout remains restorable — forfeiture is irreversible.
    #[only_owner]
    pub fn forfeit_payout(e: &Env, distribution_id: u64, investor: Address) {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        if distribution.state != DistributionState::Payout {
            panic!("Distribution not in Payout state");
        }
        Self::_reject_legacy_distribution(e, distribution_id, &distribution);

        let already_paid: bool = e
            .storage()
            .persistent()
            .get(&DataKey::PaidOut(distribution_id, investor.clone()))
            .unwrap_or(false);
        if already_paid {
            panic!("Payout already resolved");
        }
        let payout_amount: i128 = e
            .storage()
            .persistent()
            .get(&DataKey::PayoutAmount(distribution_id, investor.clone()))
            .unwrap_or(0i128);
        if payout_amount <= 0 {
            panic!("Nothing to forfeit");
        }

        Self::_bump_ttl(e);
        Self::_mark_paid(e, distribution_id, &investor);

        PayoutForfeited {
            distribution_id,
            investor: investor.clone(),
            amount: payout_amount,
        }
        .publish(e);
    }

    /// Check if investor has been paid out
    pub fn has_been_paid(e: &Env, distribution_id: u64, investor: Address) -> bool {
        e.storage()
            .persistent()
            .get(&DataKey::PaidOut(distribution_id, investor))
            .unwrap_or(false)
    }

    // ========== Phase 6: View Functions & Testing ==========

    /// Extend the TTL of all persistent records of a distribution, paginated by
    /// investor index (L-06). Permissionless: prolonging data lifetime is safe.
    /// Investor records are only read inside the batch functions — extending
    /// them there would exceed the write limit — so this maintenance function
    /// covers them instead. Call repeatedly over the index range:
    /// extend_distribution_ttl(id, start, count).
    pub fn extend_distribution_ttl(e: &Env, distribution_id: u64, start: u64, count: u64) {
        if count == 0 || count > MAX_TTL_BATCH {
            panic!("Invalid batch size");
        }
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        e.storage().instance().extend_ttl(TARGET_TTL, TARGET_TTL);

        // Per-distribution keys (absent ones are skipped).
        for key in [
            DataKey::Distribution(distribution_id),
            DataKey::SnapshotFinalized(distribution_id),
            DataKey::AmountsFinalized(distribution_id),
            DataKey::ComputeCursor(distribution_id),
            DataKey::PayableCount(distribution_id),
            DataKey::PaidCount(distribution_id),
            DataKey::OnchainPayoutTotal(distribution_id),
            DataKey::ClaimOutstanding(distribution_id),
            DataKey::PayoutDeadline(distribution_id),
            DataKey::InvestorList(distribution_id),
            DataKey::DistributionFunds(distribution_id, distribution.payout_token.clone()),
        ] {
            Self::_extend_key(e, &key);
        }

        // Per-investor records in [start, start + count).
        let end = (start + count).min(distribution.investor_count);
        for index in start..end {
            let investor = match Self::_investor_at(e, distribution_id, index) {
                Some(a) => a,
                None => continue,
            };
            for key in [
                DataKey::InvestorAt(distribution_id, index),
                DataKey::InvestorIndex(distribution_id, investor.clone()),
                DataKey::IsInvestor(distribution_id, investor.clone()),
                DataKey::SnapshotBalance(distribution_id, investor.clone()),
                DataKey::PayoutPreference(distribution_id, investor.clone()),
                DataKey::PayoutAmount(distribution_id, investor.clone()),
                DataKey::PaidOut(distribution_id, investor.clone()),
                DataKey::Whitelist(investor),
            ] {
                Self::_extend_key(e, &key);
            }
        }
    }

    /// Get claimable amount for investor.
    /// Returns 0 unless the distribution is actually in Payout state (L-09).
    pub fn get_claimable_amount(e: &Env, distribution_id: u64, investor: Address) -> i128 {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));

        if distribution.state != DistributionState::Payout {
            return 0;
        }

        // Check if already paid
        let already_paid: bool = e
            .storage()
            .persistent()
            .get(&DataKey::PaidOut(distribution_id, investor.clone()))
            .unwrap_or(false);
        if already_paid {
            return 0;
        }

        // Check investor has Claim preference
        let preference: PayoutMethod = e
            .storage()
            .persistent()
            .get(&DataKey::PayoutPreference(distribution_id, investor.clone()))
            .unwrap_or(PayoutMethod::None);
        if preference != PayoutMethod::Claim {
            return 0;
        }

        // Get payout amount
        e.storage()
            .persistent()
            .get(&DataKey::PayoutAmount(distribution_id, investor.clone()))
            .unwrap_or(0i128)
    }

    /// Get total claimable amount for distribution (in payout token units).
    /// Returns the tracked sum of unpaid Claim-method payout amounts — the
    /// earlier formula mixed automatic payouts into the deduction (L-09).
    pub fn get_total_claimable(e: &Env, distribution_id: u64) -> i128 {
        e.storage()
            .persistent()
            .get(&DataKey::ClaimOutstanding(distribution_id))
            .unwrap_or(0i128)
    }

    /// Get distribution summary for frontend
    pub fn get_distribution_summary(e: &Env, distribution_id: u64) -> (u64, u64, Address, i128, i128, u64, DistributionState) {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));
        
        (
            distribution.distribution_id,
            distribution.snapshot_ledger,
            distribution.payout_token,
            distribution.total_snapshot_balance,
            distribution.payout_token_amount,
            distribution.investor_count,
            distribution.state,
        )
    }

    /// Check if distribution is claimable
    pub fn is_distribution_claimable(e: &Env, distribution_id: u64) -> bool {
        let distribution: Distribution = e
            .storage()
            .persistent()
            .get(&DataKey::Distribution(distribution_id))
            .unwrap_or_else(|| panic!("Distribution not found"));
        distribution.state == DistributionState::Payout
    }

    /// Get payout method for investor
    pub fn get_investor_payout_method(e: &Env, distribution_id: u64, investor: Address) -> PayoutMethod {
        e.storage()
            .persistent()
            .get(&DataKey::PayoutPreference(distribution_id, investor))
            .unwrap_or(PayoutMethod::None)
    }

    // ========== Whitelist Functions ==========

    /// Add address to whitelist (owner only)
    #[only_owner]
    pub fn add_to_whitelist(e: &Env, account: Address) {
        Self::_bump_ttl(e);
        Self::_set_and_extend(e, &DataKey::Whitelist(account.clone()), &true);

        // Emit event
        WhitelistUpdated {
            account: account.clone(),
            data: WhitelistUpdatedEvent {
                account: account.clone(),
                enabled: true,
            },
        }
        .publish(e);
    }

    /// Remove address from whitelist (owner only)
    #[only_owner]
    pub fn remove_from_whitelist(e: &Env, account: Address) {
        Self::_bump_ttl(e);
        e.storage()
            .persistent()
            .remove(&DataKey::Whitelist(account.clone()));

        // Emit event
        WhitelistUpdated {
            account: account.clone(),
            data: WhitelistUpdatedEvent {
                account: account.clone(),
                enabled: false,
            },
        }
        .publish(e);
    }

    /// Update whitelist requirement (owner only)
    #[only_owner]
    pub fn update_whitelist_requirement(e: &Env, required: bool) {
        Self::_bump_ttl(e);
        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, REQUIRE_WHITELIST_KEY.as_bytes()), &required);

        // Emit event
        WhitelistRequirementUpdated {
            data: WhitelistRequirementUpdatedEvent { required },
        }
        .publish(e);
    }

    // ========== View Functions ==========

    pub fn base_token(e: &Env) -> Address {
        e.storage()
            .persistent()
            .get(&Bytes::from_slice(e, BASE_TOKEN_KEY.as_bytes()))
            .unwrap()
    }

    pub fn next_distribution_id(e: &Env) -> u64 {
        e.storage()
            .persistent()
            .get(&Bytes::from_slice(e, NEXT_DISTRIBUTION_ID_KEY.as_bytes()))
            .unwrap_or(1u64)
    }

    pub fn is_whitelisted(e: &Env, account: Address) -> bool {
        e.storage()
            .persistent()
            .get(&DataKey::Whitelist(account))
            .unwrap_or(false)
    }

    pub fn require_whitelist(e: &Env) -> bool {
        e.storage()
            .persistent()
            .get(&Bytes::from_slice(e, REQUIRE_WHITELIST_KEY.as_bytes()))
            .unwrap_or(false)
    }

    /// Get contract version for upgrade tracking
    /// Returns the greater of the stored version and this build's version so
    /// upgraded contracts report the running code's version.
    pub fn version(e: &Env) -> u32 {
        let stored: u32 = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, CONTRACT_VERSION_KEY.as_bytes()))
            .unwrap_or(0);
        stored.max(CONTRACT_VERSION)
    }

    /// Extend the contract instance (and WASM code) TTL plus the bounded
    /// configuration keys. Called from every state-changing entry point so
    /// normal operation keeps the contract and its config alive (L-06).
    fn _bump_ttl(e: &Env) {
        e.storage().instance().extend_ttl(TARGET_TTL, TARGET_TTL);
        for key in [
            BASE_TOKEN_KEY,
            REQUIRE_WHITELIST_KEY,
            NEXT_DISTRIBUTION_ID_KEY,
            CONTRACT_VERSION_KEY,
        ] {
            Self::_extend_str(e, key);
        }
    }

    /// Extend a persistent Bytes-keyed entry if it exists.
    fn _extend_str(e: &Env, key: &str) {
        let k = Bytes::from_slice(e, key.as_bytes());
        if e.storage().persistent().has(&k) {
            e.storage().persistent().extend_ttl(&k, TARGET_TTL, TARGET_TTL);
        }
    }

    /// Extend a persistent DataKey entry if it exists. Callers use this on
    /// keys they already write in the same transaction — extending adds no
    /// extra footprint entry — or in the paginated maintenance function for
    /// records that are otherwise read-only.
    fn _extend_key(e: &Env, key: &DataKey) {
        if e.storage().persistent().has(key) {
            e.storage().persistent().extend_ttl(key, TARGET_TTL, TARGET_TTL);
        }
    }

    /// Write a persistent entry and extend its TTL in the same transaction —
    /// written records stay alive while in use (L-06).
    fn _set_and_extend(e: &Env, key: &DataKey, val: &impl soroban_sdk::IntoVal<Env, soroban_sdk::Val>) {
        e.storage().persistent().set(key, val);
        e.storage().persistent().extend_ttl(key, TARGET_TTL, TARGET_TTL);
    }
}

//
// ─── Pausable Implementation ─────────────────────────────────────────────────
//
#[contractimpl(contracttrait)]
impl Pausable for PayoutContract {
    #[only_owner]
    fn pause(e: &Env, _caller: Address) {
        Self::_bump_ttl(e);
        pausable::pause(e);
    }

    #[only_owner]
    fn unpause(e: &Env, _caller: Address) {
        Self::_bump_ttl(e);
        pausable::unpause(e);
    }
}

//
// ─── Ownable Implementation ──────────────────────────────────────────────────
//
#[contractimpl(contracttrait)]
impl Ownable for PayoutContract {
    /// Renouncing ownership is disabled: with every admin function owner-gated,
    /// a renounce would freeze admin operations (including unpause/upgrade)
    /// permanently.
    fn renounce_ownership(_e: &Env) {
        panic!("Renouncing ownership is disabled");
    }
}

//
// ─── Upgradeable Implementation ──────────────────────────────────────────────
//
#[contractimpl]
impl Upgradeable for PayoutContract {
    #[only_owner]
    fn upgrade(e: &Env, new_wasm_hash: BytesN<32>, _operator: Address) {
        upgradeable::upgrade(e, &new_wasm_hash);
    }
}

#[cfg(test)]
mod test;

#[cfg(test)]
mod fixreview;