use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::config::Config;

/// Path to the Meridian JS CLI — used for on-chain operations
/// (deploy, close, claim) that require the Meteora DLMM SDK.
fn meridian_cli() -> String {
    std::env::var("MERIDIAN_CLI").unwrap_or_else(|_| "/root/meridian/cli.js".to_string())
}

pub fn is_dry_run(config: &Config) -> bool {
    config.dry_run || std::env::var("DRY_RUN").ok().as_deref() == Some("true")
}

/// Execute a Meridian JS CLI command and parse JSON output.
async fn cli_exec(args: &[&str]) -> Result<serde_json::Value> {
    let output = tokio::process::Command::new("node")
        .arg(meridian_cli())
        .args(args)
        .output()
        .await
        .map_err(|e| anyhow!("Failed to spawn meridian CLI: {}", e))?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();

    if !output.status.success() {
        anyhow::bail!(
            "CLI error (exit {}): {}",
            output.status.code().unwrap_or(-1),
            stderr
        );
    }

    serde_json::from_str(&stdout).map_err(|e| {
        anyhow!(
            "Failed to parse CLI JSON output: {} — stdout: {}",
            e,
            stdout.chars().take(200).collect::<String>()
        )
    })
}

/// Meteora DLMM program ID.
pub const DLMM_PROGRAM_ID: &str = "LBUZKhRxPF3XUpBCjp4YzTKgLccjZhTSDM9YuVaPwxo";

/// Meteora DLMM Data API base URL.
const METEORA_DLMM_API: &str = "https://dlmm.datapi.meteora.ag";

/// Meteora Pool Discovery API base URL.
const METEORA_POOL_DISCOVERY_API: &str = "https://pool-discovery-api.datapi.meteora.ag";

/// Default slippage tolerance (10% in bps).
const DEFAULT_SLIPPAGE_BPS: u32 = 1000;

/// Default bin range for single-side SOL deploy.
const DEFAULT_BINS_BELOW: i64 = 20;

// ─── Response types ──────────────────────────────────────────────

/// Active bin information from the Meteora API.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveBinInfo {
    pub bin_id: i32,
    pub price: f64,
    #[serde(default)]
    pub price_per_lamport: Option<String>,
}

/// Pool metadata from Meteora DLMM Data API.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoolMetadata {
    pub address: Option<String>,
    pub name: Option<String>,
    pub token_x: Option<PoolTokenInfo>,
    pub token_y: Option<PoolTokenInfo>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Pool token information.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoolTokenInfo {
    pub symbol: Option<String>,
    pub address: Option<String>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Portfolio pool entry from Meteora.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioPool {
    pub pool_address: Option<String>,
    pub token_x: Option<String>,
    pub token_y: Option<String>,
    pub token_x_mint: Option<String>,
    pub token_y_mint: Option<String>,
    pub out_of_range: Option<bool>,
    pub positions_out_of_range: Option<Vec<String>>,
    pub list_positions: Option<Vec<String>>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Meteora portfolio API response.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioResponse {
    pub pools: Option<Vec<PortfolioPool>>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Deserialize an optional f64 from either a JSON number or a numeric string.
/// The Meteora PnL API returns several numeric fields (feePerTvl24h, balancesSol,
/// token amounts, …) as strings, which a plain `Option<f64>` rejects — failing
/// the WHOLE response parse and silently zeroing PnL (and thus TP/SL).
fn de_opt_f64<'de, D>(deserializer: D) -> std::result::Result<Option<f64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize;
    Ok(match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    })
}

/// PnL data from Meteora DLMM PnL API.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PositionPnlData {
    pub position_address: Option<String>,
    pub address: Option<String>,
    pub position: Option<String>,
    pub lower_bin_id: Option<i32>,
    pub upper_bin_id: Option<i32>,
    pub pool_active_bin_id: Option<i32>,
    pub is_out_of_range: Option<bool>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub min_price: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub max_price: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub pool_active_price: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub pnl_usd: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub pnl_sol: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub pnl_pct_change: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub pnl_sol_pct_change: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub created_at: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub fee_per_tvl_24h: Option<f64>,
    #[serde(default)]
    pub unrealized_pnl: Option<UnrealizedPnl>,
    #[serde(default)]
    pub all_time_fees: Option<AllTimeAmounts>,
    #[serde(default)]
    pub all_time_deposits: Option<AllTimeAmounts>,
    #[serde(default)]
    pub all_time_withdrawals: Option<AllTimeAmounts>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Unrealized PnL breakdown.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UnrealizedPnl {
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub balances: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub balances_sol: Option<f64>,
    #[serde(default)]
    pub unclaimed_fee_token_x: Option<TokenAmount>,
    #[serde(default)]
    pub unclaimed_fee_token_y: Option<TokenAmount>,
}

/// Token amount with USD value.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TokenAmount {
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub amount_sol: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub usd: Option<f64>,
}

/// All-time fee/deposit/withdrawal amounts.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AllTimeAmounts {
    pub total: Option<AllTimeTotal>,
}

/// All-time total breakdown.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AllTimeTotal {
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub sol: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub usd: Option<f64>,
}

/// PnL API response for a pool.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PnlPoolResponse {
    pub positions: Option<Vec<PositionPnlData>>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Position data returned to the LLM.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PositionData {
    pub position: String,
    pub pool: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pair: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_mint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lower_bin: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upper_bin: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_bin: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_range: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unclaimed_fees_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_value_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pnl_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pnl_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fee_per_tvl_24h: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age_minutes: Option<i64>,
}

/// My positions result returned to the LLM.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MyPositionsResult {
    pub wallet: Option<String>,
    pub total_positions: usize,
    pub positions: Vec<PositionData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Deploy position result returned to the LLM.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeployResult {
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool_name: Option<String>,
    /// Base (non-SOL) token mint, resolved from pool metadata so trackers/UI
    /// don't fall back to the pool address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_mint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bin_range: Option<BinRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_range: Option<PriceRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range_coverage: Option<RangeCoverage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub safety_checks: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bin_step: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_fee: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strategy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wide_range: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount_y: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub txs: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Bin range info.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BinRange {
    pub min: i32,
    pub max: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<i32>,
}

/// Price range info.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PriceRange {
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RangeCoverage {
    pub downside_pct: Option<f64>,
    pub upside_pct: Option<f64>,
    pub width_pct: Option<f64>,
    pub active_price: Option<f64>,
}

fn estimate_range_coverage(
    active_price: f64,
    price_range: Option<&PriceRange>,
) -> Option<RangeCoverage> {
    let range = price_range?;
    if !active_price.is_finite() || active_price <= 0.0 || range.min <= 0.0 || range.max <= 0.0 {
        return None;
    }

    Some(RangeCoverage {
        downside_pct: Some(round(
            ((active_price - range.min) / active_price) * 100.0,
            4,
        )),
        upside_pct: Some(round(
            ((range.max - active_price) / active_price) * 100.0,
            4,
        )),
        width_pct: Some(round(((range.max - range.min) / range.min) * 100.0, 4)),
        active_price: Some(round(active_price, 12)),
    })
}

fn estimate_price_range(
    active_price: f64,
    active_bin: i32,
    min_bin: i32,
    max_bin: i32,
    bin_step: Option<u32>,
) -> Option<PriceRange> {
    if !active_price.is_finite() || active_price <= 0.0 {
        return None;
    }

    // Meteora DLMM bins move by bin_step bps. The JS SDK uses
    // getPriceOfBinByBinId; this relative form mirrors it without importing SDK.
    let step = bin_step.unwrap_or(100) as f64 / 10_000.0;
    let ratio = 1.0 + step;
    let min = active_price * ratio.powi(min_bin - active_bin);
    let max = active_price * ratio.powi(max_bin - active_bin);

    if min.is_finite() && max.is_finite() && min > 0.0 && max > 0.0 {
        Some(PriceRange { min, max })
    } else {
        None
    }
}

/// Close position result returned to the LLM.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseResult {
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim_txs: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub close_txs: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub txs: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pnl_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pnl_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_mint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Claim fees result returned to the LLM.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimResult {
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub txs: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_mint: Option<String>,
    /// SOL-side fee actually harvested by this claim. Serializes as `claimedSol`,
    /// which is the key `PositionState::record_claim` reads — without it every
    /// claim recorded 0.0 and `total_fees_claimed` stayed empty forever, hiding
    /// the fee income that is the whole point of the strategy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claimed_sol: Option<f64>,
    /// Base-token side of the same claim, in raw base units (decimals vary by
    /// mint, so this is informational rather than summable).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claimed_base_raw: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Search pools result returned to the LLM.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPoolsResult {
    pub query: String,
    pub total: usize,
    pub pools: Vec<SearchPoolEntry>,
}

/// Pool entry from search results.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPoolEntry {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bin_step: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fee_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tvl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_24h: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_x: Option<SearchToken>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_y: Option<SearchToken>,
}

/// Token info in search results.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchToken {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mint: Option<String>,
}

/// Pool discovery API raw pool entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryPool {
    pub address: Option<String>,
    pub name: Option<String>,
    pub bin_step: Option<u16>,
    pub base_fee_percentage: Option<f64>,
    pub liquidity: Option<f64>,
    pub trade_volume_24h: Option<f64>,
    pub mint_x: Option<String>,
    pub mint_y: Option<String>,
    pub mint_x_symbol: Option<String>,
    pub mint_y_symbol: Option<String>,
    #[serde(default)]
    pub token_x: Option<PoolTokenInfo>,
    #[serde(default)]
    pub token_y: Option<PoolTokenInfo>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Pool discovery API response.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryResponse {
    pub data: Option<Vec<DiscoveryPool>>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// PnL data for a specific position (returned to LLM).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PositionPnlResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pnl_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pnl_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_value_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unclaimed_fee_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub all_time_fees_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fee_per_tvl_24h: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_range: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lower_bin: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upper_bin: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_bin: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_price: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_price: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_price: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age_minutes: Option<i64>,
}

