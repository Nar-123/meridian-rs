use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use solana_sdk::signature::{Keypair, Signature};
use solana_sdk::signer::Signer;
use solana_sdk::transaction::{Transaction, VersionedTransaction};

use crate::config::Config;

/// Wrapped SOL mint address (canonical).
pub const SOL_MINT: &str = "So11111111111111111111111111111111111111112";

/// Default Jupiter API key for swaps.
const DEFAULT_JUPITER_API_KEY: &str = "b15d42e9-e0e4-4f90-a424-ae41ceeaa382";

/// Jupiter Price API v3 base URL.
const JUPITER_PRICE_API: &str = "https://api.jup.ag/price/v3";

/// Jupiter Swap V2 API base URL.
const JUPITER_SWAP_V2_API: &str = "https://api.jup.ag/swap/v2";

/// Default referral account (configurable via config.jupiter.referralAccount).
const DEFAULT_REFERRAL_ACCOUNT: &str = "";

pub fn load_keypair_from_secret(secret: &str) -> Result<Keypair> {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        anyhow::bail!("wallet private key is empty");
    }

    // Support referencing a Solana CLI keypair by FILE PATH (e.g. id.json).
    // Safer than pasting the raw secret into env — the key is read at runtime
    // and never echoed. Detected when the value isn't itself a JSON array and
    // points to an existing file (use forward slashes on Windows so the path
    // survives .env parsing).
    let source = if !trimmed.starts_with('[') && std::path::Path::new(trimmed).is_file() {
        std::fs::read_to_string(trimmed)
            .map_err(|e| anyhow!("failed to read keypair file {}: {}", trimmed, e))?
            .trim()
            .to_string()
    } else {
        trimmed.to_string()
    };
    let source = source.as_str();

    let bytes = if source.starts_with('[') {
        serde_json::from_str::<Vec<u8>>(source)
            .map_err(|e| anyhow!("failed to parse wallet keypair JSON array: {}", e))?
    } else {
        bs58::decode(source)
            .into_vec()
            .map_err(|e| anyhow!("failed to decode wallet private key as base58: {}", e))?
    };

    if bytes.len() != 64 {
        anyhow::bail!(
            "wallet private key must decode to 64 bytes, got {} bytes",
            bytes.len()
        );
    }

    Keypair::try_from(bytes.as_slice())
        .map_err(|e| anyhow!("invalid wallet private key bytes: {}", e))
}

pub fn load_keypair_from_env() -> Result<Keypair> {
    let secret = ["WALLET_PRIVATE_KEY", "MERIDIAN_WALLET_PRIVATE_KEY"]
        .iter()
        .find_map(|key| {
            std::env::var(key)
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .ok_or_else(|| anyhow!("WALLET_PRIVATE_KEY is not set"))?;

    load_keypair_from_secret(&secret)
}

pub fn sign_message(keypair: &Keypair, message: &[u8]) -> Signature {
    keypair.sign_message(message)
}

fn sign_versioned_transaction(
    unsigned: VersionedTransaction,
    keypair: &Keypair,
) -> Result<VersionedTransaction> {
    VersionedTransaction::try_new(unsigned.message, &[keypair])
        .map_err(|e| anyhow!("failed to sign versioned transaction: {}", e))
}

fn sign_legacy_transaction(mut unsigned: Transaction, keypair: &Keypair) -> Result<Transaction> {
    let recent_blockhash = unsigned.message.recent_blockhash;
    unsigned
        .try_partial_sign(&[keypair], recent_blockhash)
        .map_err(|e| anyhow!("failed to sign legacy transaction: {}", e))?;
    Ok(unsigned)
}

pub fn sign_serialized_transaction_base64(
    unsigned_transaction: &str,
    keypair: &Keypair,
) -> Result<String> {
    let transaction_bytes = BASE64_STANDARD
        .decode(unsigned_transaction.trim())
        .map_err(|e| anyhow!("failed to decode transaction as base64: {}", e))?;

    if let Ok(unsigned) = bincode::deserialize::<VersionedTransaction>(&transaction_bytes) {
        let signed = sign_versioned_transaction(unsigned, keypair)?;
        let signed_bytes = bincode::serialize(&signed)
            .map_err(|e| anyhow!("failed to serialize signed versioned transaction: {}", e))?;
        return Ok(BASE64_STANDARD.encode(signed_bytes));
    }

    let unsigned: Transaction = bincode::deserialize(&transaction_bytes)
        .map_err(|e| anyhow!("failed to deserialize transaction: {}", e))?;
    let signed = sign_legacy_transaction(unsigned, keypair)?;
    let signed_bytes = bincode::serialize(&signed)
        .map_err(|e| anyhow!("failed to serialize signed legacy transaction: {}", e))?;

    Ok(BASE64_STANDARD.encode(signed_bytes))
}

pub fn sign_transaction_base64(unsigned_transaction: &str, keypair: &Keypair) -> Result<String> {
    sign_serialized_transaction_base64(unsigned_transaction, keypair)
}

// ─── Response types ──────────────────────────────────────────────

/// Token balance entry from Helius.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeliusBalanceEntry {
    pub mint: Option<String>,
    pub symbol: Option<String>,
    pub balance: Option<f64>,
    pub price_per_token: Option<f64>,
    pub usd_value: Option<f64>,
    #[serde(flatten)]
    pub extra: std::collections::HashMap<String, serde_json::Value>,
}

/// Helius wallet balances API response.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeliusBalancesResponse {
    pub balances: Option<Vec<HeliusBalanceEntry>>,
    pub total_usd_value: Option<f64>,
    #[serde(flatten)]
    pub extra: std::collections::HashMap<String, serde_json::Value>,
}

/// Wallet balances result returned to the LLM.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalletBalances {
    pub wallet: Option<String>,
    pub sol: f64,
    pub sol_price: f64,
    pub sol_usd: f64,
    pub usdc: f64,
    pub tokens: Vec<TokenBalance>,
    pub total_usd: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Single token balance entry for LLM output.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenBalance {
    pub mint: String,
    pub symbol: String,
    pub balance: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usd: Option<f64>,
}

/// Jupiter price API response for a single token.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JupiterPriceResponse {
    #[serde(flatten)]
    pub data: std::collections::HashMap<String, JupiterPriceEntry>,
}

/// Jupiter price entry for a token.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JupiterPriceEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub price: String,
}

/// Jupiter Swap V2 order request.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JupiterOrderRequest {
    pub input_mint: String,
    pub output_mint: String,
    pub amount: String,
    pub taker: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub referral_account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub referral_fee: Option<u32>,
}

/// Jupiter Swap V2 order response.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JupiterOrderResponse {
    pub transaction: Option<String>,
    pub request_id: Option<String>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub fee_bps: Option<u32>,
    pub fee_mint: Option<String>,
    #[serde(flatten)]
    pub extra: std::collections::HashMap<String, serde_json::Value>,
}

/// Jupiter Swap V2 execute request.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JupiterExecuteRequest {
    pub signed_transaction: String,
    pub request_id: String,
}

