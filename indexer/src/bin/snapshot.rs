//! Print every sol-pqtlsn request and seat account the program owns right now.
//!
//!   snapshot --program ID [--rpc URL]
//!
//! One `getProgramAccounts` call per magic, so accounts of any other layout are never fetched.

use pqtlsn_explorer_indexer::rpc::{b58, program_accounts, Res};
use pqtlsn_explorer_indexer::{decode_request, decode_seat, mode_name, state_name, Seat};
use pqtlsn_sol_wire::account::{request as rq, seat as st};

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

    let (_, requests) = program_accounts(&rpc, &program, Some(&rq::MAGIC))?;
    println!("requests: {}", requests.len());
    for a in &requests {
        let addr = &a.address;
        let Some(r) = decode_request(&a.data) else {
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

    let (_, mut seats) = program_accounts(&rpc, &program, Some(&st::MAGIC))?;
    seats.extend(program_accounts(&rpc, &program, Some(&st::CLOSED_MAGIC))?.1);
    println!("seats: {}", seats.len());
    for a in &seats {
        let addr = &a.address;
        match decode_seat(&a.data) {
            Some(Seat::Open { owner, epoch, open_requests, expiry }) => {
                println!("  {addr}  owner {}  epoch {epoch}  open requests {open_requests}  expiry slot {expiry}", b58(&owner))
            }
            Some(Seat::Closed) => println!("  {addr}  closed"),
            None => println!("  {addr}  (could not decode)"),
        }
    }
    Ok(())
}