/// Wallet positions result for external wallets.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalletPositionsResult {
    pub wallet: String,
    pub total_positions: usize,
    pub positions: Vec<PositionData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

// ─── Helpers ─────────────────────────────────────────────────────

/// Round a number to `decimals` decimal places.
fn round(val: f64, decimals: u32) -> f64 {
    let factor = 10f64.powi(decimals as i32);
    (val * factor).round() / factor
}

/// Safe parse: returns 0.0 if value cannot be parsed.
fn safe_f64(val: &serde_json::Value) -> f64 {
    val.as_f64().unwrap_or(0.0)
}

/// Create an HTTP client with a reasonable timeout.
fn make_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .unwrap_or_default()
}

// ─── Public API ──────────────────────────────────────────────────

/// Get the active bin for a DLMM pool.
///
/// Calls the Meteora DLMM Data API to fetch the current active bin ID and price.
/// A pool's active bin and the price at that bin.
///
/// `active_id` and `bin_step` come from the on-chain LbPair account — the
/// pool-discovery API exposes neither, and the previous implementation read two
/// fields (`active_bin`, `active_bin_price`) that the endpoint does not return,
/// so it silently produced `bin_id 0, price 0.0` for every pool.
///
/// The price is derived with the DLMM crate's own bin math rather than a
/// hand-rolled logarithm, then converted from Meteora's per-lamport convention
/// into price per token so it means the same thing as the pool metadata's
/// `current_price` and can be divided into a SOL amount to get a token count.
///
/// Fails rather than defaulting. A fabricated bin 0 sits at price 1.0, nowhere
/// near a real pool, and every consumer of this value would silently inherit it.
pub async fn get_active_bin(config: &Config, pool_address: &str) -> Result<ActiveBinInfo> {
    use wp_solana_meteora_dlmm_client::math::price;

    let pool_address = crate::tools::wallet::normalize_mint(pool_address);
    let (active_id, bin_step) =
        crate::tools::meteora_native::fetch_lb_pair_active(config, &pool_address).await?;

    // Token decimals ride along on the pool metadata this module already
    // fetches, so the per-token conversion costs no extra round trip.
    let meta = get_pool_metadata(&pool_address)
        .await
        .ok_or_else(|| anyhow!("pool metadata unavailable for {}", pool_address))?;
    // `PoolMetadata` renames to camelCase, so the snake_case `token_x` /
    // `token_y` objects land in `extra` rather than the typed fields — the same
    // way `deploy_position` reads the mints out of this struct.
    let decimals_of = |key: &str| -> Option<u8> {
        meta.extra
            .get(key)
            .and_then(|v| v.get("decimals"))
            .and_then(|v| v.as_u64())
            .map(|d| d as u8)
    };
    let base_decimals = decimals_of("token_x")
        .ok_or_else(|| anyhow!("base token decimals unavailable for {}", pool_address))?;
    let quote_decimals = decimals_of("token_y")
        .ok_or_else(|| anyhow!("quote token decimals unavailable for {}", pool_address))?;

    let q64 = price::get_price_from_id(active_id, bin_step)
        .map_err(|e| anyhow!("bin price for id {} step {}: {}", active_id, bin_step, e))?;
    let price_per_lamport = price::q64_64_price_to_decimal(q64);
    let price_per_token = price::price_per_lamport_to_price_per_token(
        price_per_lamport,
        base_decimals,
        quote_decimals,
    );

    if !price_per_token.is_finite() || price_per_token <= 0.0 {
        anyhow::bail!(
            "unusable active price for {} (bin {}, step {})",
            pool_address,
            active_id,
            bin_step
        );
    }

    Ok(ActiveBinInfo {
        bin_id: active_id,
        price: price_per_token,
        price_per_lamport: Some(price_per_lamport.to_string()),
    })
}

/// Get all open DLMM positions for a wallet.
///
/// Calls the Meteora Portfolio API to discover open pools/positions,
/// then enriches with PnL data from the Meteora PnL API.
pub async fn get_my_positions(wallet_address: &str, _config: &Config) -> Result<MyPositionsResult> {
    let client = make_client();

    // ─── Fetch portfolio from Meteora ────────────────────────────
    let portfolio_url = format!(
        "{}/portfolio/open?user={}",
        METEORA_DLMM_API, wallet_address,
    );

    let portfolio_resp = client
        .get(&portfolio_url)
        .send()
        .await
        .map_err(|e| anyhow!("Portfolio API request failed: {}", e))?;

    if !portfolio_resp.status().is_success() {
        let status = portfolio_resp.status();
        let body = portfolio_resp.text().await.unwrap_or_default();
        return Ok(MyPositionsResult {
            wallet: Some(wallet_address.to_string()),
            total_positions: 0,
            positions: vec![],
            error: Some(format!("Portfolio API error: {} {}", status, body)),
        });
    }

    let portfolio: PortfolioResponse = portfolio_resp
        .json()
        .await
        .map_err(|e| anyhow!("Failed to parse portfolio response: {}", e))?;

    let pools = portfolio.pools.unwrap_or_default();
    tracing::info!(
        "get_my_positions: found {} pool(s) with open positions",
        pools.len()
    );

    // ─── Fetch PnL data for all pools in parallel ────────────────
    let mut all_positions = Vec::new();

    for pool in &pools {
        let pool_addr = pool.pool_address.as_deref().unwrap_or("");
        if pool_addr.is_empty() {
            continue;
        }

        let position_addresses = pool.list_positions.clone().unwrap_or_default();

        if position_addresses.is_empty() {
            continue;
        }

        // Fetch PnL for this pool
        let pnl_url = format!(
            "{}/positions/{}/pnl?user={}&status=open&pageSize=100&page=1",
            METEORA_DLMM_API, pool_addr, wallet_address,
        );

        let pnl_map: HashMap<String, PositionPnlData> = match client.get(&pnl_url).send().await {
            Ok(resp) if resp.status().is_success() => resp
                .json::<PnlPoolResponse>()
                .await
                .map(|data| {
                    let positions = data.positions.unwrap_or_default();
                    let mut map = HashMap::new();
                    for p in positions {
                        let addr = p
                            .position_address
                            .as_deref()
                            .or(p.address.as_deref())
                            .or(p.position.as_deref())
                            .unwrap_or("")
                            .to_string();
                        if !addr.is_empty() {
                            map.insert(addr, p);
                        }
                    }
                    map
                })
                .unwrap_or_default(),
            _ => HashMap::new(),
        };

        for pos_addr in &position_addresses {
            let pnl = pnl_map.get(pos_addr);
            let lower_bin = pnl.and_then(|p| p.lower_bin_id);
            let upper_bin = pnl.and_then(|p| p.upper_bin_id);
            let active_bin = pnl.and_then(|p| p.pool_active_bin_id);
            let in_range = pnl.map(|p| !p.is_out_of_range.unwrap_or(false));

            let unclaimed_fees = pnl.map(|p| {
                let x_fee = p
                    .unrealized_pnl
                    .as_ref()
                    .and_then(|u| u.unclaimed_fee_token_x.as_ref())
                    .and_then(|t| t.usd)
                    .unwrap_or(0.0);
                let y_fee = p
                    .unrealized_pnl
                    .as_ref()
                    .and_then(|u| u.unclaimed_fee_token_y.as_ref())
                    .and_then(|t| t.usd)
                    .unwrap_or(0.0);
                round(x_fee + y_fee, 4)
            });

            let total_value = pnl.map(|p| {
                round(
                    p.unrealized_pnl
                        .as_ref()
                        .and_then(|u| u.balances)
                        .unwrap_or(0.0),
                    4,
                )
            });

            let pnl_usd = pnl.map(|p| round(p.pnl_usd.unwrap_or(0.0), 4));
            let pnl_pct = pnl.and_then(|p| p.pnl_pct_change).map(|v| round(v, 2));

            let age_minutes = pnl.and_then(|p| {
                p.created_at.map(|ts| {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs_f64();
                    ((now - ts) / 60.0) as i64
                })
            });

            let pair = format!(
                "{}/{}",
                pool.token_x.as_deref().unwrap_or("?"),
                pool.token_y.as_deref().unwrap_or("?"),
            );

            all_positions.push(PositionData {
                position: pos_addr.clone(),
                pool: pool_addr.to_string(),
                pair: Some(pair),
                base_mint: pool.token_x_mint.clone(),
                lower_bin,
                upper_bin,
                active_bin,
                in_range,
                unclaimed_fees_usd: unclaimed_fees,
                total_value_usd: total_value,
                pnl_usd,
                pnl_pct,
                fee_per_tvl_24h: pnl.and_then(|p| p.fee_per_tvl_24h).map(|v| round(v, 2)),
                age_minutes,
            });
        }
    }

    let total = all_positions.len();
    Ok(MyPositionsResult {
        wallet: Some(wallet_address.to_string()),
        total_positions: total,
        positions: all_positions,
        error: None,
    })
}

/// Get PnL and fee information for a specific position.
///
/// Calls the Meteora DLMM PnL API for the given pool and position.
/// What a position actually settled at, read back after it closed.
///
/// The exit rules fire on the live `status=open` reading, and that reading can
/// sit well below where the withdrawal lands: a Tanisha-SOL stop-loss triggered
/// on -7.04% and settled at -3.35%, a position that never reached the -6%
/// threshold it was cut for. Whether that gap is real price movement inside the
/// seconds around a close, or a difference between the open and closed views,
/// cannot be told apart from one side alone. So record both and let the drift
/// accumulate into an answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettledPnl {
    pub pnl_usd: Option<f64>,
    pub pnl_sol: Option<f64>,
    pub pnl_pct: Option<f64>,
    pub fees_usd: Option<f64>,
}