/// Swap result returned to the LLM.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwapResult {
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tx: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_mint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_mint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount_in: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount_out: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub referral_account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub referral_fee_bps_requested: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fee_bps_applied: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

// ─── Helpers ─────────────────────────────────────────────────────

/// Normalize any SOL-like address to the canonical wrapped SOL mint.
///
/// Collapses "SOL", "native", "So1...", and any So1-prefixed address
/// that is not already the canonical wrapped SOL mint.
pub fn normalize_mint(mint: &str) -> String {
    if mint.is_empty() {
        return mint.to_string();
    }
    // Direct match on common aliases
    if mint.eq_ignore_ascii_case("SOL") || mint == "native" {
        return SOL_MINT.to_string();
    }
    // Match pure "So1..." patterns (all So1 characters)
    if mint.chars().all(|c| c == 'S' || c == 'o' || c == '1') && mint.starts_with("So1") {
        return SOL_MINT.to_string();
    }
    // Match any So1-prefixed address that's not the canonical one
    if mint.len() >= 32 && mint.len() <= 44 && mint.starts_with("So1") && mint != SOL_MINT {
        return SOL_MINT.to_string();
    }
    mint.to_string()
}

/// Round a number to `decimals` decimal places.
fn round(val: f64, decimals: u32) -> f64 {
    let factor = 10f64.powi(decimals as i32);
    (val * factor).round() / factor
}

/// Safe parse: returns 0.0 if value cannot be parsed.
fn safe_f64(val: &serde_json::Value) -> f64 {
    val.as_f64().unwrap_or(0.0)
}

/// Get the Jupiter API key from config or fallback.
///
/// Same empty-but-present trap as the LLM credential lookups: `.env.example`
/// ships `JUPITER_API_KEY=` blank, and `std::env::var` returns `Ok("")` for
/// that (not `Err`), so the old `.or_else` never reached `DEFAULT_JUPITER_API_KEY`
/// — every deploy sent Jupiter requests with no `x-api-key` header at all
/// (every call site here guards with `if !jupiter_api_key.is_empty()`),
/// hitting the fully public rate limit instead of the shared default key's.
fn get_jupiter_api_key(config: &Config) -> String {
    config
        .jupiter
        .api_key
        .clone()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            std::env::var("JUPITER_API_KEY")
                .ok()
                .filter(|v| !v.trim().is_empty())
        })
        .unwrap_or_else(|| DEFAULT_JUPITER_API_KEY.to_string())
}

/// Get referral params from config.
fn get_referral_params(config: &Config) -> Option<(String, u32)> {
    let account = config
        .jupiter
        .referral_account
        .clone()
        .or_else(|| std::env::var("JUPITER_REFERRAL_ACCOUNT").ok())
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            if DEFAULT_REFERRAL_ACCOUNT.is_empty() {
                None
            } else {
                Some(DEFAULT_REFERRAL_ACCOUNT.to_string())
            }
        })?;
    let referral_fee_bps = std::env::var("JUPITER_REFERRAL_FEE_BPS")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(config.jupiter.referral_fee_bps);

    if !(50..=255).contains(&referral_fee_bps) {
        return None;
    }
    Some((account, referral_fee_bps))
}

// ─── Public API ──────────────────────────────────────────────────

/// Minimal Solana JSON-RPC POST helper. Returns the parsed `result` value, or
/// `None` on transport/parse failure.
async fn rpc_call(
    client: &reqwest::Client,
    rpc_url: &str,
    method: &str,
    params: serde_json::Value,
) -> Option<serde_json::Value> {
    let resp = client
        .post(rpc_url)
        .timeout(std::time::Duration::from_secs(15))
        .json(&serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": method, "params": params,
        }))
        .send()
        .await
        .ok()?
        .json::<serde_json::Value>()
        .await
        .ok()?;
    resp.get("result").cloned()
}

const USDC_MINT: &str = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";
const SPL_TOKEN_PROGRAM: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
/// Token-2022 program. Most pump.fun / launch tokens the bot LPs are minted here,
/// NOT the classic SPL program — enumerate both or they're invisible.
const TOKEN_2022_PROGRAM: &str = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";

/// Get wallet balances (SOL + SPL tokens) via Solana RPC.
///
/// Uses `getBalance` for SOL and `getTokenAccountsByOwner` for SPL tokens. The
/// legacy `api.helius.xyz/v1/wallet` endpoint is deprecated, so the RPC URL is
/// expected to carry its own auth (e.g. Helius `?api-key=`). SOL price is a
/// best-effort Jupiter lookup; per-token USD values are not resolved here.
pub async fn get_wallet_balances(
    rpc_url: &str,
    pubkey: &str,
    _helius_api_key: &str,
) -> Result<WalletBalances> {
    let client = reqwest::Client::new();
    let rpc = if rpc_url.is_empty() {
        "https://api.mainnet-beta.solana.com"
    } else {
        rpc_url
    };

    // ── SOL balance (lamports) ───────────────────────────────────
    // A failed getBalance must not read as "wallet is empty": that reading fed
    // straight into the deploy gate and turned a transient RPC 429 into a false
    // "Not enough SOL (0.00)" that silently skipped every deploy for hours while
    // the wallet held real funds. Propagate the failure instead of a fake zero.
    let Some(sol_result) = rpc_call(&client, rpc, "getBalance", serde_json::json!([pubkey])).await
    else {
        anyhow::bail!("RPC getBalance request failed");
    };
    let lamports = sol_result
        .get("value")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let sol_balance = lamports as f64 / 1_000_000_000.0;

    // ── SPL token accounts ───────────────────────────────────────
    let mut tokens: Vec<TokenBalance> = vec![];
    let mut usdc_balance = 0.0;
    // Enumerate BOTH token programs — classic SPL and Token-2022. Most
    // pump.fun/launch tokens the bot LPs are Token-2022; querying only the
    // classic program left them invisible (balance undercount + dust-sweep blind).
    for program in [SPL_TOKEN_PROGRAM, TOKEN_2022_PROGRAM] {
        let token_result = rpc_call(
            &client,
            rpc,
            "getTokenAccountsByOwner",
            serde_json::json!([
                pubkey,
                { "programId": program },
                { "encoding": "jsonParsed" }
            ]),
        )
        .await;
        let Some(accounts) = token_result
            .as_ref()
            .and_then(|r| r.get("value"))
            .and_then(serde_json::Value::as_array)
        else {
            continue;
        };
        for acc in accounts {
            let info = &acc["account"]["data"]["parsed"]["info"];
            let mint = info["mint"].as_str().unwrap_or("").to_string();
            // Some RPCs return uiAmount: null with the value only in
            // uiAmountString — fall back so tokens aren't silently skipped.
            let amount = info["tokenAmount"]["uiAmount"]
                .as_f64()
                .or_else(|| {
                    info["tokenAmount"]["uiAmountString"]
                        .as_str()
                        .and_then(|s| s.parse::<f64>().ok())
                })
                .unwrap_or(0.0);
            if mint.is_empty() || amount <= 0.0 {
                continue;
            }
            if mint == USDC_MINT {
                usdc_balance = amount;
            }
            let symbol = mint.chars().take(8).collect::<String>();
            tokens.push(TokenBalance {
                mint,
                symbol,
                balance: amount,
                usd: None,
            });
        }
    }

    // ── SOL price (best-effort) ──────────────────────────────────
    let sol_price = get_sol_price().await.unwrap_or(0.0);
    let sol_usd = sol_balance * sol_price;

    Ok(WalletBalances {
        wallet: Some(pubkey.to_string()),
        sol: round(sol_balance, 6),
        sol_price: round(sol_price, 2),
        sol_usd: round(sol_usd, 2),
        usdc: round(usdc_balance, 2),
        tokens,
        total_usd: round(sol_usd + usdc_balance, 2),
        error: None,
    })
}

