#![no_std]

#[cfg(test)]
extern crate std;

use soroban_sdk::{contract, contractevent, contractimpl, contracttype, token, Address, Bytes, BytesN, Env, I256, IntoVal, MuxedAddress, String, Symbol, Val};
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
const TOKEN_CONTRACT_KEY: &str = "token_contract";
const TREASURY_KEY: &str = "treasury";
const SALE_START_KEY: &str = "sale_start";
const SALE_END_KEY: &str = "sale_end";
const PRICE_NUM_KEY: &str = "price_num";
const PRICE_DEN_KEY: &str = "price_den";
const GLOBAL_CAP_KEY: &str = "global_cap";
const TOTAL_SOLD_KEY: &str = "total_sold";
const MIN_TOKENS_KEY: &str = "min_tokens";
const WHITELIST_REQUIRED_KEY: &str = "whitelist_required";
const CONTRACT_VERSION_KEY: &str = "contract_version";

// Contract version - increment on upgrades
const CONTRACT_VERSION: u32 = 3;

#[derive(Clone)]
#[contracttype]
pub enum DataKey {
    SupportedAsset(Address),
    Whitelist(Address),
    UserAllocation(Address),
    UserCap(Address),
    AssetRate(Address),
    AssetRateSource(Address),
    OracleAddress(Address),
    OracleAssetCode(Address),
}

#[derive(Clone)]
#[contracttype]
pub struct SaleConfig {
    pub start_time: u64,
    pub end_time: u64,
    pub price_numerator: i128,
    pub price_denominator: i128,
    pub global_cap: i128,
    pub min_tokens_received: i128,
}

#[derive(Clone)]
#[contracttype]
pub struct AssetRate {
    pub rate_numerator: i128,
    pub rate_denominator: i128,
    pub decimals: u32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[contracttype]
pub enum RateSource {
    Manual = 0,      // Use manually set rate (default)
    Oracle = 1,      // Use SEP-40 oracle
}

// SEP-40 Asset enum
#[derive(Clone, Debug, PartialEq)]
#[contracttype]
pub enum Asset {
    Stellar(Address),
    Other(Symbol),
}

// Simple SEP-40 oracle price data structure
#[derive(Clone, Debug)]
#[contracttype]
pub struct PriceData {
    pub price: i128,
    pub timestamp: u64,
}

// Event types
#[contractevent(topics = ["sale_opened"], data_format = "single-value")]
#[derive(Clone)]
pub struct SaleOpenedEvent {
    pub config: SaleConfig,
}

#[contractevent(topics = ["asset_supported"], data_format = "single-value")]
#[derive(Clone)]
pub struct AssetSupportedEvent {
    #[topic]
    pub asset_contract: Address,
    pub enabled: bool,
}

#[contractevent(topics = ["asset_rate_set"], data_format = "single-value")]
#[derive(Clone)]
pub struct AssetRateSetEvent {
    #[topic]
    pub asset_contract: Address,
    pub rate: AssetRate,
}

#[contractevent(topics = ["asset_rate_removed"], data_format = "single-value")]
#[derive(Clone)]
pub struct AssetRateRemovedEvent {
    #[topic]
    pub asset_contract: Address,
    pub removed: bool,
}

#[contractevent(topics = ["asset_oracle_configured"], data_format = "vec")]
#[derive(Clone)]
pub struct AssetOracleConfiguredEvent {
    #[topic]
    pub asset_contract: Address,
    pub oracle_address: Address,
    pub asset: Asset,
}

#[contractevent(topics = ["asset_manual_mode"], data_format = "single-value")]
#[derive(Clone)]
pub struct AssetManualModeEvent {
    #[topic]
    pub asset_contract: Address,
    pub enabled: bool,
}

#[contractevent(topics = ["whitelist_updated"], data_format = "single-value")]
#[derive(Clone)]
pub struct WhitelistUpdatedEvent {
    #[topic]
    pub buyer: Address,
    pub whitelisted: bool,
}

#[contractevent(topics = ["whitelist_required_updated"], data_format = "single-value")]
#[derive(Clone)]
pub struct WhitelistRequirementUpdatedEvent {
    pub required: bool,
}

#[contractevent(topics = ["treasury_updated"], data_format = "single-value")]
#[derive(Clone)]
pub struct TreasuryUpdatedEvent {
    pub treasury: Address,
}

#[contractevent(topics = ["emergency_sale_reset"], data_format = "vec")]
#[derive(Clone)]
pub struct EmergencySaleResetEvent {
    pub reset: bool,
    pub reason: String,
}

#[contractevent(topics = ["user_cap_updated"], data_format = "single-value")]
#[derive(Clone)]
pub struct UserCapUpdated {
    #[topic]
    pub buyer: Address,
    pub cap: i128,
}

#[contractevent(topics = ["tokens_purchased"], data_format = "vec")]
#[derive(Clone)]
pub struct TokensPurchasedEvent {
    #[topic]
    pub buyer: Address,
    #[topic]
    pub asset_contract: Address,
    pub amount: i128,
    pub tokens: i128,
}

// Simple SEP-40 oracle client
pub struct OracleClient<'a> {
    env: &'a Env,
    contract_id: &'a Address,
}

