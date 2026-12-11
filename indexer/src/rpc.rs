//! Talking to a Solana RPC node, and turning accounts into JSON records.

pub use crate::json::{b58, describe_data};
use base64::Engine;
use serde_json::{json, Value};

pub type Res<T> = Result<T, String>;

/// One account the program owns, as the RPC node returned it.
pub struct Account {
    pub address: String,
    pub lamports: u64,
    pub data: Vec<u8>,
}

/// Every account the program owns, at `confirmed`, with the slot the node read them at. With
/// `magic`, only those whose first 8 bytes are that magic.
pub fn program_accounts(rpc: &str, program: &str, magic: Option<&[u8; 8]>) -> Res<(u64, Vec<Account>)> {
    let mut cfg = json!({
        "encoding": "base64",
        // The RPC default is finalized, about 13 s behind; a short-lived request can be gone by then.
        "commitment": "confirmed",
        "withContext": true,
    });
    if let Some(m) = magic {
        cfg["filters"] = json!([{ "memcmp": { "offset": 0, "bytes": bs58::encode(m).into_string() } }]);
    }
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "getProgramAccounts", "params": [program, cfg] });
    let resp: Value = ureq::post(rpc).send_json(body).map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
    if let Some(err) = resp.get("error") {
        return Err(format!("getProgramAccounts: {err}"));
    }
    let slot = resp["result"]["context"]["slot"].as_u64().ok_or("getProgramAccounts: no slot")?;
    let list = resp["result"]["value"].as_array().ok_or("getProgramAccounts: no result")?;
    let accounts = list.iter().map(|a| parse_account(&a["pubkey"], &a["account"])).collect::<Res<_>>()?;
    Ok((slot, accounts))
}

/// An account from an RPC `{ pubkey, account: { lamports, data: [b64, "base64"] } }` pair.
pub fn parse_account(pubkey: &Value, account: &Value) -> Res<Account> {
    let b64 = account["data"][0].as_str().ok_or("account without base64 data")?;
    Ok(Account {
        address: pubkey.as_str().ok_or("account without pubkey")?.to_string(),
        lamports: account["lamports"].as_u64().ok_or("account without lamports")?,
        data: base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| e.to_string())?,
    })
}

/// What an account holds, as JSON: [`describe_data`], or closed once it has no lamports left.
pub fn describe(a: &Account) -> Value {
    if a.lamports == 0 {
        return json!({ "kind": "closed" });
    }
    describe_data(&a.data)
}

/// One line for a human: the address and what it holds.
pub fn summary(a: &Account, d: &Value) -> String {
    let what = match d["kind"].as_str().unwrap_or("") {
        "request" => {
            let mut s = format!("request {}", d["state"].as_str().unwrap_or("?"));
            if d["settled"] == true {
                s.push_str(" settled");
            }
            if let Some(v) = d["value"].as_str() {
                s.push_str(&format!(" value {v:?}"));
            }
            s
        }
        "seat" if d["retired"] == true => format!("seat (retired layout), expiry slot {}", d["expiry"]),
        "seat" => format!("seat, expiry slot {}", d["expiry"]),
        "seat_closed" => "seat closed".into(),
        "closed" => "account closed".into(),
        _ => format!("other account ({} B)", a.data.len()),
    };
    format!("{}  {what}", a.address)
}