/// Get the current SOL price via Jupiter Price API.
///
/// Calls `https://api.jup.ag/price/v3/{SOL_MINT}` and returns the price in USD.
pub async fn get_sol_price() -> Result<f64> {
    let client = reqwest::Client::new();
    let url = format!("{}/{}", JUPITER_PRICE_API, SOL_MINT);

    let resp = client
        .get(&url)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| anyhow!("Jupiter price API request failed: {}", e))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(anyhow!("Jupiter price API error: {} {}", status, body));
    }

    let data: JupiterPriceResponse = resp
        .json()
        .await
        .map_err(|e| anyhow!("Failed to parse Jupiter price response: {}", e))?;

    if let Some(entry) = data.data.get(SOL_MINT) {
        let price: f64 = entry
            .price
            .parse()
            .map_err(|_| anyhow!("Failed to parse SOL price: {}", entry.price))?;
        Ok(price)
    } else {
        Err(anyhow!("SOL not found in Jupiter price response"))
    }
}

/// Swap tokens via Jupiter Swap V2 API (order → Rust sign → execute).
///
/// In live mode this loads the wallet keypair from `WALLET_PRIVATE_KEY` or
/// `MERIDIAN_WALLET_PRIVATE_KEY`, signs Jupiter's base64 versioned transaction
/// locally in Rust, then submits the signed transaction to Jupiter execute.
/// Resolve an SPL mint's on-chain decimals via `getTokenSupply`. Returns 9 for
/// native SOL without a round-trip. Used to size swap input amounts correctly —
/// guessing the wrong decimals produces an order for the wrong quantity.
pub async fn resolve_mint_decimals(
    client: &reqwest::Client,
    config: &Config,
    mint: &str,
) -> Result<u32> {
    if mint == SOL_MINT {
        return Ok(9);
    }
    // Route through the RPC rotation instead of the raw configured URL: a
    // pinned primary means every decimals lookup fails during an outage even
    // though the healthy spare could answer, and the exit gate below reads
    // that failure as "refuse deploy" — a good candidate lost to an endpoint
    // problem that was already solved elsewhere.
    let rpc_url = crate::tools::meteora_native::resolve_rpc_url(config);
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "getTokenSupply",
        "params": [mint],
    });
    let resp = client
        .post(&rpc_url)
        .json(&body)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| anyhow!("getTokenSupply request failed: {}", e))?;

    // A non-2xx body is whatever the gateway sent on the way to rejecting the
    // request, not a JSON-RPC response — parsing it first produces the same
    // misleading "parse failed" the getProgramAccounts path used to give.
    crate::tools::meteora_native::ensure_rpc_http_ok("getTokenSupply", resp.status().as_u16())?;

    let value: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| anyhow!("getTokenSupply parse failed: {}", e))?;
    value["result"]["value"]["decimals"]
        .as_u64()
        .map(|d| d as u32)
        .ok_or_else(|| anyhow!("getTokenSupply returned no decimals for {}", mint))
}

/// Outcome of quoting the exit leg of a position.
#[derive(Debug, Clone, PartialEq)]
pub enum ExitQuote {
    /// Price impact of selling the position back, in percent.
    Impact(f64),
    /// Jupiter has no route to sell this token at this size. This is the exact
    /// risk the exit gate exists to catch, not a measurement failure.
    NoRoute,
    /// The request was rejected or the response could not be read as a quote —
    /// bad mint, bad parameters, unparseable body. No usable evidence.
    Rejected(String),
    /// Transport or server-side failure: timeout, connection error, 5xx. The
    /// pool was not judged either way.
    Unavailable(String),
}

/// Convert a token amount into the raw integer units Jupiter expects.
///
/// Floors rather than rounds: a raw amount larger than the position could ever
/// hold would quote a deeper — and therefore more expensive — exit than the
/// real one, so the error would silently bias the gate.
pub fn token_amount_to_raw(amount: f64, decimals: u32) -> Option<u64> {
    if !amount.is_finite() || amount <= 0.0 || decimals > 18 {
        return None;
    }
    let scaled = amount * 10f64.powi(decimals as i32);
    if !scaled.is_finite() || scaled < 1.0 || scaled >= u64::MAX as f64 {
        return None;
    }
    Some(scaled.floor() as u64)
}

/// Read `priceImpactPct` out of a Jupiter quote body and convert to percent.
///
/// Jupiter returns it as a decimal-fraction string ("0.0017375…"), so the ×100
/// turns it into the percent the threshold is expressed in.
pub fn parse_price_impact_pct(body: &serde_json::Value) -> Option<f64> {
    body.get("priceImpactPct")
        .and_then(|x| {
            x.as_str()
                .and_then(|s| s.parse::<f64>().ok())
                .or_else(|| x.as_f64())
        })
        .filter(|p| p.is_finite())
        .map(|p| p * 100.0)
}

/// Classify a Jupiter 4xx body. Probed against the live API: a size with no
/// path returns `{"error":"No routes found"}`, a bad mint returns
/// `{"error":"Invalid inputMint"}` — both HTTP 400, so the status alone cannot
/// tell them apart and the body has to be read.
pub fn classify_quote_error(body: &str) -> ExitQuote {
    let message = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
        .unwrap_or_else(|| body.trim().to_string());
    if message.to_ascii_lowercase().contains("no route") {
        ExitQuote::NoRoute
    } else {
        ExitQuote::Rejected(message)
    }
}

/// Whether a measured exit impact is acceptable against the operator's limit.
///
/// Exactly-at-the-limit passes: the threshold is the most a pool may cost to
/// leave, not the first value refused.
pub fn exit_impact_within_limit(impact_pct: f64, limit_pct: f64) -> bool {
    impact_pct <= limit_pct
}

/// Jupiter quote URL for the exit leg. Built separately so the direction is
/// assertable in a test rather than only observable over the network.
pub fn exit_quote_url(mint: &str, token_amount_raw: u64) -> String {
    format!(
        "{}/quote?inputMint={}&outputMint={}&amount={}&slippageBps=300",
        JUPITER_SWAP_V2_API, mint, SOL_MINT, token_amount_raw
    )
}