/// Fetch the settled numbers for a closed position. Meteora indexes a close a
/// little after the transaction lands, so this retries briefly; returning None
/// costs nothing but the comparison for that one position.
pub async fn fetch_settled_pnl(
    pool_address: &str,
    position_address: &str,
    wallet_address: &str,
) -> Option<SettledPnl> {
    let wallet = wallet_address;
    let client = make_client();
    let url = format!(
        "{}/positions/{}/pnl?user={}&status=closed&pageSize=100&page=1",
        METEORA_DLMM_API, pool_address, wallet,
    );
    for attempt in 0..3u32 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
        let Ok(resp) = client.get(&url).send().await else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(parsed) = resp.json::<PnlPoolResponse>().await else {
            continue;
        };
        let found = parsed.positions.unwrap_or_default().into_iter().find(|p| {
            p.position_address.as_deref() == Some(position_address)
                || p.address.as_deref() == Some(position_address)
                || p.position.as_deref() == Some(position_address)
        });
        if let Some(p) = found {
            return Some(SettledPnl {
                pnl_usd: p.pnl_usd,
                pnl_sol: p.pnl_sol,
                pnl_pct: p.pnl_pct_change,
                fees_usd: p
                    .all_time_fees
                    .as_ref()
                    .and_then(|f| f.total.as_ref())
                    .and_then(|t| t.usd),
            });
        }
    }
    None
}

pub async fn get_position_pnl(
    pool_address: &str,
    position_address: &str,
    wallet_address: &str,
) -> Result<PositionPnlResult> {
    let pool_address = crate::tools::wallet::normalize_mint(pool_address);
    let position_address = crate::tools::wallet::normalize_mint(position_address);

    let client = make_client();
    let url = format!(
        "{}/positions/{}/pnl?user={}&status=open&pageSize=100&page=1",
        METEORA_DLMM_API, pool_address, wallet_address,
    );

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| anyhow!("PnL API request failed: {}", e))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(anyhow!("PnL API error: {} {}", status, body));
    }

    let data: PnlPoolResponse = resp
        .json()
        .await
        .map_err(|e| anyhow!("Failed to parse PnL response: {}", e))?;

    let positions = data.positions.unwrap_or_default();
    let pos = positions
        .iter()
        .find(|p| {
            p.position_address.as_deref() == Some(&position_address)
                || p.address.as_deref() == Some(&position_address)
                || p.position.as_deref() == Some(&position_address)
        })
        .ok_or_else(|| anyhow!("Position not found in PnL API"))?;

    let unclaimed_value = pos
        .unrealized_pnl
        .as_ref()
        .map(|u| {
            let x_usd = u
                .unclaimed_fee_token_x
                .as_ref()
                .and_then(|t| t.usd)
                .unwrap_or(0.0);
            let y_usd = u
                .unclaimed_fee_token_y
                .as_ref()
                .and_then(|t| t.usd)
                .unwrap_or(0.0);
            round(x_usd + y_usd, 4)
        })
        .unwrap_or(0.0);

    let current_value = pos
        .unrealized_pnl
        .as_ref()
        .and_then(|u| u.balances)
        .unwrap_or(0.0);

    let all_time_fees = pos
        .all_time_fees
        .as_ref()
        .and_then(|f| f.total.as_ref())
        .and_then(|t| t.usd)
        .unwrap_or(0.0);

    let age_minutes = pos.created_at.map(|ts| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        ((now - ts) / 60.0) as i64
    });

    Ok(PositionPnlResult {
        pnl_usd: pos.pnl_usd.map(|v| round(v, 4)),
        pnl_pct: pos.pnl_pct_change.map(|v| round(v, 2)),
        current_value_usd: Some(round(current_value, 4)),
        unclaimed_fee_usd: Some(unclaimed_value),
        all_time_fees_usd: Some(round(all_time_fees, 4)),
        fee_per_tvl_24h: pos.fee_per_tvl_24h.map(|v| round(v, 2)),
        in_range: pos.is_out_of_range.map(|oor| !oor),
        lower_bin: pos.lower_bin_id,
        upper_bin: pos.upper_bin_id,
        active_bin: pos.pool_active_bin_id,
        min_price: pos.min_price,
        max_price: pos.max_price,
        active_price: pos.pool_active_price,
        age_minutes,
    })
}

/// Deploy a new DLMM position (place SOL into a pool).
///
/// Single-position bin cap: the native deploy path can't span more than ~69
/// bins (the extended multi-account position path isn't implemented).
const SINGLE_POSITION_BIN_CAP: i64 = 69;

/// Read a pool's `bin_step` out of its metadata.
///
/// The datapi nests bin_step under `pool_config`; older shapes put it at the
/// top level. Check both so the range sizing actually sees the real step
/// instead of silently falling back to a default.
///
/// Extracted so the executor's pre-flight guard and the deploy itself read the
/// step the same way — the guard has to validate the number the position will
/// actually be built from, not a second opinion.
pub(crate) fn bin_step_from_meta(meta: &PoolMetadata) -> Option<u32> {
    meta.extra
        .get("bin_step")
        .or_else(|| {
            meta.extra
                .get("pool_config")
                .and_then(|pc| pc.get("bin_step"))
        })
        .and_then(|v| v.as_u64())
        .map(|v| v as u32)
}

/// Fetch a pool's `bin_step` from the same metadata endpoint `deploy_position`
/// uses. `None` means the step could not be read — callers must treat that as a
/// refusal, never as a licence to fall back to a default bin count.
pub(crate) async fn resolve_pool_bin_step(pool_address: &str) -> Option<u32> {
    let pool_address = crate::tools::wallet::normalize_mint(pool_address);
    get_pool_metadata(&pool_address)
        .await
        .as_ref()
        .and_then(bin_step_from_meta)
}

/// How a strategy spreads the deposit across bins, for exit sizing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ExitSizing {
    /// Uniform quote-token amount per bin — what `SpotImBalanced` does, and the
    /// only shape the worst-case formula below describes.
    Uniform,
    /// Curve/bid-ask front- or back-load the deposit, so a uniform sum would
    /// misstate the token count. Not silently approximated.
    Unsupported,
}

pub(crate) fn exit_sizing_for_strategy(strategy: &str) -> ExitSizing {
    match crate::tools::meteora_native::resolved_strategy_name(strategy) {
        "spot_imbalanced" => ExitSizing::Uniform,
        _ => ExitSizing::Unsupported,
    }
}

/// Base tokens the position would hold if price fell through its whole range.
///
/// A single-side lower deploy opens holding only SOL (`amount_x = 0`). As price
/// falls, each bin's SOL is spent buying the base token at that bin's price, so
/// the exit sells tokens bought at progressively lower prices — more tokens than
/// the same SOL would buy at spot. That is the amount an exit quote has to be
/// sized against; quoting the SOL notional understates it.
///
/// For `SpotImBalanced` the SOL is split evenly across `N+1` bins, and bin `i`
/// below the active bin prices at `active_price * ratio^-i` — the same geometric
/// form `estimate_price_range` uses, so the two never disagree:
///
/// ```text
/// tokens = (Y / ((N+1) * p_active)) * Σ(i=0..N) ratio^i
/// ratio  = 1 + bin_step/10_000
/// ```
///
/// `None` when the inputs cannot support the calculation (unknown bin_step,
/// unusable price, or a distribution this formula does not describe). Callers
/// must treat that as a refusal, not as a licence to quote something else.
pub(crate) fn worst_case_token_amount(
    amount_sol: f64,
    active_price: f64,
    bin_step: Option<u32>,
    bins_below: i64,
    strategy: &str,
) -> Option<f64> {
    if exit_sizing_for_strategy(strategy) != ExitSizing::Uniform {
        return None;
    }
    if !amount_sol.is_finite() || amount_sol <= 0.0 {
        return None;
    }
    if !active_price.is_finite() || active_price <= 0.0 {
        return None;
    }
    if bins_below < 0 {
        return None;
    }
    let step = bin_step.filter(|s| *s > 0)? as f64 / 10_000.0;
    let ratio = 1.0 + step;
    let n = bins_below as f64;

    // Σ(i=0..N) ratio^i — closed form; ratio > 1 always holds here because
    // bin_step is a positive bps figure.
    let sum = (ratio.powf(n + 1.0) - 1.0) / (ratio - 1.0);
    if !sum.is_finite() || sum <= 0.0 {
        return None;
    }

    let tokens = amount_sol / ((n + 1.0) * active_price) * sum;
    if tokens.is_finite() && tokens > 0.0 {
        Some(tokens)
    } else {
        None
    }
}

/// Outcome of the deploy-time range-width gate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BinsBelowGate {
    /// Strategy-sized range is wide enough to enter.
    Pass { bins_below: i64 },
    /// Strategy-sized range is narrower than the operator's safety floor.
    Reject { bins_below: i64, min_required: i64 },
    /// bin_step unreadable, so the range width cannot be established. Fail
    /// closed: a defaulted bin count is the silent fallback this gate exists
    /// to prevent.
    Unverified,
}

/// Decide the range-width gate from the pool's bin_step and the operator's
/// strategy config.
///
/// Pure, so the decision is testable without the network. The agent's
/// `bins_below` argument is deliberately not a parameter: range width is the
/// operator's call, and the number decided here is the number the position is
/// built from.
pub(crate) fn bins_below_gate(
    bin_step: Option<u32>,
    cfg: &crate::config::types::StrategyConfig,
) -> BinsBelowGate {
    let Some(step) = bin_step.filter(|s| *s > 0) else {
        return BinsBelowGate::Unverified;
    };
    let bins_below = coverage_based_bins_below(Some(step), cfg);
    let min_required = cfg.min_safe_bins_below as i64;
    if bins_below < min_required {
        BinsBelowGate::Reject {
            bins_below,
            min_required,
        }
    } else {
        BinsBelowGate::Pass { bins_below }
    }
}

/// Size bins_below so the downside range covers `target_downside_pct` of price
/// given the pool's bin_step, clamped to the configured [min, max] and the
/// single-position cap. A bin moves price by `bin_step` bps, so wider-step
/// pools need fewer bins for the same coverage — this keeps the range
/// consistent instead of a flat bin count that exits range fast on tight pools.
/// Falls back to the configured minimum when bin_step is unknown.
pub(crate) fn coverage_based_bins_below(
    bin_step: Option<u32>,
    cfg: &crate::config::types::StrategyConfig,
) -> i64 {
    let max_cap = (cfg.max_bins_below as i64).clamp(1, SINGLE_POSITION_BIN_CAP);
    let min_floor = (cfg.min_bins_below as i64).clamp(1, max_cap);
    let Some(step) = bin_step.filter(|s| *s > 0) else {
        return DEFAULT_BINS_BELOW.clamp(min_floor, max_cap);
    };
    let step_frac = step as f64 / 10_000.0;
    let needed = (cfg.target_downside_pct / step_frac).ceil() as i64;
    needed.clamp(min_floor, max_cap)
}