impl<'a> OracleClient<'a> {
    pub fn new(env: &'a Env, contract_id: &'a Address) -> Self {
        Self { env, contract_id }
    }

    pub fn lastprice(&self, asset: &Asset) -> Option<PriceData> {
        // Call SEP-40 lastprice function for spot pricing
        let res: Option<PriceData> = self.env.invoke_contract::<Option<PriceData>>(
            self.contract_id,
            &Symbol::new(self.env, "lastprice"),
            (asset.clone(),).into_val(self.env),
        );
        res
    }

    pub fn decimals(&self) -> u32 {
        // Call SEP-40 decimals function to get price precision
        let res: u32 = self.env.invoke_contract::<u32>(
            self.contract_id,
            &Symbol::new(self.env, "decimals"),
            ().into_val(self.env),
        );
        res
    }
}

#[contract]
pub struct CrowdsaleContract;

#[contractimpl]
impl CrowdsaleContract {
    /// Initialize the crowdsale contract with owner, token contract, treasury, and whitelist settings
    pub fn __constructor(
        e: &Env,
        owner: Address,
        token_contract: Address,
        treasury: Address,
        whitelist_required: Option<bool>,
    ) {
        // Validate inputs (L-12): the token contract must actually be a token
        // and the treasury must not be this contract itself.
        if treasury == e.current_contract_address() {
            panic!("Treasury cannot be the contract itself");
        }
        token::Client::new(e, &token_contract).decimals();

        Self::_bump_ttl(e);

        // Set ownership
        ownable::set_owner(e, &owner);
        
        // Store token contract and treasury addresses
        e.storage()
            .persistent()
            .set(
                &Bytes::from_slice(e, TOKEN_CONTRACT_KEY.as_bytes()),
                &token_contract,
            );
        
        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, TREASURY_KEY.as_bytes()), &treasury);
        
        // Initialize total sold to 0
        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, TOTAL_SOLD_KEY.as_bytes()), &0i128);
        
        // Whitelist requirement (configurable at deployment, defaults to false)
        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, WHITELIST_REQUIRED_KEY.as_bytes()), &whitelist_required.unwrap_or(false));

        // Set contract version for upgrade tracking
        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, CONTRACT_VERSION_KEY.as_bytes()), &CONTRACT_VERSION);
    }

    /// Configure sale parameters (owner only)
    #[only_owner]
    #[when_not_paused]
    pub fn open_sale(
        e: &Env,
        start_time: u64,
        end_time: u64,
        price_numerator: i128,
        price_denominator: i128,
        global_cap: i128,
        min_tokens_received: i128,
    ) {
        Self::_bump_ttl(e);
        // Prevent mid-sale rewrites: check if tokens have already been sold
        let total_sold: i128 = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, TOTAL_SOLD_KEY.as_bytes()))
            .unwrap_or(0i128);
        if total_sold > 0 {
            panic!("Cannot reopen sale: tokens have already been sold");
        }

        if end_time <= start_time {
            panic!("Invalid time range");
        }

        if price_numerator <= 0 || price_denominator <= 0 {
            panic!("Invalid price");
        }

        if global_cap <= 0 {
            panic!("Invalid cap");
        }

        if min_tokens_received < 0 {
            panic!("Invalid min_tokens_received: cannot be negative");
        }
        
        // Store sale configuration
        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, SALE_START_KEY.as_bytes()), &start_time);
        Self::_extend_str(e, SALE_START_KEY);

        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, SALE_END_KEY.as_bytes()), &end_time);
        Self::_extend_str(e, SALE_END_KEY);

        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, PRICE_NUM_KEY.as_bytes()), &price_numerator);
        Self::_extend_str(e, PRICE_NUM_KEY);

        e.storage()
            .persistent()
            .set(
                &Bytes::from_slice(e, PRICE_DEN_KEY.as_bytes()),
                &price_denominator,
            );
        Self::_extend_str(e, PRICE_DEN_KEY);

        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, GLOBAL_CAP_KEY.as_bytes()), &global_cap);
        Self::_extend_str(e, GLOBAL_CAP_KEY);

        e.storage()
            .persistent()
            .set(
                &Bytes::from_slice(e, MIN_TOKENS_KEY.as_bytes()),
                &min_tokens_received,
            );
        Self::_extend_str(e, MIN_TOKENS_KEY);

        SaleOpenedEvent {
            config: SaleConfig {
                start_time,
                end_time,
                price_numerator,
                price_denominator,
                global_cap,
                min_tokens_received,
            },
        }
        .publish(e);
    }

    /// Add or remove supported stablecoin asset (owner only)
    #[only_owner]
    pub fn support_asset(e: &Env, asset_contract: Address, enabled: bool) {
        Self::_bump_ttl(e);
        Self::_set_dk(e, &DataKey::SupportedAsset(asset_contract.clone()), &enabled);

        AssetSupportedEvent {
            asset_contract: asset_contract.clone(),
            enabled,
        }
        .publish(e);
    }

    /// Set or update rate for a specific asset (owner only)
    #[only_owner]
    pub fn set_asset_rate(
        e: &Env,
        asset_contract: Address,
        rate_numerator: i128,
        rate_denominator: i128,
        decimals: u32,
    ) {
        Self::_bump_ttl(e);
        if rate_numerator <= 0 || rate_denominator <= 0 {
            panic!("Invalid rate");
        }

        // L-15: the decimals argument must match the payment token's real
        // decimals, so a misconfigured rate is rejected here instead of
        // mispricing every purchase by a power of ten.
        let actual_decimals = token::Client::new(e, &asset_contract).decimals();
        if decimals != actual_decimals {
            panic!("Decimals mismatch with payment token");
        }

        let rate = AssetRate {
            rate_numerator,
            rate_denominator,
            decimals,
        };

        Self::_set_dk(e, &DataKey::AssetRate(asset_contract.clone()), &rate);

        AssetRateSetEvent {
            asset_contract: asset_contract.clone(),
            rate,
        }
        .publish(e);
    }

    /// Remove rate for a specific asset (owner only)
    #[only_owner]
    pub fn remove_asset_rate(e: &Env, asset_contract: Address) {
        Self::_bump_ttl(e);
        e.storage()
            .persistent()
            .remove(&DataKey::AssetRate(asset_contract.clone()));

        AssetRateRemovedEvent {
            asset_contract: asset_contract.clone(),
            removed: true,
        }
        .publish(e);
    }

    /// Configure SEP-40 oracle for a specific asset (owner only)
    #[only_owner]
    pub fn set_asset_oracle(
        e: &Env,
        asset_contract: Address,
        oracle_address: Address,
        asset: Asset,
    ) {
        // L-12: the payment asset must be a token contract
        token::Client::new(e, &asset_contract).decimals();

        Self::_bump_ttl(e);
        // Store oracle configuration
        Self::_set_dk(e, &DataKey::AssetRateSource(asset_contract.clone()), &RateSource::Oracle);
        Self::_set_dk(e, &DataKey::OracleAddress(asset_contract.clone()), &oracle_address);
        Self::_set_dk(e, &DataKey::OracleAssetCode(asset_contract.clone()), &asset);

        AssetOracleConfiguredEvent {
            asset_contract: asset_contract.clone(),
            oracle_address,
            asset,
        }
        .publish(e);
    }

    /// Revert an asset to manual rate mode (owner only)
    #[only_owner]
    pub fn set_asset_manual(e: &Env, asset_contract: Address) {
        Self::_bump_ttl(e);
        Self::_set_dk(e, &DataKey::AssetRateSource(asset_contract.clone()), &RateSource::Manual);

        AssetManualModeEvent {
            asset_contract: asset_contract.clone(),
            enabled: true,
        }
        .publish(e);
    }

    /// Set whitelist status for buyer (owner only)
    #[only_owner]
    pub fn set_whitelist(e: &Env, buyer: Address, whitelisted: bool) {
        Self::_bump_ttl(e);
        if whitelisted {
            Self::_set_dk(e, &DataKey::Whitelist(buyer.clone()), &true);
        } else {
            e.storage()
                .persistent()
                .remove(&DataKey::Whitelist(buyer.clone()));
        }

        WhitelistUpdatedEvent {
            buyer: buyer.clone(),
            whitelisted,
        }
        .publish(e);
    }

    /// Set whitelist requirement flag (owner only)
    #[only_owner]
    pub fn set_whitelist_required(e: &Env, required: bool) {
        Self::_bump_ttl(e);
        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, WHITELIST_REQUIRED_KEY.as_bytes()), &required);
        Self::_extend_str(e, WHITELIST_REQUIRED_KEY);

        WhitelistRequirementUpdatedEvent { required }.publish(e);
    }

    /// Set per-user contribution cap (owner only)
    #[only_owner]
    pub fn set_user_cap(e: &Env, buyer: Address, cap: i128) {
        if cap < 0 {
            panic!("Invalid cap: cannot be negative");
        }
        Self::_bump_ttl(e);
        Self::_set_dk(e, &DataKey::UserCap(buyer.clone()), &cap);

        UserCapUpdated {
            buyer: buyer.clone(),
            cap,
        }
        .publish(e);
    }

    /// Update treasury address (owner only)
    #[only_owner]
    pub fn update_treasury(e: &Env, new_treasury: Address) {
        if new_treasury == e.current_contract_address() {
            panic!("Treasury cannot be the contract itself");
        }
        Self::_bump_ttl(e);
        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, TREASURY_KEY.as_bytes()), &new_treasury);
        Self::_extend_str(e, TREASURY_KEY);

        TreasuryUpdatedEvent {
            treasury: new_treasury,
        }
        .publish(e);
    }

    /// Emergency reset sale state (owner only, for recovery from bad state transitions)
    /// WARNING: resetting TOTAL_SOLD to 0 lets the sale mint beyond the global
    /// cap — the tokens already sold stay minted. Restricted to while the
    /// contract is paused and requires a reason for the audit trail.
    #[only_owner]
    pub fn emergency_reset_sale(e: &Env, reason: String) {
        if !pausable::paused(e) {
            panic!("Contract must be paused for emergency reset");
        }
        Self::_bump_ttl(e);
        // Reset TOTAL_SOLD to 0
        e.storage()
            .persistent()
            .set(&Bytes::from_slice(e, TOTAL_SOLD_KEY.as_bytes()), &0i128);
        Self::_extend_str(e, TOTAL_SOLD_KEY);

        // Emit event for audit trail
        EmergencySaleResetEvent { reset: true, reason }.publish(e);
    }

    /// Main buy function - purchase tokens with supported stablecoin.
    /// min_tokens_out gives the buyer per-trade slippage protection against
    /// rate/oracle changes between quote and execution.
    #[when_not_paused]
    pub fn buy(e: &Env, buyer: Address, asset_contract: Address, amount: i128, min_tokens_out: i128) {
        buyer.require_auth();
        Self::_bump_ttl(e);
        
        // Check sale timing
        let current_time = e.ledger().timestamp();
        let start_time: u64 = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, SALE_START_KEY.as_bytes()))
            .unwrap_or_else(|| panic!("Sale not configured"));
        
        let end_time: u64 = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, SALE_END_KEY.as_bytes()))
            .unwrap();
        
        if current_time < start_time {
            panic!("sale has not started");
        }
        
        if current_time >= end_time {
            panic!("sale has ended");
        }

        // Check asset is supported
        let asset_enabled: bool = e
            .storage()
            .persistent()
            .get(&DataKey::SupportedAsset(asset_contract.clone()))
            .unwrap_or(false);

        if !asset_enabled {
            panic!("Asset not supported");
        }
        Self::_extend_dk(e, &DataKey::SupportedAsset(asset_contract.clone()));

        // Check whitelist (only if required)
        let whitelist_required: bool = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, WHITELIST_REQUIRED_KEY.as_bytes()))
            .unwrap_or(false);

        if whitelist_required {
            let whitelisted: bool = e
                .storage()
                .persistent()
                .get(&DataKey::Whitelist(buyer.clone()))
                .unwrap_or(false);

            if !whitelisted {
                panic!("not whitelisted");
            }
            Self::_extend_dk(e, &DataKey::Whitelist(buyer.clone()));
        }
        
        // Calculate tokens based on rate source (shared logic with calculate_tokens)
        let tokens = match Self::_compute_tokens(e, &asset_contract, amount) {
            Ok(t) => t,
            Err(m) => panic!("{}", m),
        };

        if tokens <= 0 {
            panic!("Invalid token amount");
        }

        // Buyer-side slippage protection (L-14)
        if tokens < min_tokens_out {
            panic!("Below buyer minimum tokens");
        }

        // Check minimum tokens received
        let min_tokens: i128 = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, MIN_TOKENS_KEY.as_bytes()))
            .unwrap_or(0i128);

        if tokens < min_tokens {
            panic!("Below minimum tokens");
        }

        // Check user cap
        Self::_extend_dk(e, &DataKey::UserCap(buyer.clone()));
        let user_cap: i128 = e
            .storage()
            .persistent()
            .get(&DataKey::UserCap(buyer.clone()))
            .unwrap_or(i128::MAX);
        
        let user_allocation: i128 = e
            .storage()
            .persistent()
            .get(&DataKey::UserAllocation(buyer.clone()))
            .unwrap_or(0i128);
        
        if user_allocation + tokens > user_cap {
            panic!("Exceeds user cap");
        }
        
        // Check global cap
        let global_cap: i128 = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, GLOBAL_CAP_KEY.as_bytes()))
            .unwrap();
        
        let total_sold: i128 = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, TOTAL_SOLD_KEY.as_bytes()))
            .unwrap_or(0i128);
        
        if total_sold + tokens > global_cap {
            panic!("Exceeds global cap");
        }
        
        // Transfer stablecoin from buyer to treasury
        let treasury: Address = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, TREASURY_KEY.as_bytes()))
            .unwrap();
        
        let stablecoin_client = token::Client::new(e, &asset_contract);
        stablecoin_client.transfer(&buyer, &MuxedAddress::from(&treasury), &amount);

        // Mint tokens to buyer (requires this contract to have minter role)
        let token_contract: Address = e
            .storage()
            .persistent()
            .get(&Bytes::from_slice(e, TOKEN_CONTRACT_KEY.as_bytes()))
            .unwrap();

        let crowdsale_contract = e.current_contract_address();
        e.invoke_contract::<()>(
            &token_contract,
            &Symbol::new(e, "mint"),
            (crowdsale_contract, buyer.clone(), tokens).into_val(e),
        );
        
        // Update state
        Self::_set_dk(
            e,
            &DataKey::UserAllocation(buyer.clone()),
            &(user_allocation + tokens),
        );

        e.storage()
            .persistent()
            .set(
                &Bytes::from_slice(e, TOTAL_SOLD_KEY.as_bytes()),
                &(total_sold + tokens),
            );
        Self::_extend_str(e, TOTAL_SOLD_KEY);

        TokensPurchasedEvent {
            buyer: buyer.clone(),
            asset_contract: asset_contract.clone(),
            amount,
            tokens,
        }
        .publish(e);
    }

    /// Shared token pricing for buy() and calculate_tokens().
    /// payment_amount is in the payment asset's base units and is normalized
    /// to the sale token's decimals before any rate is applied, so every
    /// configured rate means "tokens per whole payment unit" (H-01, L-15).
    /// Arithmetic runs through I256 to avoid overflow (L-10).
    /// Returns Err(msg) for every configuration/oracle failure so callers can
    /// choose between panicking (buy) and returning 0 (quote view).
    fn _compute_tokens(
        e: &Env,
        asset_contract: &Address,
        payment_amount: i128,
    ) -> Result<i128, &'static str> {
        // Normalize the payment amount to the sale token's decimals
        let token_contract: Address = e.storage().persistent()
            .get(&Bytes::from_slice(e, TOKEN_CONTRACT_KEY.as_bytes()))
            .ok_or("Token contract not set")?;
        let sale_decimals = token::Client::new(e, &token_contract).decimals();
        let payment_decimals = token::Client::new(e, asset_contract).decimals();
        if payment_decimals > 38 || sale_decimals > 38 {
            return Err("Token decimals too large");
        }
        let amount_i256 = I256::from_i128(e, payment_amount);
        let normalized = if payment_decimals <= sale_decimals {
            amount_i256.mul(&I256::from_i128(e, 10i128.pow(sale_decimals - payment_decimals)))
        } else {
            amount_i256.div(&I256::from_i128(e, 10i128.pow(payment_decimals - sale_decimals)))
        };

        let rate_source_key = DataKey::AssetRateSource(asset_contract.clone());
        Self::_extend_dk(e, &rate_source_key);
        match e.storage().persistent().get::<DataKey, RateSource>(
            &rate_source_key
        ) {
            Some(RateSource::Oracle) => {
                Self::_extend_dk(e, &DataKey::OracleAddress(asset_contract.clone()));
                Self::_extend_dk(e, &DataKey::OracleAssetCode(asset_contract.clone()));
                Self::_extend_str(e, PRICE_NUM_KEY);
                Self::_extend_str(e, PRICE_DEN_KEY);
                // Fetch price from SEP-40 oracle
                let oracle_address = e.storage().persistent()
                    .get(&DataKey::OracleAddress(asset_contract.clone()))
                    .ok_or("Oracle address not configured")?;

                let asset = e.storage().persistent()
                    .get(&DataKey::OracleAssetCode(asset_contract.clone()))
                    .ok_or("Oracle asset not configured")?;

                // Create SEP-40 client and fetch price
                let oracle_client = OracleClient::new(e, &oracle_address);
                let price_data = oracle_client
                    .lastprice(&asset)
                    .ok_or("Oracle price not available")?;

                let oracle_price = price_data.price;

                // Staleness check: reject future timestamps and prices older
                // than 1 hour (3600 seconds)
                let current_time = e.ledger().timestamp();
                if price_data.timestamp > current_time {
                    return Err("Oracle price timestamp in the future");
                }
                if current_time - price_data.timestamp > 3600 {
                    return Err("Oracle price too stale");
                }

                // Zero price check before multiplication
                if oracle_price <= 0 {
                    return Err("Invalid oracle price: must be positive");
                }

                // Get oracle decimal precision
                let oracle_decimals = oracle_client.decimals();

                // Exponent guard: prevent overflow from large decimals
                if oracle_decimals >= 39 {
                    return Err("Oracle decimals too large");
                }

                // Fixed offering price (tokens per unit of the oracle's base
                // currency, in whole-unit terms after normalization)
                let price_num: i128 = e.storage().persistent()
                    .get(&Bytes::from_slice(e, PRICE_NUM_KEY.as_bytes()))
                    .ok_or("Sale price not configured")?;
                let price_den: i128 = e.storage().persistent()
                    .get(&Bytes::from_slice(e, PRICE_DEN_KEY.as_bytes()))
                    .ok_or("Sale price not configured")?;

                if price_num <= 0 || price_den <= 0 {
                    return Err("Sale price not configured");
                }

                // SEP-40 returns the price of the payment asset in the base
                // currency. Correct conversion (H-01):
                // tokens = amount * price * price_num / (10^decimals * price_den)
                let tokens = normalized
                    .mul(&I256::from_i128(e, oracle_price))
                    .mul(&I256::from_i128(e, price_num))
                    .div(&I256::from_i128(e, 10i128.pow(oracle_decimals)))
                    .div(&I256::from_i128(e, price_den));
                tokens.to_i128().ok_or("Token amount overflow")
            },
            Some(RateSource::Manual) | None => {
                // Every supported asset needs an explicit rate — there is no
                // global-price fallback, so a missing configuration fails
                // loudly instead of mispricing (L-15).
                Self::_extend_dk(e, &DataKey::AssetRate(asset_contract.clone()));
                let asset_rate = e.storage().persistent()
                    .get::<DataKey, AssetRate>(&DataKey::AssetRate(asset_contract.clone()))
                    .ok_or("Asset rate not configured")?;

                if asset_rate.rate_numerator <= 0 || asset_rate.rate_denominator <= 0 {
                    return Err("Invalid asset rate");
                }
                let tokens = normalized
                    .mul(&I256::from_i128(e, asset_rate.rate_numerator))
                    .div(&I256::from_i128(e, asset_rate.rate_denominator));
                tokens.to_i128().ok_or("Token amount overflow")
            }
        }
    }

    // ========== View Functions ==========

    pub fn get_sale_config(e: &Env) -> SaleConfig {
        SaleConfig {
            start_time: e
                .storage()
                .persistent()
                .get(&Bytes::from_slice(e, SALE_START_KEY.as_bytes()))
                .unwrap_or(0u64),
            end_time: e
                .storage()
                .persistent()
                .get(&Bytes::from_slice(e, SALE_END_KEY.as_bytes()))
                .unwrap_or(0u64),
            price_numerator: e
                .storage()
                .persistent()
                .get(&Bytes::from_slice(e, PRICE_NUM_KEY.as_bytes()))
                .unwrap_or(0i128),
            price_denominator: e
                .storage()
                .persistent()
                .get(&Bytes::from_slice(e, PRICE_DEN_KEY.as_bytes()))
                .unwrap_or(1i128),
            global_cap: e
                .storage()
                .persistent()
                .get(&Bytes::from_slice(e, GLOBAL_CAP_KEY.as_bytes()))
                .unwrap_or(0i128),
            min_tokens_received: e
                .storage()
                .persistent()
                .get(&Bytes::from_slice(e, MIN_TOKENS_KEY.as_bytes()))
                .unwrap_or(0i128),
        }
    }

    pub fn total_sold(e: &Env) -> i128 {
        e.storage()
            .persistent()
            .get(&Bytes::from_slice(e, TOTAL_SOLD_KEY.as_bytes()))
            .unwrap_or(0i128)
    }

    pub fn user_allocation(e: &Env, buyer: Address) -> i128 {
        e.storage()
            .persistent()
            .get(&DataKey::UserAllocation(buyer))
            .unwrap_or(0i128)
    }

    pub fn is_whitelisted(e: &Env, buyer: Address) -> bool {
        e.storage()
            .persistent()
            .get(&DataKey::Whitelist(buyer))
            .unwrap_or(false)
    }

    pub fn is_whitelist_required(e: &Env) -> bool {
        let required = e.storage()
            .persistent()
            .get(&Bytes::from_slice(e, WHITELIST_REQUIRED_KEY.as_bytes()))
            .unwrap();
        e.storage()
            .persistent()
            .extend_ttl(&Bytes::from_slice(e, WHITELIST_REQUIRED_KEY.as_bytes()), TARGET_TTL, TARGET_TTL);
        required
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

    /// Extend the contract instance (and WASM code) TTL plus this call's TTL.
    /// Called from every state-changing entry point so normal operation keeps
    /// the contract alive. Also extends the bounded config records so
    /// persistent data outlives ledger pruning (L-06).
    fn _bump_ttl(e: &Env) {
        e.storage().instance().extend_ttl(TARGET_TTL, TARGET_TTL);
        for key in [
            TOKEN_CONTRACT_KEY,
            TREASURY_KEY,
            SALE_START_KEY,
            SALE_END_KEY,
            PRICE_NUM_KEY,
            PRICE_DEN_KEY,
            GLOBAL_CAP_KEY,
            TOTAL_SOLD_KEY,
            MIN_TOKENS_KEY,
            WHITELIST_REQUIRED_KEY,
            CONTRACT_VERSION_KEY,
        ] {
            Self::_extend_str(e, key);
        }
    }

    /// Extend a persistent Bytes-keyed entry if it exists (L-06).
    fn _extend_str(e: &Env, key: &str) {
        let k = Bytes::from_slice(e, key.as_bytes());
        if e.storage().persistent().has(&k) {
            e.storage().persistent().extend_ttl(&k, TARGET_TTL, TARGET_TTL);
        }
    }

    /// Extend a persistent DataKey entry if it exists (L-06).
    fn _extend_dk(e: &Env, key: &DataKey) {
        if e.storage().persistent().has(key) {
            e.storage().persistent().extend_ttl(key, TARGET_TTL, TARGET_TTL);
        }
    }

    /// Write a persistent DataKey entry and renew its TTL (L-06).
    fn _set_dk<V: IntoVal<Env, Val>>(e: &Env, key: &DataKey, value: &V) {
        e.storage().persistent().set(key, value);
        Self::_extend_dk(e, key);
    }

    pub fn is_asset_supported(e: &Env, asset_contract: Address) -> bool {
        e.storage()
            .persistent()
            .get(&DataKey::SupportedAsset(asset_contract))
            .unwrap_or(false)
    }

    /// Get rate source for an asset
    pub fn get_asset_rate_source(e: &Env, asset_contract: Address) -> RateSource {
        e.storage().persistent()
            .get(&DataKey::AssetRateSource(asset_contract))
            .unwrap_or(RateSource::Manual)
    }

    /// Get oracle configuration for an asset
    pub fn get_asset_oracle_config(e: &Env, asset_contract: Address) -> Option<(Address, Asset)> {
        let oracle_address = e.storage().persistent()
            .get(&DataKey::OracleAddress(asset_contract.clone()))?;
        let asset = e.storage().persistent()
            .get(&DataKey::OracleAssetCode(asset_contract))?;
        Some((oracle_address, asset))
    }

    pub fn token_contract(e: &Env) -> Address {
        let token_contract = e.storage()
            .persistent()
            .get(&Bytes::from_slice(e, TOKEN_CONTRACT_KEY.as_bytes()))
            .unwrap();
        e.storage()
            .persistent()
            .extend_ttl(&Bytes::from_slice(e, TOKEN_CONTRACT_KEY.as_bytes()), TARGET_TTL, TARGET_TTL);
        token_contract
    }

    pub fn treasury(e: &Env) -> Address {
        let treasury = e.storage()
            .persistent()
            .get(&Bytes::from_slice(e, TREASURY_KEY.as_bytes()))
            .unwrap();
        e.storage()
            .persistent()
            .extend_ttl(&Bytes::from_slice(e, TREASURY_KEY.as_bytes()), TARGET_TTL, TARGET_TTL);
        treasury
    }

    /// Calculate tokens for a given payment amount using the asset's rate.
    /// Uses the exact same pricing as buy(), so quotes always match executed
    /// amounts. Returns 0 instead of panicking on any pricing failure, and for
    /// assets the sale does not accept.
    pub fn calculate_tokens(e: &Env, asset_contract: Address, payment_amount: i128) -> i128 {
        if payment_amount <= 0 {
            return 0i128;
        }
        let asset_enabled: bool = e
            .storage()
            .persistent()
            .get(&DataKey::SupportedAsset(asset_contract.clone()))
            .unwrap_or(false);
        if !asset_enabled {
            return 0i128;
        }

        Self::_compute_tokens(e, &asset_contract, payment_amount).unwrap_or(0i128)
    }

    /// Get rate information for an asset
    pub fn get_asset_rate(e: &Env, asset_contract: Address) -> AssetRate {
        e.storage()
            .persistent()
            .get(&DataKey::AssetRate(asset_contract))
            .unwrap_or(AssetRate {
                rate_numerator: 0,
                rate_denominator: 1,
                decimals: 0,
            })
    }

    /// Check if an asset has a rate configured
    pub fn has_asset_rate(e: &Env, asset_contract: Address) -> bool {
        e.storage()
            .persistent()
            .has(&DataKey::AssetRate(asset_contract))
    }
}

//
// ─── Pausable Implementation ─────────────────────────────────────────────────
//
#[contractimpl(contracttrait)]
impl Pausable for CrowdsaleContract {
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
impl Ownable for CrowdsaleContract {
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
impl Upgradeable for CrowdsaleContract {
    #[only_owner]
    fn upgrade(e: &Env, new_wasm_hash: BytesN<32>, _operator: Address) {
        upgradeable::upgrade(e, &new_wasm_hash);
    }
}

#[cfg(test)]
#[contractimpl]
impl CrowdsaleContract {
    pub fn _test_oracle_rate_only(e: &Env, asset_contract: Address) {
        e.storage()
            .persistent()
            .set(&DataKey::AssetRateSource(asset_contract), &RateSource::Oracle);
    }

    pub fn _test_oracle_addr_only(e: &Env, asset_contract: Address, oracle_address: Address) {
        e.storage()
            .persistent()
            .set(&DataKey::AssetRateSource(asset_contract.clone()), &RateSource::Oracle);
        e.storage()
            .persistent()
            .set(&DataKey::OracleAddress(asset_contract), &oracle_address);
    }
}

#[cfg(test)]
mod test;