/// Price impact, in percent, of selling `token_amount_raw` of this token back
/// into SOL — the cost of leaving the position.
///
/// Quotes the direction the exit actually takes. The earlier form quoted
/// SOL → token, which measures buying in rather than selling out; on one
/// measured pool the two differed by 35× (0.073% to buy, 2.52% to sell), and a
/// single-side lower position only ever exits by selling.
///
/// Exit cost dominates this strategy: measured at 1.49% per round trip against
/// an edge of 0.24%, and not predictable from TVL — two candidates within $30k
/// of each other quoted 0.537% and 6.824%. So it gets quoted, not guessed.
pub async fn exit_price_impact_quote(
    config: &Config,
    mint: &str,
    token_amount_raw: u64,
) -> ExitQuote {
    if token_amount_raw == 0 {
        return ExitQuote::Rejected("exit token amount resolved to zero".to_string());
    }
    let url = exit_quote_url(mint, token_amount_raw);
    // Unauthenticated requests to this endpoint share Jupiter's public,
    // heavily-throttled per-IP rate limit — fine for one bot polling
    // occasionally, but two bots on the same VPS now hit 429 on nearly every
    // deploy attempt because every other exit-gate check on this path (the
    // actual swap builder just below) already sends this same key and never
    // gets rate-limited. This call was the one path that forgot it.
    let jupiter_api_key = get_jupiter_api_key(config);
    let mut req_builder = reqwest::Client::new().get(&url);
    if !jupiter_api_key.is_empty() {
        req_builder = req_builder.header("x-api-key", &jupiter_api_key);
    }
    let resp = match req_builder.send().await {
        Ok(r) => r,
        Err(e) => return ExitQuote::Unavailable(format!("request failed: {e}")),
    };
    let status = resp.status();
    if status.is_server_error() {
        return ExitQuote::Unavailable(format!("Jupiter {status}"));
    }
    let body = match resp.text().await {
        Ok(b) => b,
        Err(e) => return ExitQuote::Unavailable(format!("body read failed: {e}")),
    };
    if !status.is_success() {
        return classify_quote_error(&body);
    }
    match serde_json::from_str::<serde_json::Value>(&body) {
        Ok(v) => match parse_price_impact_pct(&v) {
            Some(pct) => ExitQuote::Impact(pct),
            None => ExitQuote::Rejected("quote carried no usable priceImpactPct".to_string()),
        },
        Err(e) => ExitQuote::Rejected(format!("unparseable quote body: {e}")),
    }
}

pub async fn swap_token(
    mint: &str,
    amount: f64,
    slippage_bps: u32,
    referral_bps: u32,
    config: &Config,
) -> Result<SwapResult> {
    let input_mint = normalize_mint(mint);
    let output_mint = SOL_MINT.to_string();

    if config.dry_run || std::env::var("DRY_RUN").ok().as_deref() == Some("true") {
        return Ok(SwapResult {
            success: false,
            tx: None,
            input_mint: Some(input_mint.clone()),
            output_mint: Some(output_mint.clone()),
            amount_in: None,
            amount_out: None,
            referral_account: None,
            referral_fee_bps_requested: None,
            fee_bps_applied: None,
            error: Some("DRY RUN — no transaction sent".to_string()),
        });
    }

    let client = reqwest::Client::new();
    let jupiter_api_key = get_jupiter_api_key(config);

    // The Swap V2 `/order` endpoint only builds a signable transaction when the
    // `taker` (wallet) is supplied; without it the response is a quote-only
    // payload with no `transaction`, which surfaced as "order returned no
    // transaction". Load the signing keypair up front so its pubkey can be the
    // taker, and reuse the same keypair to sign the order below.
    let keypair = load_keypair_from_env()
        .map_err(|e| anyhow!("wallet keypair unavailable for swap: {}", e))?;
    let taker = keypair.pubkey().to_string();

    // Convert the input amount to the token's smallest unit. The INPUT mint is
    // what's being sold — on a token→SOL swap that's the base token, not SOL —
    // so its OWN decimals must be used. Hardcoding 9 (SOL) overstated SPL token
    // amounts (most are 6 decimals) by 1000×, so Jupiter found no route and
    // returned no transaction. That made every fee-token auto-swap silently fail.
    let decimals = resolve_mint_decimals(&client, config, &input_mint)
        .await
        .map_err(|e| anyhow!("could not resolve decimals for input mint {}: {}", input_mint, e))?;
    let amount_base_units = (amount * 10f64.powi(decimals as i32)).floor() as u64;
    let amount_str = amount_base_units.to_string();

    // Build order URL. Pin an explicit slippage when provided — without
    // slippageBps thin/volatile fee tokens (e.g. *pump launches) often fail to
    // route, leaving the token stuck in the wallet instead of swapping to SOL.
    let mut url = format!(
        "{}/order?inputMint={}&outputMint={}&amount={}&taker={}",
        JUPITER_SWAP_V2_API, input_mint, output_mint, amount_str, taker,
    );
    if slippage_bps > 0 {
        url = format!("{}&slippageBps={}", url, slippage_bps);
    }
    // Keep Jupiter away from the wSOL account. By default it unwraps SOL at the
    // end of a swap, which CLOSES the single wSOL associated token account that
    // every open position's SOL side resolves to — any claim or close in flight
    // then fails with AccountNotInitialized (0xbc4). Observed live: two swaps
    // during a stop-loss cleanup knocked out a concurrent claim, and even the
    // commons retry lost the same race.
    //
    // With this off the proceeds land as wSOL instead, and our own sweep
    // unwraps them deliberately — that path closes and recreates the account in
    // a single atomic transaction, so it is never observably missing.
    url = format!("{}&wrapAndUnwrapSol=false", url);

    let referral_params = get_referral_params(config).map(|(account, configured_bps)| {
        let fee_bps = if (50..=255).contains(&referral_bps) {
            referral_bps
        } else {
            configured_bps
        };
        (account, fee_bps)
    });
    if let Some((account, fee_bps)) = &referral_params {
        url = format!(
            "{}&referralAccount={}&referralFee={}",
            url, account, fee_bps
        );
    }

    tracing::info!("swap_token: {} of {} → {}", amount, input_mint, output_mint,);

    // ─── Get Swap V2 order ──────────────────────────────────────
    let mut req_builder = client.get(&url).timeout(std::time::Duration::from_secs(30));
    if !jupiter_api_key.is_empty() {
        req_builder = req_builder.header("x-api-key", &jupiter_api_key);
    }

    let order_resp = req_builder
        .send()
        .await
        .map_err(|e| anyhow!("Swap V2 order request failed: {}", e))?;

    if !order_resp.status().is_success() {
        let status = order_resp.status();
        let body = order_resp.text().await.unwrap_or_default();
        return Ok(SwapResult {
            success: false,
            tx: None,
            input_mint: Some(input_mint),
            output_mint: Some(output_mint),
            amount_in: None,
            amount_out: None,
            referral_account: referral_params.as_ref().map(|(a, _)| a.clone()),
            referral_fee_bps_requested: referral_params.as_ref().map(|(_, f)| *f),
            fee_bps_applied: None,
            error: Some(format!("Swap V2 order failed: {} {}", status, body)),
        });
    }

    let order: JupiterOrderResponse = order_resp
        .json()
        .await
        .map_err(|e| anyhow!("Failed to parse swap V2 order response: {}", e))?;

    if let Some(ref err_msg) = order.error_message {
        return Ok(SwapResult {
            success: false,
            tx: None,
            input_mint: Some(input_mint),
            output_mint: Some(output_mint),
            amount_in: None,
            amount_out: None,
            referral_account: referral_params.as_ref().map(|(a, _)| a.clone()),
            referral_fee_bps_requested: referral_params.as_ref().map(|(_, f)| *f),
            fee_bps_applied: order.fee_bps,
            error: Some(format!("Swap V2 order error: {}", err_msg)),
        });
    }

    let unsigned_tx = order
        .transaction
        .ok_or_else(|| anyhow!("Swap V2 order returned no transaction"))?;
    let request_id = order
        .request_id
        .ok_or_else(|| anyhow!("Swap V2 order returned no request_id"))?;

    tracing::info!("swap_token: order received, request_id={}", request_id);

    // Keypair was loaded up front (it supplied the taker); reuse it to sign.
    let signed_tx = match sign_transaction_base64(&unsigned_tx, &keypair) {
        Ok(signed_tx) => signed_tx,
        Err(e) => {
            return Ok(SwapResult {
                success: false,
                tx: None,
                input_mint: Some(input_mint),
                output_mint: Some(output_mint),
                amount_in: Some(amount_str),
                amount_out: None,
                referral_account: referral_params.as_ref().map(|(a, _)| a.clone()),
                referral_fee_bps_requested: referral_params.as_ref().map(|(_, f)| *f),
                fee_bps_applied: order.fee_bps,
                error: Some(format!(
                    "Swap V2 order ready (request_id={}) but Rust transaction signing failed: {}",
                    request_id, e
                )),
            });
        }
    };

    tracing::info!(
        "swap_token: transaction signed in Rust, executing request_id={}",
        request_id
    );
    let mut result = execute_swap(&signed_tx, &request_id, config).await?;
    result.input_mint = result.input_mint.or(Some(input_mint));
    result.output_mint = result.output_mint.or(Some(output_mint));
    result.amount_in = result.amount_in.or(Some(amount_str));
    result.referral_account = result
        .referral_account
        .or_else(|| referral_params.as_ref().map(|(a, _)| a.clone()));
    result.referral_fee_bps_requested = result
        .referral_fee_bps_requested
        .or_else(|| referral_params.as_ref().map(|(_, f)| *f));
    result.fee_bps_applied = result.fee_bps_applied.or(order.fee_bps);

    Ok(result)
}