/// Since the Meteora DLMM SDK crate is not available in Rust, this function
/// builds the transaction data that would be needed for deployment. In the
/// current implementation, it returns a placeholder indicating what would
/// be deployed, with the correct struct for integration with a future SDK.
pub async fn deploy_position(
    pool_address: &str,
    amount_sol: f64,
    bins_below: Option<i64>,
    bins_above: Option<i64>,
    strategy: Option<&str>,
    config: &Config,
) -> Result<DeployResult> {
    let pool_address = crate::tools::wallet::normalize_mint(pool_address);

    let bins_above_val = bins_above.unwrap_or(0);
    let strategy_str = strategy.unwrap_or("spot");

    // ─── Fetch active bin and pool info first ─────────────────────
    // The pool's bin_step drives how wide the bin range is, so resolve it
    // before sizing bins_below.
    // Reporting only, and optional on purpose: `cargo test` and the CLI both
    // require a dry-run deploy to work without network, and the live path must
    // still reach the native deploy so its own errors surface. When the active
    // bin cannot be read the range fields are reported as ABSENT rather than
    // filled with a fabricated bin 0 — which is what the old unwrap_or did, and
    // what made every deploy result claim a range around price 1.0.
    //
    // Placement never depends on this value: meteora_native::deploy_position
    // re-reads active_id from the LbPair account before building the tx.
    let active_bin = match get_active_bin(config, &pool_address).await {
        Ok(bin) => Some(bin),
        Err(e) => {
            tracing::warn!(
                "active bin unavailable for {}: {}; deploy range will be reported as unknown",
                pool_address,
                e
            );
            None
        }
    };
    let active_bin_id = active_bin.as_ref().map(|b| b.bin_id);

    let pool_meta = get_pool_metadata(&pool_address).await;
    // Base (non-SOL) token mint from pool metadata. The Meteora API uses
    // snake_case (`token_x`/`token_y`) while PoolMetadata renames to camelCase,
    // so the typed fields are empty and the data lands in `extra`. Read the mint
    // from there; token_x is the base token, token_y the quote (usually SOL).
    let base_token_mint = pool_meta.as_ref().and_then(|m| {
        let mint_of = |key: &str| {
            m.extra
                .get(key)
                .and_then(|v| v.get("address"))
                .and_then(|a| a.as_str())
                .map(str::to_string)
        };
        mint_of("token_x")
            .filter(|mint| mint != crate::tools::wallet::SOL_MINT)
            .or_else(|| mint_of("token_y").filter(|mint| mint != crate::tools::wallet::SOL_MINT))
            .or_else(|| mint_of("token_x"))
    });
    // The datapi nests bin_step under `pool_config`; older shapes put it at the
    // top level. Check both so the range sizing actually sees the real step
    // instead of silently falling back to a default.
    let bin_step = pool_meta.as_ref().and_then(bin_step_from_meta);

    // When the caller doesn't pin bins_below, size it from the pool's bin_step
    // so the downside range covers a consistent fraction of price
    // (config.strategy.target_downside_pct) instead of a flat bin count that
    // goes out-of-range fast on tight, low-bin_step pools.
    let bins_below_val =
        bins_below.unwrap_or_else(|| coverage_based_bins_below(bin_step, &config.strategy));
    let total_bins = bins_below_val + bins_above_val;
    let is_wide_range = total_bins > 69;

    tracing::info!(
        "deploy_position: pool={} amount_sol={:.4} bins=[{}, {}] bin_step={:?} strategy={} wide_range={}",
        &pool_address[..8.min(pool_address.len())],
        amount_sol,
        bins_below_val,
        bins_above_val,
        bin_step,
        strategy_str,
        is_wide_range,
    );

    let anchor_bin = active_bin_id.unwrap_or(0);
    let min_bin_id = anchor_bin - bins_below_val as i32;
    let max_bin_id = if bins_above_val > 0 {
        anchor_bin + bins_above_val as i32
    } else {
        anchor_bin
    };
    // Only report a range when the anchor was actually established.
    let reported_bin_range = active_bin_id.map(|active| BinRange {
        min: min_bin_id,
        max: max_bin_id,
        active: Some(active),
    });

    let base_fee = pool_meta
        .as_ref()
        .and_then(|m| m.extra.get("base_fee_percentage"))
        .and_then(|v| v.as_f64());

    let price_range = active_bin.as_ref().and_then(|bin| {
        estimate_price_range(bin.price, bin.bin_id, min_bin_id, max_bin_id, bin_step)
    });
    let range_coverage = active_bin
        .as_ref()
        .and_then(|bin| estimate_range_coverage(bin.price, price_range.as_ref()));
    // Descriptive guardrails for this deploy. The wide-range note is only
    // relevant when the requested range actually exceeds the native path's
    // limit (>69 bins); otherwise it's omitted so callers don't misread a
    // normal deploy as rejected.
    let mut safety_check_list = vec![
        "single_side_sol_only".to_string(),
        "native_path_does_not_initialize_bin_arrays".to_string(),
    ];
    if is_wide_range {
        safety_check_list
            .push("wide_range_rejected_until_extended_position_path_exists".to_string());
    }
    let safety_checks = Some(safety_check_list);

    if is_dry_run(config) {
        return Ok(DeployResult {
            success: false,
            position: None,
            pool: Some(pool_address),
            pool_name: pool_meta.as_ref().and_then(|m| m.name.clone()),
            base_mint: base_token_mint.clone(),
            bin_range: reported_bin_range.clone(),
            price_range,
            range_coverage,
            safety_checks: safety_checks.clone(),
            bin_step,
            base_fee,
            strategy: Some(strategy_str.to_string()),
            wide_range: Some(is_wide_range),
            amount_x: Some(0.0),
            amount_y: Some(amount_sol),
            txs: None,
            error: None,
            note: Some(format!(
                "DRY RUN OK (simulated, not broadcast): all safety checks passed; would deploy \
                 {:.4} SOL with {} bins below, {} bins above. This is a successful simulation — \
                 no transaction was submitted.",
                amount_sol, bins_below_val, bins_above_val,
            )),
        });
    }

    if is_wide_range {
        return Ok(DeployResult {
            success: false,
            position: None,
            pool: Some(pool_address),
            pool_name: pool_meta.as_ref().and_then(|m| m.name.clone()),
            base_mint: base_token_mint.clone(),
            bin_range: reported_bin_range.clone(),
            price_range,
            range_coverage,
            safety_checks: safety_checks.clone(),
            bin_step,
            base_fee,
            strategy: Some(strategy_str.to_string()),
            wide_range: Some(true),
            amount_x: Some(0.0),
            amount_y: Some(amount_sol),
            txs: None,
            error: Some("Wide-range deploy (>69 bins) is not enabled in the Rust native path yet. JS original uses createExtendedEmptyPosition + addLiquidityByStrategyChunkable; refusing unsafe one-shot deploy.".to_string()),
            note: None,
        });
    }

    match crate::tools::meteora_native::deploy_position(
        &pool_address,
        amount_sol,
        anchor_bin,
        bins_below_val,
        bins_above_val,
        strategy_str,
        config,
    )
    .await
    {
        Ok(result) => {
            tracing::info!(
                "native deploy_position result: position={} signature={}",
                result.position_address,
                result.signature,
            );
            Ok(DeployResult {
                success: true,
                position: Some(result.position_address),
                pool: Some(pool_address),
                pool_name: pool_meta.as_ref().and_then(|m| m.name.clone()),
                base_mint: base_token_mint.clone(),
                bin_range: reported_bin_range.clone(),
                price_range: price_range.clone(),
                range_coverage: range_coverage.clone(),
                safety_checks: safety_checks.clone(),
                bin_step,
                base_fee,
                strategy: Some(strategy_str.to_string()),
                wide_range: Some(is_wide_range),
                amount_x: Some(0.0),
                amount_y: Some(amount_sol),
                txs: Some(vec![result.signature]),
                error: None,
                note: None,
            })
        }
        Err(e) => {
            tracing::error!("native deploy_position failed: {}", e);
            Ok(DeployResult {
                success: false,
                position: None,
                pool: Some(pool_address),
                pool_name: pool_meta.as_ref().and_then(|m| m.name.clone()),
                base_mint: base_token_mint.clone(),
                bin_range: reported_bin_range.clone(),
                price_range,
                range_coverage,
                safety_checks,
                bin_step,
                base_fee,
                strategy: Some(strategy_str.to_string()),
                wide_range: Some(is_wide_range),
                amount_x: Some(0.0),
                amount_y: Some(amount_sol),
                txs: None,
                error: Some(format!("Native Meteora deploy failed: {}", e)),
                note: None,
            })
        }
    }
}

