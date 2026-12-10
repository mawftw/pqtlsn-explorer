//! Print every sol-pqtlsn request and seat account the program owns right now.
//!
//!   snapshot --program ID [--rpc URL]
//!
//! One `getProgramAccounts` call per magic, so accounts of any other layout are never fetched.

use base64::Engine;
use pqtlsn_explorer_indexer::{decode_request, decode_seat, mode_name, state_name, Seat};
use pqtlsn_sol_wire::account::{request as rq, seat as st};
use serde_json::{json, Value};

type Res<T> = Result<T, String>;

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let program = arg("--program").ok_or("usage: snapshot --program ID [--rpc URL]")?;
    let rpc = arg("--rpc").unwrap_or_else(|| "http://127.0.0.1:18899".into());

    let requests = accounts(&rpc, &program, &rq::MAGIC)?;
    println!("requests: {}", requests.len());
    for (addr, data) in &requests {
        let Some(r) = decode_request(data) else {
            println!("  {addr}  (could not decode)");
            continue;
        };
        println!("  {addr}  {:<10} mode={} settled={} nonce={}", state_name(r.state), mode_name(r.mode), r.settled, r.nonce);
        println!("    requester {}  seat {}", b58(&r.requester), b58(&r.seat));
        println!("    fees: prover {} seat {}  slots: created {} deadline {} settled {}", r.prover_fee, r.seat_fee, r.created_slot, r.deadline_slot, r.settle_slot);
        println!("    url {}", r.url);
        match &r.value {
            Some(v) => println!("    value {v:?}"),
            None if r.result_code != 0 => println!("    result code {}", r.result_code),
            None => {}
        }
    }

    let mut seats = accounts(&rpc, &program, &st::MAGIC)?;
    seats.extend(accounts(&rpc, &program, &st::CLOSED_MAGIC)?);
    println!("seats: {}", seats.len());
    for (addr, data) in &seats {
        match decode_seat(data) {
            Some(Seat::Open { owner, epoch, open_requests, expiry }) => {
                println!("  {addr}  owner {}  epoch {epoch}  open requests {open_requests}  expiry slot {expiry}", b58(&owner))
            }
            Some(Seat::Closed) => println!("  {addr}  closed"),
            None => println!("  {addr}  (could not decode)"),
        }
    }
    Ok(())
}

/// `(address, data)` of every account the program owns whose first 8 bytes are `magic`.
fn accounts(rpc: &str, program: &str, magic: &[u8; 8]) -> Res<Vec<(String, Vec<u8>)>> {
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "getProgramAccounts",
        "params": [program, {
            "encoding": "base64",
            // The RPC default is finalized, about 13 s behind; a short-lived request can be gone by then.
            "commitment": "confirmed",
            "filters": [{ "memcmp": { "offset": 0, "bytes": bs58::encode(magic).into_string() } }],
        }],
    });
    let resp: Value = ureq::post(rpc).send_json(body).map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
    if let Some(err) = resp.get("error") {
        return Err(format!("getProgramAccounts: {err}"));
    }
    let list = resp["result"].as_array().ok_or("getProgramAccounts: no result")?;
    list.iter()
        .map(|a| {
            let addr = a["pubkey"].as_str().ok_or("no pubkey")?.to_string();
            let b64 = a["account"]["data"][0].as_str().ok_or("no data")?;
            let data = base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| e.to_string())?;
            Ok((addr, data))
        })
        .collect()
}

fn b58(key: &[u8; 32]) -> String {
    bs58::encode(key).into_string()
}