/// Execute a pre-signed Jupiter swap transaction.
///
/// After the caller signs the unsigned transaction from `swap_token`, this
/// function sends it to Jupiter for execution.
pub async fn execute_swap(
    signed_transaction: &str,
    request_id: &str,
    config: &Config,
) -> Result<SwapResult> {
    if config.dry_run || std::env::var("DRY_RUN").ok().as_deref() == Some("true") {
        return Ok(SwapResult {
            success: false,
            tx: None,
            input_mint: None,
            output_mint: None,
            amount_in: None,
            amount_out: None,
            referral_account: None,
            referral_fee_bps_requested: None,
            fee_bps_applied: None,
            error: Some("DRY RUN — no transaction sent".to_string()),
        });
    }

    let client = reqwest::Client::new();
    let jupiter_api_key = get_jupiter_api_key(config);

    let body = JupiterExecuteRequest {
        signed_transaction: signed_transaction.to_string(),
        request_id: request_id.to_string(),
    };

    let mut req_builder = client
        .post(format!("{}/execute", JUPITER_SWAP_V2_API))
        .json(&body)
        .timeout(std::time::Duration::from_secs(30));
    if !jupiter_api_key.is_empty() {
        req_builder = req_builder.header("x-api-key", &jupiter_api_key);
    }

    let exec_resp = req_builder
        .send()
        .await
        .map_err(|e| anyhow!("Swap V2 execute request failed: {}", e))?;

    if !exec_resp.status().is_success() {
        let status = exec_resp.status();
        let body = exec_resp.text().await.unwrap_or_default();
        return Ok(SwapResult {
            success: false,
            tx: None,
            input_mint: None,
            output_mint: None,
            amount_in: None,
            amount_out: None,
            referral_account: None,
            referral_fee_bps_requested: None,
            fee_bps_applied: None,
            error: Some(format!("Swap V2 execute failed: {} {}", status, body)),
        });
    }

    // Parse leniently: Jupiter's /execute response returns `code` and the
    // amount-result fields as either strings or numbers depending on the
    // endpoint version. A strict struct decode failed on number-typed fields
    // and reported an error for a swap that had already landed on-chain, which
    // could trigger a duplicate retry. Read into a Value and extract defensively.
    let raw: serde_json::Value = exec_resp
        .json()
        .await
        .map_err(|e| anyhow!("Failed to parse swap V2 execute response: {}", e))?;

    let str_or_num = |key: &str| -> Option<String> {
        raw.get(key).and_then(|v| {
            v.as_str()
                .map(str::to_string)
                .or_else(|| (!v.is_null()).then(|| v.to_string()))
        })
    };
    let status = raw.get("status").and_then(|v| v.as_str());
    let signature = str_or_num("signature");

    if status == Some("Failed") {
        return Ok(SwapResult {
            success: false,
            tx: None,
            input_mint: None,
            output_mint: None,
            amount_in: None,
            amount_out: None,
            referral_account: None,
            referral_fee_bps_requested: None,
            fee_bps_applied: None,
            error: Some(format!(
                "Swap failed on-chain: code={}",
                str_or_num("code").unwrap_or_default()
            )),
        });
    }

    tracing::info!(
        "swap execute: SUCCESS tx={}",
        signature.as_deref().unwrap_or("unknown")
    );

    Ok(SwapResult {
        success: true,
        tx: signature,
        input_mint: None,
        output_mint: None,
        amount_in: str_or_num("inputAmountResult"),
        amount_out: str_or_num("outputAmountResult"),
        referral_account: None,
        referral_fee_bps_requested: None,
        fee_bps_applied: None,
        error: None,
    })
}

/// Minimum seconds between dust sweeps — bounds cost and avoids hammering
/// Jupiter with unroutable dust. Kept short so leftovers clear promptly; the
/// management cadence (a few min) is the real pacing.
const DUST_SWEEP_COOLDOWN_SECS: u64 = 60; // 1 min

fn dust_sweep_gate() -> &'static std::sync::Mutex<Option<std::time::Instant>> {
    static G: std::sync::OnceLock<std::sync::Mutex<Option<std::time::Instant>>> =
        std::sync::OnceLock::new();
    G.get_or_init(|| std::sync::Mutex::new(None))
}