/// Close a DLMM position and withdraw liquidity.
///
/// Since the Meteora DLMM SDK crate is not available in Rust, this function
/// builds the close transaction data. In the current implementation, it
/// returns a placeholder indicating what would be closed.
pub async fn close_position(
    position_address: &str,
    reason: Option<&str>,
    config: &Config,
) -> Result<CloseResult> {
    let position_address = crate::tools::wallet::normalize_mint(position_address);

    if is_dry_run(config) {
        return Ok(CloseResult {
            success: false,
            position: Some(position_address),
            pool: None,
            pool_name: None,
            claim_txs: None,
            close_txs: None,
            txs: None,
            pnl_usd: None,
            pnl_pct: None,
            base_mint: None,
            error: Some("DRY RUN — no transaction sent".to_string()),
        });
    }

    tracing::info!(
        "close_position: position={} reason={}",
        &position_address[..8.min(position_address.len())],
        reason.unwrap_or("agent decision"),
    );

    match crate::tools::meteora_native::close_position(&position_address, config, None).await {
        Ok(result) => {
            tracing::info!(
                "native close_position result: signature={} unwrap={} remove_x={} remove_y={} fee_x={} fee_y={} rewards={:?}",
                result.signature,
                result.unwrap_signature.as_deref().unwrap_or("none"),
                result.remove_liquidity_amount_x,
                result.remove_liquidity_amount_y,
                result.claimable_fee_x,
                result.claimable_fee_y,
                result.claimable_rewards,
            );
            // Surface both the close and the wSOL-unwrap sweep (when present) so
            // the dashboard shows the full chain of on-chain actions.
            let mut signatures = vec![result.signature.clone()];
            if let Some(unwrap_sig) = result.unwrap_signature.clone() {
                signatures.push(unwrap_sig);
            }
            Ok(CloseResult {
                success: true,
                position: Some(position_address),
                pool: None,
                pool_name: None,
                claim_txs: None,
                close_txs: Some(signatures.clone()),
                txs: Some(signatures),
                pnl_usd: None,
                pnl_pct: None,
                // Surface the pool's base mint so the close caller (executor
                // auto-swap / CLI) can swap claimed base-token fees back to SOL.
                base_mint: result.base_mint,
                error: None,
            })
        }
        Err(e) => {
            tracing::error!("native close_position failed: {}", e);

            // wp cannot close a Token-2022 position: it fails with custom program
            // error 0xbc4 (AnchorError 3012, AccountNotInitialized) on the user
            // token account, exactly as its claim does. Left there the position
            // stays open on-chain holding its principal, so retry through the
            // commons path, which assembles remove_liquidity + claim + close with
            // an explicit account set. Scoped to this one error, so it only runs
            // where the existing path has already failed.
            let msg = e.to_string();
            if is_account_not_initialized(&msg) {
                tracing::warn!(
                    "wp close hit AccountNotInitialized — retrying via commons close path"
                );
                match crate::tools::meteora_native::close_position_commons(
                    &position_address,
                    config,
                )
                .await
                {
                    Ok(result) => {
                        tracing::info!(
                            signatures = %result.signature,
                            "commons close succeeded after wp AccountNotInitialized"
                        );
                        return Ok(CloseResult {
                            success: true,
                            position: Some(position_address),
                            pool: None,
                            pool_name: None,
                            claim_txs: None,
                            close_txs: Some(
                                result
                                    .signature
                                    .split(',')
                                    .map(str::to_string)
                                    .filter(|s| !s.is_empty())
                                    .collect(),
                            ),
                            txs: None,
                            pnl_usd: None,
                            pnl_pct: None,
                            base_mint: result.base_mint,
                            error: None,
                        });
                    }
                    Err(commons_err) => {
                        tracing::error!("commons close fallback also failed: {}", commons_err);
                        return Ok(CloseResult {
                            success: false,
                            position: Some(position_address),
                            pool: None,
                            pool_name: None,
                            claim_txs: None,
                            close_txs: None,
                            txs: None,
                            pnl_usd: None,
                            pnl_pct: None,
                            base_mint: None,
                            error: Some(format!(
                                "Native Meteora close failed: {}; commons fallback failed: {}",
                                e, commons_err
                            )),
                        });
                    }
                }
            }

            Ok(CloseResult {
                success: false,
                position: Some(position_address),
                pool: None,
                pool_name: None,
                claim_txs: None,
                close_txs: None,
                txs: None,
                pnl_usd: None,
                pnl_pct: None,
                base_mint: None,
                error: Some(format!("Native Meteora close failed: {}", e)),
            })
        }
    }
}

/// Claim accumulated fees from a DLMM position.
///
/// Since the Meteora DLMM SDK crate is not available in Rust, this function
/// builds the claim transaction data. In the current implementation, it
/// returns a placeholder indicating what would be claimed.
/// Whether an on-chain error is the `user_token_y` AnchorError 3012 that the
/// commons claim path is meant to route around. Matched on text because the
/// error arrives as a formatted RPC/simulation string, and on the numeric forms
/// too since some responses only carry the code (3012 = 0xbc4).
fn is_account_not_initialized(msg: &str) -> bool {
    msg.contains("AccountNotInitialized") || msg.contains("3012") || msg.contains("0xbc4")
}

pub async fn claim_fees(position_address: &str, config: &Config) -> Result<ClaimResult> {
    let position_address = crate::tools::wallet::normalize_mint(position_address);

    if is_dry_run(config) {
        return Ok(ClaimResult {
            success: false,
            position: Some(position_address),
            txs: None,
            base_mint: None,
            claimed_sol: None,
            claimed_base_raw: None,
            error: Some("DRY RUN — no transaction sent".to_string()),
        });
    }

    tracing::info!(
        "claim_fees: position={}",
        &position_address[..8.min(position_address.len())],
    );

    match crate::tools::meteora_native::claim_fees(&position_address, config).await {
        Ok(result) => {
            tracing::info!(
                "native claim_fees result: signature={} claimable_fee_x={} claimable_fee_y={}",
                result.signature,
                result.claimable_fee_x,
                result.claimable_fee_y,
            );
            Ok(ClaimResult {
                success: true,
                position: Some(position_address),
                txs: Some(vec![result.signature]),
                base_mint: None,
                // token_y is the SOL side on these pools (deploy_position funds
                // amount_y with lamports), so fee_y is the harvested SOL.
                claimed_sol: Some(result.claimable_fee_y as f64 / 1_000_000_000.0),
                claimed_base_raw: Some(result.claimable_fee_x),
                error: None,
            })
        }
        Err(e) => {
            tracing::error!("native claim_fees failed: {}", e);

            // wp resolves `user_token_y` internally and, for some positions,
            // passes an account that isn't initialized — AnchorError 3012 —
            // even when the wallet's canonical ATA for that mint exists. Those
            // claims fail forever, so retry through the commons path, which
            // builds the account set explicitly (canonical ATAs, token programs
            // read from LbPair's flags, fee_owner honoured).
            //
            // Deliberately scoped to this one error: it only runs where the
            // existing path has ALREADY failed, so it cannot make a working
            // claim worse.
            let msg = e.to_string();
            if is_account_not_initialized(&msg) {
                tracing::warn!(
                    "wp claim hit AccountNotInitialized — retrying via commons claim path"
                );
                match crate::tools::meteora_native::claim_fees_commons(&position_address, config)
                    .await
                {
                    Ok(result) => {
                        tracing::info!(
                            signatures = %result.signature,
                            "commons claim succeeded after wp AccountNotInitialized"
                        );
                        return Ok(ClaimResult {
                            success: true,
                            position: Some(position_address),
                            txs: Some(
                                result
                                    .signature
                                    .split(',')
                                    .map(str::to_string)
                                    .filter(|s| !s.is_empty())
                                    .collect(),
                            ),
                            base_mint: None,
                            claimed_sol: Some(
                                result.claimable_fee_y as f64 / 1_000_000_000.0,
                            ),
                            claimed_base_raw: Some(result.claimable_fee_x),
                            error: None,
                        });
                    }
                    Err(commons_err) => {
                        tracing::error!("commons claim fallback also failed: {}", commons_err);
                        return Ok(ClaimResult {
                            success: false,
                            position: Some(position_address),
                            txs: None,
                            base_mint: None,
                            claimed_sol: None,
                            claimed_base_raw: None,
                            error: Some(format!(
                                "Native Meteora claim failed: {}; commons fallback failed: {}",
                                e, commons_err
                            )),
                        });
                    }
                }
            }

            Ok(ClaimResult {
                success: false,
                position: Some(position_address),
                txs: None,
                base_mint: None,
                claimed_sol: None,
                claimed_base_raw: None,
                error: Some(format!("Native Meteora claim failed: {}", e)),
            })
        }
    }
}

/// Search for DLMM pools by token symbol or address.
///
/// Calls the Meteora DLMM Data API pool search endpoint.
pub async fn search_pools(query: &str, limit: Option<usize>) -> Result<SearchPoolsResult> {
    let client = make_client();
    let limit = limit.unwrap_or(10);
    let url = format!(
        "{}/pools?query={}",
        METEORA_DLMM_API,
        urlencoding::encode(query),
    );

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| anyhow!("Pool search API request failed: {}", e))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(anyhow!("Pool search API error: {} {}", status, body));
    }

    let data: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| anyhow!("Failed to parse pool search response: {}", e))?;

    // Handle both array and object response formats
    let pools_raw = if let Some(arr) = data.as_array() {
        arr.clone()
    } else if let Some(arr) = data.get("data").and_then(|v| v.as_array()) {
        arr.clone()
    } else {
        vec![]
    };

    let pools: Vec<SearchPoolEntry> = pools_raw
        .into_iter()
        .take(limit)
        .map(|p| SearchPoolEntry {
            pool: p
                .get("address")
                .or_else(|| p.get("pool_address"))
                .and_then(|v| v.as_str())
                .map(String::from),
            name: p.get("name").and_then(|v| v.as_str()).map(String::from),
            bin_step: p
                .get("bin_step")
                .or_else(|| p.get("dlmm_params").and_then(|dp| dp.get("bin_step")))
                .or_else(|| p.get("pool_config").and_then(|pc| pc.get("bin_step")))
                .and_then(|v| v.as_u64())
                .map(|v| v as u16),
            fee_pct: p
                .get("base_fee_percentage")
                .or_else(|| p.get("fee_pct"))
                .and_then(|v| v.as_f64()),
            tvl: p.get("liquidity").and_then(|v| v.as_f64()),
            volume_24h: p.get("trade_volume_24h").and_then(|v| v.as_f64()),
            token_x: Some(SearchToken {
                symbol: p
                    .get("mint_x_symbol")
                    .or_else(|| p.get("token_x").and_then(|tx| tx.get("symbol")))
                    .and_then(|v| v.as_str())
                    .map(String::from),
                mint: p
                    .get("mint_x")
                    .or_else(|| p.get("token_x").and_then(|tx| tx.get("address")))
                    .and_then(|v| v.as_str())
                    .map(String::from),
            }),
            token_y: Some(SearchToken {
                symbol: p
                    .get("mint_y_symbol")
                    .or_else(|| p.get("token_y").and_then(|ty| ty.get("symbol")))
                    .and_then(|v| v.as_str())
                    .map(String::from),
                mint: p
                    .get("mint_y")
                    .or_else(|| p.get("token_y").and_then(|ty| ty.get("address")))
                    .and_then(|v| v.as_str())
                    .map(String::from),
            }),
        })
        .collect();

    let total = pools.len();
    Ok(SearchPoolsResult {
        query: query.to_string(),
        total,
        pools,
    })
}