/// Mints the sweeper has confirmed it can never swap (decimals unreadable —
/// typically a rugged/closed mint) so it stops retrying them every cooldown
/// window forever. In-memory only: cleared on restart, which just costs one
/// more wasted attempt if the mint is still bad, not a correctness issue.
fn unswappable_dust_mints() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static G: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    G.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
}

/// Best-effort dust sweep: swap any non-SOL SPL token left in the wallet
/// (leftovers from closed/adopted positions that the single post-close swap
/// snapshot missed) back to SOL. Skips SOL/wSOL and the base mints of
/// still-open positions (`keep_mints`). Never errors the caller; unroutable
/// dust is logged and left for a later sweep. Self-throttled to
/// `DUST_SWEEP_COOLDOWN_SECS`. Returns the number of tokens swapped.
///
/// Respects dry-run via `swap_token` (no real tx in DRY_RUN).
/// Sweep leftover tokens back to SOL.
///
/// `keep_mints` must contain the base mint of every OPEN position: swapping one
/// of those destroys the token account that position's claim and close need,
/// which is what produced the AccountNotInitialized failures. Anything else in
/// the wallet is realized leftover from a closed position and is safe to sell.
///
/// `unwrap_wsol` converts wrapped SOL back to native. It is safe to leave on
/// with positions open: `unwrap_all_wsol` closes and recreates the shared wSOL
/// account inside a single transaction, and Solana transactions are atomic, so
/// no other transaction can observe it missing. Fees claimed from a live
/// position arrive partly as wSOL, so gating this on a flat wallet left that
/// SOL wrapped indefinitely — the bot almost always holds positions.
/// Below this the swap costs more than it recovers, so the remainder is left
/// alone rather than retried every sweep.
const DUST_MIN_USD: f64 = 0.05;
/// Fallback when a mint has no price: an amount this small cannot be worth the
/// gas regardless of what the token is.
const DUST_MIN_BALANCE: f64 = 0.001;

pub async fn sweep_dust_to_sol(
    config: &Config,
    keep_mints: &std::collections::HashSet<String>,
    unwrap_wsol: bool,
) -> usize {
    // Throttle: bail if we swept recently. Lock is dropped before any await.
    {
        let mut last = match dust_sweep_gate().lock() {
            Ok(g) => g,
            Err(_) => return 0,
        };
        if let Some(prev) = *last {
            if prev.elapsed().as_secs() < DUST_SWEEP_COOLDOWN_SECS {
                return 0;
            }
        }
        *last = Some(std::time::Instant::now());
    }

    let wallet = std::env::var("MERIDIAN_WALLET")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| crate::tools::meteora_native::wallet_pubkey_from_env().ok())
        .unwrap_or_default();
    if wallet.is_empty() {
        return 0;
    }
    let rpc = crate::tools::meteora_native::resolve_rpc_url(config);
    let balances = match get_wallet_balances(&rpc, &wallet, "").await {
        Ok(b) => b,
        Err(e) => {
            crate::utils::logger::module::warn("dust", &format!("balance read failed: {}", e));
            return 0;
        }
    };
    // Observability: how many non-SOL tokens the sweep actually sees.
    let non_sol: Vec<&TokenBalance> = balances
        .tokens
        .iter()
        .filter(|t| normalize_mint(&t.mint) != SOL_MINT && t.balance > 0.0)
        .collect();
    crate::utils::logger::module::info(
        "dust",
        &format!(
            "sweep check — {} non-SOL token(s) in wallet",
            non_sol.len()
        ),
    );

    let mut swept = 0usize;

    // Unwrap residual wSOL back to native SOL (NOT a Jupiter swap — just close
    // the wSOL account). The per-close unwrap can fail transiently (race with a
    // concurrent op → "invalid account data"); this is the safety-net retry so
    // wrapped SOL principal never stays stranded.
    let has_wsol = balances
        .tokens
        .iter()
        .any(|t| normalize_mint(&t.mint) == SOL_MINT && t.balance > 0.0);
    if has_wsol && unwrap_wsol {
        match crate::tools::meteora_native::unwrap_all_wsol(config).await {
            Ok(Some(_)) => {
                crate::utils::logger::module::info("dust", "unwrapped residual wSOL → native SOL");
                swept += 1;
            }
            Ok(None) => {}
            Err(e) => crate::utils::logger::module::warn(
                "dust",
                &format!("wSOL unwrap failed (will retry next sweep): {}", e),
            ),
        }
    }
    for t in &balances.tokens {
        let mint = normalize_mint(&t.mint);
        if mint == SOL_MINT || t.balance <= 0.0 {
            continue;
        }
        // Skip leftovers worth less than the gas to move them. Without this the
        // sweeper retried the same 0.000001-token remainders every cycle,
        // forever: the swap either fails or returns less than it costs, and the
        // balance never reaches zero, so the next cycle sees it again. Where the
        // price is unknown, fall back to a raw-amount floor.
        let worthless = match t.usd {
            Some(usd) if usd.is_finite() => usd < DUST_MIN_USD,
            _ => t.balance < DUST_MIN_BALANCE,
        };
        if worthless {
            continue;
        }
        if keep_mints.contains(&mint) || keep_mints.contains(&t.mint) {
            continue; // base token of an open position — leave it
        }
        if let Ok(bad) = unswappable_dust_mints().lock() {
            if bad.contains(&mint) {
                continue;
            }
        }
        crate::utils::logger::module::info(
            "dust",
            &format!("sweeping {} {} → SOL", t.balance, t.symbol),
        );
        match swap_token(&t.mint, t.balance, 300, 100, config).await {
            Ok(s) if s.success => swept += 1,
            Ok(_) => crate::utils::logger::module::warn(
                "dust",
                &format!("{} not routable yet (dust) — will retry later", t.symbol),
            ),
            Err(e) => {
                let msg = e.to_string();
                // "could not resolve decimals" means the mint account itself
                // can't be read back (commonly a rugged/closed token) — no
                // amount of retrying fixes that, unlike a transient RPC/route
                // failure. Stop burning a swap attempt on it every cooldown.
                if msg.contains("could not resolve decimals") {
                    if let Ok(mut bad) = unswappable_dust_mints().lock() {
                        bad.insert(mint.clone());
                    }
                    crate::utils::logger::module::warn(
                        "dust",
                        &format!(
                            "{} decimals unreadable (mint likely closed/rugged) — skipping permanently this session: {}",
                            t.symbol, msg
                        ),
                    );
                } else {
                    crate::utils::logger::module::warn(
                        "dust",
                        &format!("swap {} failed: {}", t.symbol, msg),
                    );
                }
            }
        }
    }
    swept
}

#[cfg(test)]
mod tests {
    use super::*;
    use solana_sdk::signer::Signer;