/// Get all positions for any wallet (including non-owned).
///
/// Uses the DLMM program accounts with memcmp filter to discover positions.
/// Since Solana RPC calls are complex in Rust without a full SDK, this
/// uses the Meteora PnL API as an alternative.
pub async fn get_wallet_positions(wallet_address: &str) -> Result<WalletPositionsResult> {
    let client = make_client();

    // Use portfolio API to discover positions
    let portfolio_url = format!(
        "{}/portfolio/open?user={}",
        METEORA_DLMM_API, wallet_address,
    );

    let portfolio_resp = client
        .get(&portfolio_url)
        .send()
        .await
        .map_err(|e| anyhow!("Wallet positions API request failed: {}", e))?;

    if !portfolio_resp.status().is_success() {
        let status = portfolio_resp.status();
        let body = portfolio_resp.text().await.unwrap_or_default();
        return Ok(WalletPositionsResult {
            wallet: wallet_address.to_string(),
            total_positions: 0,
            positions: vec![],
            error: Some(format!("Wallet positions API error: {} {}", status, body)),
        });
    }

    let portfolio: PortfolioResponse = portfolio_resp
        .json()
        .await
        .map_err(|e| anyhow!("Failed to parse wallet positions response: {}", e))?;

    let pools = portfolio.pools.unwrap_or_default();
    let mut all_positions = Vec::new();

    for pool in &pools {
        let pool_addr = pool.pool_address.as_deref().unwrap_or("");
        let position_addresses = pool.list_positions.clone().unwrap_or_default();

        // Fetch PnL for this pool
        let pnl_url = format!(
            "{}/positions/{}/pnl?user={}&status=open&pageSize=100&page=1",
            METEORA_DLMM_API, pool_addr, wallet_address,
        );

        let pnl_map: HashMap<String, PositionPnlData> = match client.get(&pnl_url).send().await {
            Ok(resp) if resp.status().is_success() => resp
                .json::<PnlPoolResponse>()
                .await
                .map(|data| {
                    let positions = data.positions.unwrap_or_default();
                    let mut map = HashMap::new();
                    for p in positions {
                        let addr = p
                            .position_address
                            .as_deref()
                            .or(p.address.as_deref())
                            .or(p.position.as_deref())
                            .unwrap_or("")
                            .to_string();
                        if !addr.is_empty() {
                            map.insert(addr, p);
                        }
                    }
                    map
                })
                .unwrap_or_default(),
            _ => HashMap::new(),
        };

        for pos_addr in &position_addresses {
            let pnl = pnl_map.get(pos_addr);

            all_positions.push(PositionData {
                position: pos_addr.clone(),
                pool: pool_addr.to_string(),
                pair: None,
                base_mint: pool.token_x_mint.clone(),
                lower_bin: pnl.and_then(|p| p.lower_bin_id),
                upper_bin: pnl.and_then(|p| p.upper_bin_id),
                active_bin: pnl.and_then(|p| p.pool_active_bin_id),
                in_range: pnl.map(|p| !p.is_out_of_range.unwrap_or(false)),
                unclaimed_fees_usd: pnl.map(|p| {
                    let x = p
                        .unrealized_pnl
                        .as_ref()
                        .and_then(|u| u.unclaimed_fee_token_x.as_ref())
                        .and_then(|t| t.usd)
                        .unwrap_or(0.0);
                    let y = p
                        .unrealized_pnl
                        .as_ref()
                        .and_then(|u| u.unclaimed_fee_token_y.as_ref())
                        .and_then(|t| t.usd)
                        .unwrap_or(0.0);
                    round(x + y, 4)
                }),
                total_value_usd: pnl.map(|p| {
                    round(
                        p.unrealized_pnl
                            .as_ref()
                            .and_then(|u| u.balances)
                            .unwrap_or(0.0),
                        4,
                    )
                }),
                pnl_usd: pnl.map(|p| round(p.pnl_usd.unwrap_or(0.0), 4)),
                pnl_pct: pnl.and_then(|p| p.pnl_pct_change).map(|v| round(v, 2)),
                fee_per_tvl_24h: pnl.and_then(|p| p.fee_per_tvl_24h).map(|v| round(v, 2)),
                age_minutes: pnl.and_then(|p| {
                    p.created_at.map(|ts| {
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs_f64();
                        ((now - ts) / 60.0) as i64
                    })
                }),
            });
        }
    }

    let total = all_positions.len();
    Ok(WalletPositionsResult {
        wallet: wallet_address.to_string(),
        total_positions: total,
        positions: all_positions,
        error: None,
    })
}

/// Fetch pool metadata from the Meteora DLMM Data API.
///
/// Returns pool name, token symbols, and other metadata.
async fn get_pool_metadata(pool_address: &str) -> Option<PoolMetadata> {
    let client = make_client();
    let url = format!("{}/pools/{}", METEORA_DLMM_API, pool_address);

    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }

    resp.json::<PoolMetadata>().await.ok()
}

/// Aggregated closed-position history for one pool (for the portfolio view).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PoolHistory {
    pub pool: String,
    pub pool_name: String,
    pub pnl_usd: f64,
    pub deposit_usd: f64,
    pub withdraw_usd: f64,
    pub fees_usd: f64,
    pub closed_count: usize,
    pub win_count: usize,
}

/// Every pool the wallet has EVER held a position in (open + closed), straight
/// from Meteora's `/portfolio` endpoint — the same source as the official UI.
/// The portfolio summary must use this (not the bot's tracked state) so it
/// counts every position, including ones the bot never tracked (e.g. orphans
/// from restarts). Returns (pool_address, display_name) pairs.
pub async fn get_all_wallet_pools(wallet: &str) -> Vec<(String, String)> {
    let client = make_client();
    let url = format!("{}/portfolio?user={}", METEORA_DLMM_API, wallet);
    let resp = match client.get(&url).send().await {
        Ok(r) if r.status().is_success() => r,
        _ => return Vec::new(),
    };
    let val: serde_json::Value = match resp.json().await {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let pools = val
        .get("pools")
        .and_then(|p| p.as_array())
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for p in &pools {
        let addr = p
            .get("poolAddress")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if addr.is_empty() {
            continue;
        }
        // `tokenX` is the base-token symbol string (e.g. "Bepe").
        let name = p
            .get("tokenX")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| format!("{}-SOL", s))
            .unwrap_or_default();
        out.push((addr, name));
    }
    out
}

/// Fetch and aggregate a wallet's CLOSED positions for one pool from the Meteora
/// PnL API. Returns None if the pool has no closed positions for the wallet.
pub async fn get_pool_history(pool: &str, pool_name: &str, wallet: &str) -> Option<PoolHistory> {
    let client = make_client();
    let url = format!(
        "{}/positions/{}/pnl?user={}&status=closed&pageSize=100&page=1",
        METEORA_DLMM_API, pool, wallet,
    );
    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let data: PnlPoolResponse = resp.json().await.ok()?;
    let positions = data.positions.unwrap_or_default();
    if positions.is_empty() {
        return None;
    }
    let total_usd = |a: &Option<AllTimeAmounts>| {
        a.as_ref()
            .and_then(|x| x.total.as_ref())
            .and_then(|t| t.usd)
            .unwrap_or(0.0)
    };
    let mut history = PoolHistory {
        pool: pool.to_string(),
        pool_name: pool_name.to_string(),
        ..Default::default()
    };
    for pos in &positions {
        let pnl = pos.pnl_usd.unwrap_or(0.0);
        history.pnl_usd += pnl;
        history.deposit_usd += total_usd(&pos.all_time_deposits);
        history.withdraw_usd += total_usd(&pos.all_time_withdrawals);
        history.fees_usd += total_usd(&pos.all_time_fees);
        history.closed_count += 1;
        if pnl > 0.0 {
            history.win_count += 1;
        }
    }
    Some(history)
}

/// Sum a pool's CURRENTLY-OPEN positions' unrealized PnL (USD) for the wallet,
/// from Meteora's PnL API (status=open). Mirrors `get_pool_history` but for the
/// live side, so the portfolio headline can match Meteora's realtime total
/// (closed realized + open unrealized) instead of closed-only. Returns 0.0 on
/// any API/parse failure (degrade gracefully).
pub async fn get_pool_open_pnl(pool: &str, wallet: &str) -> f64 {
    let client = make_client();
    let url = format!(
        "{}/positions/{}/pnl?user={}&status=open&pageSize=100&page=1",
        METEORA_DLMM_API, pool, wallet,
    );
    let Ok(resp) = client.get(&url).send().await else {
        return 0.0;
    };
    if !resp.status().is_success() {
        return 0.0;
    }
    let Ok(data) = resp.json::<PnlPoolResponse>().await else {
        return 0.0;
    };
    data.positions
        .unwrap_or_default()
        .iter()
        .filter_map(|p| p.pnl_usd)
        .sum()
}

/// Best-effort fetch of a pool's display name (e.g. "drooling-SOL").
pub async fn get_pool_name(pool_address: &str) -> Option<String> {
    get_pool_metadata(pool_address)
        .await
        .and_then(|meta| meta.name)
        .filter(|name| !name.is_empty())
}