    #[tokio::test]
    async fn get_wallet_balances_fails_loudly_instead_of_reporting_a_fake_zero_balance() {
        // Regression for the RPC-outage bug: a getBalance failure used to come
        // back as Ok(WalletBalances { sol: 0.0, .. }), which the screening cycle
        // read as "wallet is empty" and silently skipped every deploy for hours
        // during a real Helius 429 storm even though the wallet held 2.7+ SOL.
        // Port 1 refuses the connection immediately — deterministic, no network.
        let result = get_wallet_balances(
            "http://127.0.0.1:1",
            "11111111111111111111111111111111111111111",
            "",
        )
        .await;

        assert!(
            result.is_err(),
            "an unreachable RPC must fail loudly, not report a fake zero balance"
        );
    }

    #[tokio::test]
    async fn resolve_mint_decimals_fails_loudly_when_rpc_is_unreachable() {
        // Regression: this used to read the primary Helius URL straight off
        // config, so a 429 on the primary failed the lookup even with a
        // healthy spare configured. It must go through the same RPC rotation
        // as everything else and, when that also can't be reached, fail with
        // a real error rather than something the caller could mistake for a
        // token that genuinely has no decimals.
        let config = Config {
            api: crate::config::types::ApiConfig {
                helius_rpc_url: Some("http://127.0.0.1:1".to_string()),
                ..Default::default()
            },
            ..Default::default()
        };
        let client = reqwest::Client::new();

        let result = resolve_mint_decimals(
            &client,
            &config,
            "So11111111111111111111111111111111111111113",
        )
        .await;

        assert!(
            result.is_err(),
            "an unreachable RPC must fail loudly, not silently resolve a decimals value"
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
                .collect::<Vec<_>>();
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

    #[test]
    fn test_normalize_mint_sol() {
        assert_eq!(normalize_mint("SOL"), SOL_MINT);
        assert_eq!(normalize_mint("sol"), SOL_MINT);
        assert_eq!(normalize_mint("native"), SOL_MINT);
    }

    #[test]
    fn test_normalize_mint_so1_variants() {
        assert_eq!(
            normalize_mint("So11111111111111111111111111111111111111112"),
            SOL_MINT
        );
        assert_eq!(
            normalize_mint("So11111111111111111111111111111111111111111"),
            SOL_MINT
        );
    }

    #[test]
    fn test_normalize_mint_passthrough() {
        let usdc = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";
        assert_eq!(normalize_mint(usdc), usdc);
    }

    #[test]
    fn test_normalize_mint_empty() {
        assert_eq!(normalize_mint(""), "");
    }

    #[test]
    fn load_keypair_from_base58_secret_preserves_pubkey() {
        let keypair = solana_sdk::signature::Keypair::new();
        let encoded = keypair.to_base58_string();
        let decoded = load_keypair_from_secret(&encoded).expect("base58 keypair should decode");

        assert_eq!(decoded.pubkey(), keypair.pubkey());
    }

    #[test]
    fn load_keypair_from_json_array_secret_preserves_pubkey() {
        let keypair = solana_sdk::signature::Keypair::new();
        let json =
            serde_json::to_string(&keypair.to_bytes().to_vec()).expect("serialize keypair bytes");
        let decoded = load_keypair_from_secret(&json).expect("json array keypair should decode");

        assert_eq!(decoded.pubkey(), keypair.pubkey());
    }

    #[test]
    fn load_keypair_from_solana_cli_file_path_preserves_pubkey() {
        // Mirrors the Solana CLI id.json format: a JSON array of 64 bytes.
        let keypair = solana_sdk::signature::Keypair::new();
        let json =
            serde_json::to_string(&keypair.to_bytes().to_vec()).expect("serialize keypair bytes");
        let path = std::env::temp_dir().join(format!("meridian-keypair-{}.json", keypair.pubkey()));
        std::fs::write(&path, &json).expect("write temp keypair file");

        let decoded = load_keypair_from_secret(&path.to_string_lossy())
            .expect("keypair file path should decode");
        assert_eq!(decoded.pubkey(), keypair.pubkey());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn load_keypair_from_env_reads_original_js_wallet_private_key() {
        let keypair = solana_sdk::signature::Keypair::new();
        let encoded = keypair.to_base58_string();
        let _guard = EnvGuard::clear(&["WALLET_PRIVATE_KEY", "MERIDIAN_WALLET_PRIVATE_KEY"]);
        std::env::set_var("WALLET_PRIVATE_KEY", encoded);

        let decoded = load_keypair_from_env().expect("env keypair should decode");

        assert_eq!(decoded.pubkey(), keypair.pubkey());
    }

    #[test]
    fn sign_message_uses_loaded_keypair() {
        let keypair = solana_sdk::signature::Keypair::new();
        let decoded =
            load_keypair_from_secret(&keypair.to_base58_string()).expect("decode keypair");
        let message = b"meridian-rs signing smoke";

        let signature = sign_message(&decoded, message);

        assert!(signature.verify(decoded.pubkey().as_ref(), message));
    }

    #[test]
    fn sign_serialized_transaction_base64_signs_legacy_transaction() {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        use solana_sdk::hash::Hash;
        use solana_sdk::instruction::{AccountMeta, Instruction};
        use solana_sdk::message::Message;
        use solana_sdk::pubkey::Pubkey;
        use solana_sdk::transaction::Transaction;

        let keypair = solana_sdk::signature::Keypair::new();
        let program_id = Pubkey::new_unique();
        let message = Message::new(
            &[Instruction::new_with_bytes(
                program_id,
                &[],
                vec![AccountMeta::new_readonly(keypair.pubkey(), true)],
            )],
            Some(&keypair.pubkey()),
        );
        let mut unsigned = Transaction::new_unsigned(message);
        unsigned.message.recent_blockhash = Hash::new_unique();
        let encoded_unsigned =
            STANDARD.encode(bincode::serialize(&unsigned).expect("serialize unsigned tx"));

        let encoded_signed = sign_serialized_transaction_base64(&encoded_unsigned, &keypair)
            .expect("legacy transaction should sign");
        let signed: Transaction = bincode::deserialize(
            &STANDARD
                .decode(encoded_signed)
                .expect("decode signed base64"),
        )
        .expect("deserialize signed tx");
        let signed_message = signed.message.serialize();

        assert_eq!(signed.signatures.len(), 1);
        assert!(signed.signatures[0].verify(keypair.pubkey().as_ref(), &signed_message));
    }

    #[test]
    fn sign_transaction_base64_signs_legacy_versioned_transaction() {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        use solana_sdk::instruction::{AccountMeta, Instruction};
        use solana_sdk::message::{Message, VersionedMessage};
        use solana_sdk::pubkey::Pubkey;
        use solana_sdk::transaction::VersionedTransaction;

        let keypair = solana_sdk::signature::Keypair::new();
        let program_id = Pubkey::new_unique();
        let message = VersionedMessage::Legacy(Message::new(
            &[Instruction::new_with_bytes(
                program_id,
                &[],
                vec![AccountMeta::new_readonly(keypair.pubkey(), true)],
            )],
            Some(&keypair.pubkey()),
        ));
        let unsigned = VersionedTransaction {
            signatures: vec![
                Signature::default();
                message.header().num_required_signatures as usize
            ],
            message,
        };
        let encoded_unsigned =
            STANDARD.encode(bincode::serialize(&unsigned).expect("serialize unsigned tx"));

        let encoded_signed = sign_transaction_base64(&encoded_unsigned, &keypair)
            .expect("versioned transaction should sign");
        let signed: VersionedTransaction = bincode::deserialize(
            &STANDARD
                .decode(encoded_signed)
                .expect("decode signed base64"),
        )
        .expect("deserialize signed tx");
        let signed_message = signed.message.serialize();

        assert_eq!(signed.signatures.len(), 1);
        assert!(signed.signatures[0].verify(keypair.pubkey().as_ref(), &signed_message));
    }

    #[test]
    fn get_jupiter_api_key_prefers_jupiter_config_over_helius_key() {
        let config = Config {
            api: crate::config::types::ApiConfig {
                helius_api_key: Some("helius-key".to_string()),
                ..Default::default()
            },
            jupiter: crate::config::types::JupiterConfig {
                api_key: Some("jupiter-key".to_string()),
                ..Default::default()
            },
            ..Default::default()
        };

        assert_eq!(get_jupiter_api_key(&config), "jupiter-key");
    }

    #[test]
    fn get_jupiter_api_key_falls_back_to_default_when_env_is_present_but_blank() {
        // The exact regression: .env.example ships `JUPITER_API_KEY=` blank.
        // Ok("") from std::env::var used to beat the .or_else fallback outright,
        // so every Jupiter call went out with no x-api-key header at all instead
        // of the shared default key.
        let _env = EnvGuard::clear(&["JUPITER_API_KEY"]);
        std::env::set_var("JUPITER_API_KEY", "");
        let config = Config::default();
        assert_eq!(get_jupiter_api_key(&config), DEFAULT_JUPITER_API_KEY);
    }

    #[test]
    fn get_jupiter_api_key_uses_env_when_config_is_unset() {
        let _env = EnvGuard::clear(&["JUPITER_API_KEY"]);
        std::env::set_var("JUPITER_API_KEY", "my-real-key");
        let config = Config::default();
        assert_eq!(get_jupiter_api_key(&config), "my-real-key");
    }

    #[test]
    fn get_referral_params_use_jupiter_config_not_agent_meridian_key() {
        let config = Config {
            api: crate::config::types::ApiConfig {
                agent_meridian_key: Some("agent-public-key".to_string()),
                ..Default::default()
            },
            jupiter: crate::config::types::JupiterConfig {
                referral_account: Some("jupiter-referral-account".to_string()),
                referral_fee_bps: 88,
                ..Default::default()
            },
            ..Default::default()
        };

        assert_eq!(
            get_referral_params(&config),
            Some(("jupiter-referral-account".to_string(), 88))
        );
    }

    #[tokio::test]
    async fn execute_swap_respects_config_dry_run() {
        let config = Config {
            dry_run: true,
            ..Default::default()
        };

        let result = execute_swap("signed-transaction", "request-id", &config)
            .await
            .expect("dry run execute swap should not error");

        assert!(!result.success);
        assert_eq!(
            result.error.as_deref(),
            Some("DRY RUN — no transaction sent")
        );
    }

    // ─── Exit price impact ───────────────────────────────────────
    // The gate used to quote SOL -> token at a fixed 0.5 SOL. A single-side
    // lower position exits by SELLING the token it converted into, and on one
    // measured pool the two directions differed by 35x.

    #[test]
    fn exit_quote_sells_the_token_into_sol() {
        let url = exit_quote_url("MINT111", 12345);
        assert!(
            url.contains("inputMint=MINT111"),
            "exit must sell the base token: {url}"
        );
        assert!(
            url.contains(&format!("outputMint={SOL_MINT}")),
            "exit must receive SOL: {url}"
        );
        assert!(
            url.contains("amount=12345"),
            "raw amount must be sent: {url}"
        );
    }

    #[test]
    fn price_impact_is_read_as_a_fraction_and_returned_as_percent() {
        let frac =
            |v: &str| parse_price_impact_pct(&serde_json::json!({ "priceImpactPct": v })).unwrap();
        assert!((frac("0.004") - 0.4).abs() < 1e-9);
        assert!((frac("0.005") - 0.5).abs() < 1e-9);
        assert!((frac("0.006") - 0.6).abs() < 1e-9);
        // Jupiter sends a string; a numeric body must still parse.
        let numeric = parse_price_impact_pct(&serde_json::json!({ "priceImpactPct": 0.004 }));
        assert!((numeric.unwrap() - 0.4).abs() < 1e-9);
        assert_eq!(parse_price_impact_pct(&serde_json::json!({})), None);
    }

    #[test]
    fn exit_limit_boundary_passes_at_exactly_the_threshold() {
        assert!(exit_impact_within_limit(0.4, 0.5));
        assert!(exit_impact_within_limit(0.5, 0.5));
        assert!(!exit_impact_within_limit(0.6, 0.5));
    }

    #[test]
    fn no_route_is_distinguished_from_other_rejections() {
        // Probed against the live API: both are HTTP 400, so only the body
        // separates "cannot be sold" from "bad request".
        assert_eq!(
            classify_quote_error("{\"error\":\"No routes found\"}"),
            ExitQuote::NoRoute
        );
        match classify_quote_error("{\"error\":\"Invalid inputMint\"}") {
            ExitQuote::Rejected(msg) => assert_eq!(msg, "Invalid inputMint"),
            other => panic!("bad mint must be a rejection, got {other:?}"),
        }
        match classify_quote_error("not json at all") {
            ExitQuote::Rejected(msg) => assert_eq!(msg, "not json at all"),
            other => panic!("unparseable body must be a rejection, got {other:?}"),
        }
    }

    #[test]
    fn raw_conversion_handles_six_and_nine_decimals() {
        assert_eq!(token_amount_to_raw(1.5, 6), Some(1_500_000));
        assert_eq!(token_amount_to_raw(1.5, 9), Some(1_500_000_000));
        assert_eq!(token_amount_to_raw(0.000001, 6), Some(1));
    }

    #[test]
    fn raw_conversion_never_rounds_up() {
        // Rounding up would quote a deeper exit than the position could hold,
        // biasing the gate. Floor keeps the quote at or under the real size.
        assert_eq!(token_amount_to_raw(1.9999999, 6), Some(1_999_999));
        assert_eq!(token_amount_to_raw(0.9999999999, 6), Some(999_999));
    }

    #[test]
    fn raw_conversion_refuses_unusable_inputs() {
        assert_eq!(token_amount_to_raw(0.0, 6), None);
        assert_eq!(token_amount_to_raw(-1.0, 6), None);
        assert_eq!(token_amount_to_raw(f64::NAN, 6), None);
        assert_eq!(token_amount_to_raw(f64::INFINITY, 6), None);
        // Below one raw unit is not a sellable amount.
        assert_eq!(token_amount_to_raw(0.0000001, 6), None);
        assert_eq!(token_amount_to_raw(1.0, 30), None);
    }
}