/// Best-effort fetch of a token's icon URL (the same IPFS image Meteora shows),
/// via the pool-discovery search API keyed by mint. Returns None on any miss.
pub async fn get_token_icon(mint: &str) -> Option<String> {
    let client = make_client();
    let url = format!("{}/pools?query={}&limit=1", METEORA_POOL_DISCOVERY_API, mint);
    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let value: serde_json::Value = resp.json().await.ok()?;
    for pool in value.get("data")?.as_array()? {
        for key in ["token_x", "token_y"] {
            let token = match pool.get(key) {
                Some(token) => token,
                None => continue,
            };
            if token.get("address").and_then(|a| a.as_str()) == Some(mint) {
                if let Some(icon) = token.get("icon").and_then(|i| i.as_str()) {
                    if !icon.is_empty() {
                        return Some(icon.to_string());
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_based_bins_scales_with_bin_step() {
        // min 15, max 50 (capped at 69), target 40% downside.
        let cfg = crate::config::types::StrategyConfig {
            min_bins_below: 15,
            max_bins_below: 50,
            min_safe_bins_below: 35,
            target_downside_pct: 0.40,
        };

        // bin_step 100 (1%): 40% / 1% = 40 bins.
        assert_eq!(coverage_based_bins_below(Some(100), &cfg), 40);
        // bin_step 250 (2.5%): 40% / 2.5% = 16 bins.
        assert_eq!(coverage_based_bins_below(Some(250), &cfg), 16);
        // bin_step 20 (0.2%): 40% / 0.2% = 200 bins -> clamped to max 50.
        assert_eq!(coverage_based_bins_below(Some(20), &cfg), 50);
        // bin_step 1000 (10%): 40% / 10% = 4 bins -> clamped up to min 15.
        assert_eq!(coverage_based_bins_below(Some(1000), &cfg), 15);
        // unknown bin_step -> falls back to DEFAULT_BINS_BELOW, clamped.
        assert_eq!(
            coverage_based_bins_below(None, &cfg),
            DEFAULT_BINS_BELOW.clamp(15, 50)
        );
    }

    struct EnvGuard {
        saved: Vec<(&'static str, Option<String>)>,
    }

    impl EnvGuard {
        fn clear(keys: &'static [&'static str]) -> Self {
            let saved = keys
                .iter()
                .map(|key| (*key, std::env::var(key).ok()))
                .collect();
            for key in keys {
                std::env::remove_var(key);
            }
            Self { saved }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (key, value) in &self.saved {
                match value {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
        }
    }

    #[tokio::test]
    async fn deploy_close_and_claim_respect_config_dry_run() {
        let config = Config {
            dry_run: true,
            ..Default::default()
        };
        let pool = "11111111111111111111111111111111";
        let position = "22222222222222222222222222222222";

        let deploy = deploy_position(pool, 0.5, Some(35), Some(0), Some("bid_ask"), &config)
            .await
            .expect("dry-run deploy should not error");
        assert!(!deploy.success);
        assert_eq!(deploy.pool.as_deref(), Some(pool));
        assert!(deploy
            .note
            .as_deref()
            .unwrap_or_default()
            .contains("DRY RUN"));
        let safety_checks = deploy.safety_checks.as_ref().expect("safety checks");
        assert!(safety_checks.contains(&"single_side_sol_only".to_string()));
        assert!(safety_checks.contains(&"native_path_does_not_initialize_bin_arrays".to_string()));
        // 35 bins is within the native path's limit, so the wide-range note must
        // NOT appear — callers should not see a normal deploy as rejected.
        assert!(!safety_checks
            .contains(&"wide_range_rejected_until_extended_position_path_exists".to_string()));
        assert_eq!(deploy.wide_range, Some(false));

        let close = close_position(position, Some("test dry-run"), &config)
            .await
            .expect("dry-run close should not error");
        assert!(!close.success);
        assert_eq!(close.position.as_deref(), Some(position));
        assert_eq!(
            close.error.as_deref(),
            Some("DRY RUN — no transaction sent")
        );

        let claim = claim_fees(position, &config)
            .await
            .expect("dry-run claim should not error");
        assert!(!claim.success);
        assert_eq!(claim.position.as_deref(), Some(position));
        assert_eq!(
            claim.error.as_deref(),
            Some("DRY RUN — no transaction sent")
        );
    }

    #[tokio::test]
    async fn claim_live_path_uses_native_meteora_before_js_cli() {
        let _guard = EnvGuard::clear(&["WALLET_PRIVATE_KEY", "MERIDIAN_WALLET_PRIVATE_KEY"]);
        let position = "22222222222222222222222222222222";
        let config = Config {
            dry_run: false,
            ..Default::default()
        };

        let claim = claim_fees(position, &config)
            .await
            .expect("native claim errors should be returned as ClaimResult");

        assert!(!claim.success);
        assert_eq!(claim.position.as_deref(), Some(position));
        assert!(
            claim
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("WALLET_PRIVATE_KEY"),
            "expected missing wallet error, got {:?}",
            claim.error
        );
    }

    #[tokio::test]
    async fn close_live_path_uses_native_meteora_before_js_cli() {
        let _guard = EnvGuard::clear(&["WALLET_PRIVATE_KEY", "MERIDIAN_WALLET_PRIVATE_KEY"]);
        let position = "22222222222222222222222222222222";
        let config = Config {
            dry_run: false,
            ..Default::default()
        };

        let close = close_position(position, Some("test native close"), &config)
            .await
            .expect("native close errors should be returned as CloseResult");

        assert!(!close.success);
        assert_eq!(close.position.as_deref(), Some(position));
        assert!(
            close
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("WALLET_PRIVATE_KEY"),
            "expected missing wallet error, got {:?}",
            close.error
        );
    }

    #[tokio::test]
    async fn deploy_live_path_uses_native_meteora_before_js_cli() {
        let _guard = EnvGuard::clear(&[
            "DRY_RUN",
            "WALLET_PRIVATE_KEY",
            "MERIDIAN_WALLET_PRIVATE_KEY",
        ]);
        let pool = "22222222222222222222222222222222";
        let config = Config {
            dry_run: false,
            ..Default::default()
        };

        let deploy = deploy_position(pool, 0.25, Some(35), Some(0), Some("spot"), &config)
            .await
            .expect("native deploy errors should be returned as DeployResult");

        assert!(!deploy.success);
        assert_eq!(deploy.pool.as_deref(), Some(pool));
        assert!(
            deploy
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("WALLET_PRIVATE_KEY"),
            "expected missing wallet error, got {:?}",
            deploy.error
        );
    }

    // ─── Range-width gate (bins_below) ───────────────────────────
    // The gate used to validate `args["bins_below"]`, which the deploy path
    // discards on purpose — so it judged a defaulted 20 while the position
    // would have been built from 32-50, and every deploy died there. These
    // pin the decision to the number the position is actually built from.

    fn strategy_cfg() -> crate::config::types::StrategyConfig {
        crate::config::types::StrategyConfig {
            min_bins_below: 15,
            max_bins_below: 50,
            min_safe_bins_below: 35,
            target_downside_pct: 0.40,
        }
    }

    #[test]
    fn bins_below_gate_passes_bin_step_80() {
        assert_eq!(
            bins_below_gate(Some(80), &strategy_cfg()),
            BinsBelowGate::Pass { bins_below: 50 }
        );
    }

    #[test]
    fn bins_below_gate_passes_bin_step_100() {
        assert_eq!(
            bins_below_gate(Some(100), &strategy_cfg()),
            BinsBelowGate::Pass { bins_below: 40 }
        );
    }

    #[test]
    fn bins_below_gate_rejects_bin_step_125() {
        // 0.40 / 0.0125 = 32 bins, under the operator's floor of 35. Kept as a
        // rejection on purpose: the floor is not lowered to let more pools in.
        assert_eq!(
            bins_below_gate(Some(125), &strategy_cfg()),
            BinsBelowGate::Reject {
                bins_below: 32,
                min_required: 35
            }
        );
    }

    #[test]
    fn bins_below_gate_fails_closed_when_bin_step_unreadable() {
        assert_eq!(bins_below_gate(None, &strategy_cfg()), BinsBelowGate::Unverified);
        assert_eq!(bins_below_gate(Some(0), &strategy_cfg()), BinsBelowGate::Unverified);
    }

    #[test]
    fn bins_below_gate_ignores_agent_supplied_values() {
        // The agent's number is not an input to the gate at all — a narrow 5 and
        // an absurd 999 cannot move the decision, because neither can reach it.
        let cfg = strategy_cfg();
        let decided = bins_below_gate(Some(100), &cfg);
        for agent_claim in [5_i64, 999_i64] {
            assert_eq!(
                decided,
                bins_below_gate(Some(100), &cfg),
                "agent value {agent_claim} must not change the gate"
            );
        }
        assert_eq!(decided, BinsBelowGate::Pass { bins_below: 40 });
    }

    #[test]
    fn validated_bins_below_equals_the_value_the_position_is_built_from() {
        // The invariant: what the gate approves is what deploy_position uses.
        let cfg = strategy_cfg();
        for step in [80_u32, 100, 125, 20, 1000] {
            let deploy_value = coverage_based_bins_below(Some(step), &cfg);
            match bins_below_gate(Some(step), &cfg) {
                BinsBelowGate::Pass { bins_below } | BinsBelowGate::Reject { bins_below, .. } => {
                    assert_eq!(
                        bins_below, deploy_value,
                        "gate and deploy disagree at bin_step {step}"
                    );
                }
                BinsBelowGate::Unverified => panic!("bin_step {step} should be readable"),
            }
        }
    }

    fn meta_with(extra: Vec<(&str, serde_json::Value)>) -> PoolMetadata {
        PoolMetadata {
            address: None,
            name: None,
            token_x: None,
            token_y: None,
            extra: extra
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        }
    }

    #[test]
    fn bin_step_from_meta_reads_both_shapes() {
        // datapi nests bin_step under pool_config; older shapes put it on top.
        assert_eq!(
            bin_step_from_meta(&meta_with(vec![("bin_step", serde_json::json!(100))])),
            Some(100)
        );
        assert_eq!(
            bin_step_from_meta(&meta_with(vec![(
                "pool_config",
                serde_json::json!({"bin_step": 125})
            )])),
            Some(125)
        );
        assert_eq!(bin_step_from_meta(&meta_with(vec![])), None);
    }

    // ─── Worst-case exit size (one-side lower) ───────────────────
    // A single-side lower deploy opens holding only SOL and converts to the
    // base token as price falls through its bins. The exit sells that token,
    // so the exit quote has to be sized against it, not against the SOL.

    fn spot_cfg() -> crate::config::types::StrategyConfig {
        crate::config::types::StrategyConfig {
            min_bins_below: 15,
            max_bins_below: 50,
            min_safe_bins_below: 35,
            target_downside_pct: 0.40,
        }
    }

    #[test]
    fn worst_case_tokens_for_each_configured_bin_step() {
        let y = 0.7877_f64;
        let price = 0.001_f64;
        let naive = y / price;

        for (bin_step, bins) in [(80u32, 50i64), (100, 40), (125, 32)] {
            let tokens = worst_case_token_amount(y, price, Some(bin_step), bins, "spot")
                .expect("spot sizing must resolve");
            let multiple = tokens / naive;
            assert!(
                (1.22..1.24).contains(&multiple),
                "bin_step {bin_step}: expected ~1.23x spot, got {multiple}"
            );
            assert!(
                tokens > naive,
                "bin_step {bin_step}: buying down the range must yield MORE tokens than spot"
            );
        }
        // Sanity: the configured steps all target the same coverage, so the
        // multiplier barely moves between them.
        assert_eq!(coverage_based_bins_below(Some(100), &spot_cfg()), 40);
    }

    #[test]
    fn worst_case_tokens_agree_with_price_range_bottom() {
        // The formula's per-bin price must be the same geometric form
        // estimate_price_range() uses, or the two would describe different ranges.
        let (active_bin, bins) = (1000_i32, 40_i64);
        let price = 0.001_f64;
        let range = estimate_price_range(
            price,
            active_bin,
            active_bin - bins as i32,
            active_bin,
            Some(100),
        )
        .expect("range");
        let ratio: f64 = 1.0 + 100.0 / 10_000.0;
        assert!((range.min - price * ratio.powi(-(bins as i32))).abs() < 1e-12);

        // Every token is bought between the bottom price and spot, so the
        // total must sit between the two extremes.
        let tokens = worst_case_token_amount(1.0, price, Some(100), bins, "spot").unwrap();
        assert!(tokens > 1.0 / price, "must exceed buying it all at spot");
        assert!(
            tokens < 1.0 / range.min,
            "cannot exceed buying it all at the bottom bin"
        );
    }

    #[test]
    fn worst_case_tokens_supports_spot_only() {
        assert_eq!(exit_sizing_for_strategy("spot"), ExitSizing::Uniform);
        assert_eq!(
            exit_sizing_for_strategy("spot_imbalanced"),
            ExitSizing::Uniform
        );
        // Curve and bid-ask front/back-load the deposit; the uniform sum would
        // misstate the token count, so they are refused rather than guessed.
        for other in ["curve", "bid_ask", "bidask", "curve_imbalanced"] {
            assert_eq!(
                exit_sizing_for_strategy(other),
                ExitSizing::Unsupported,
                "{other} must not be silently treated as spot"
            );
            assert_eq!(
                worst_case_token_amount(1.0, 0.001, Some(100), 40, other),
                None,
                "{other} must not produce a spot-shaped size"
            );
        }
    }

    #[test]
    fn worst_case_tokens_refuses_unusable_inputs() {
        assert_eq!(worst_case_token_amount(1.0, 0.001, None, 40, "spot"), None);
        assert_eq!(
            worst_case_token_amount(1.0, 0.001, Some(0), 40, "spot"),
            None
        );
        assert_eq!(
            worst_case_token_amount(1.0, 0.0, Some(100), 40, "spot"),
            None
        );
        assert_eq!(
            worst_case_token_amount(0.0, 0.001, Some(100), 40, "spot"),
            None
        );
        assert_eq!(
            worst_case_token_amount(1.0, 0.001, Some(100), -1, "spot"),
            None
        );
        // Zero bins below is a degenerate but valid single-bin deposit.
        let single = worst_case_token_amount(1.0, 0.001, Some(100), 0, "spot").unwrap();
        assert!((single - 1000.0).abs() < 1e-6, "got {single}");
    }

    // ─── Active bin ──────────────────────────────────────────────
    // get_active_bin used to read `active_bin` / `active_bin_price` from the
    // pool-discovery API. Neither field exists there, so it returned
    // `bin_id 0, price 0.0` for every pool — a bin sitting at price 1.0.

    #[test]
    fn canonical_bin_price_matches_estimate_price_range() {
        // The crate's bin math and this module's relative range form have to
        // describe the same curve, or a reported range would not line up with
        // the bin the position actually opens at.
        use wp_solana_meteora_dlmm_client::math::price;

        for (active_id, bin_step) in [(-372_i32, 100_u16), (-447, 100), (-1000, 80), (250, 125)] {
            let q64 = price::get_price_from_id(active_id, bin_step).expect("canonical price");
            let here = price::q64_64_price_to_decimal(q64);

            let q64_below =
                price::get_price_from_id(active_id - 40, bin_step).expect("canonical price");
            let canonical_below = price::q64_64_price_to_decimal(q64_below);

            let range = estimate_price_range(
                here,
                active_id,
                active_id - 40,
                active_id,
                Some(bin_step as u32),
            )
            .expect("range");

            let drift = (range.min - canonical_below).abs() / canonical_below;
            assert!(
                drift < 1e-9,
                "bin {active_id} step {bin_step}: estimate_price_range gave {} vs canonical {}",
                range.min,
                canonical_below
            );
        }
    }

    #[test]
    fn canonical_bin_price_round_trips_through_price_and_back() {
        use wp_solana_meteora_dlmm_client::math::price;
        use wp_solana_meteora_dlmm_client::math::u64xu64::Rounding;

        for (active_id, bin_step) in [(-372_i32, 100_u16), (-447, 100), (-1000, 80), (250, 125)] {
            let q64 = price::get_price_from_id(active_id, bin_step).expect("canonical price");
            let per_lamport = price::q64_64_price_to_decimal(q64);
            let back = price::get_id_from_price(per_lamport, bin_step, Rounding::Down)
                .expect("canonical id");
            assert!(
                (back - active_id).abs() <= 1,
                "round trip moved bin {active_id} -> {back} at step {bin_step}"
            );
        }
    }

    #[test]
    fn per_lamport_to_per_token_applies_the_decimal_gap() {
        // Feeding a per-token price into per-lamport math (or the reverse) is a
        // 10^(quote-base) error: for 6/9 decimals that is 1000x, which lands
        // ~694 bins away at bin_step 100.
        use wp_solana_meteora_dlmm_client::math::price;

        let per_lamport = 0.0246857_f64;
        let per_token = price::price_per_lamport_to_price_per_token(per_lamport, 6, 9);
        let expected = per_lamport * 10f64.powi(6 - 9);
        assert!(
            (per_token - expected).abs() / expected < 1e-9,
            "got {per_token}, expected {expected}"
        );
        assert!(per_token > 0.0);
    }

    #[test]
    fn negative_active_ids_are_supported() {
        // Every SOL-quoted meme pool sits far below bin 0; -372 and -447 are
        // real values read from chain.
        use wp_solana_meteora_dlmm_client::math::price;
        for active_id in [-372_i32, -447, -1064] {
            let q64 = price::get_price_from_id(active_id, 100).expect("canonical price");
            let decimal = price::q64_64_price_to_decimal(q64);
            assert!(
                decimal > 0.0 && decimal < 1.0,
                "bin {active_id} -> {decimal}"
            );
        }
    }

    #[test]
    fn bin_zero_is_price_one_which_is_why_the_old_default_was_wrong() {
        // Documents the failure mode: the old unwrap_or(0) reported a pool as
        // trading at 1.0 SOL per token regardless of its real price.
        use wp_solana_meteora_dlmm_client::math::price;
        let q64 = price::get_price_from_id(0, 100).expect("canonical price");
        let decimal = price::q64_64_price_to_decimal(q64);
        assert!(
            (decimal - 1.0).abs() < 1e-9,
            "bin 0 should price at 1.0, got {decimal}"
        );
    }

    // Live check. Ignored by default so the suite stays offline; run with
    // `cargo test -- --ignored`.
    //
    // Deliberately NOT pinned to a fixed bin id: the active bin tracks the
    // market and moved 16 bins on one of these pools within a day, so a
    // hardcoded expectation would fail for the wrong reason. Instead the bin we
    // report is cross-checked against `current_price` from the pool-discovery
    // API — an independent read of the same pool state.
    //
    // The tolerance still catches both bugs this replaced: a defaulted bin 0
    // prices at 1.0 (off by hundreds of bins), and feeding a per-token price
    // into per-lamport math is a 10^(quote-base) error, ~694 bins at step 100.
    #[tokio::test]
    #[ignore = "hits RPC + Meteora API"]
    async fn live_active_bin_agrees_with_pool_price() {
        let config = Config::default();
        for pool in [
            "GEtYZjqMKnQdjFNTkfUf8m5PG3hVCSoz58i7mV7gk3vC",
            "5pgJo5izARVfbXWS8P1dEjNstpsamEjTS5N1oZqNv8Ao",
        ] {
            let bin = get_active_bin(&config, pool).await.expect("active bin");

            assert!(bin.bin_id != 0, "pool {pool} reported the defaulted bin 0");
            assert!(bin.price > 0.0, "pool {pool} reported a non-positive price");
            assert!(
                bin.price_per_lamport.is_some(),
                "pool {pool} lost the canonical per-lamport price"
            );

            let meta = get_pool_metadata(pool).await.expect("pool metadata");
            let current_price = meta
                .extra
                .get("current_price")
                .and_then(|v| v.as_f64())
                .expect("current_price");

            // Adjacent bins are 1% apart at bin_step 100, so a few percent of
            // slack absorbs normal drift between the two reads while still
            // failing hard on an order-of-magnitude mistake.
            let drift = (bin.price / current_price - 1.0).abs();
            assert!(
                drift < 0.10,
                "pool {pool}: reported price {} is {:.1}% away from current_price {}",
                bin.price,
                drift * 100.0,
                current_price
            );
        }
    }
}
