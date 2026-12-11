//! Print every sol-pqtlsn request and seat account the program owns right now.
//!
//!   snapshot --program ID [--rpc URL]
//!
//! One `getProgramAccounts` call; each account is decoded by its magic, and any other layout (a
//! response buffer, a layout this build does not know) is only counted.

use pqtlsn_explorer_indexer::rpc::{b58, program_accounts, Res};
use pqtlsn_explorer_indexer::{decode_request, decode_seat, mode_name, state_name, Seat};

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

    let (slot, accounts) = program_accounts(&rpc, &program, None)?;
    println!("slot {slot}: {} accounts", accounts.len());

    let requests: Vec<_> = accounts.iter().filter_map(|a| decode_request(&a.data).map(|r| (a, r))).collect();
    println!("requests: {}", requests.len());
    for (a, r) in &requests {
        println!("  {}  {:<10} {} mode={} settled={} nonce={}", a.address, state_name(r.state), r.layout, mode_name(r.mode), r.settled, r.nonce);
        println!("    requester {}  seat {}", b58(&r.requester), b58(&r.seat));
        println!("    fees: prover {} seat {}  slots: created {} deadline {} settled {}", r.prover_fee, r.seat_fee, r.created_slot, r.deadline_slot, r.settle_slot);
        println!("    url {}", r.url);
        match &r.value {
            Some(v) => println!("    value {v:?}"),
            None if r.result_code != 0 => println!("    result code {}", r.result_code),
            None => {}
        }
    }

    let seats: Vec<_> = accounts.iter().filter_map(|a| decode_seat(&a.data).map(|s| (a, s))).collect();
    println!("seats: {}", seats.len());
    for (a, s) in &seats {
        match s {
            Seat::Open { owner, epoch, expiry, retired } => {
                let tag = if *retired { "  (retired layout)" } else { "" };
                println!("  {}  owner {}  epoch {epoch}  expiry slot {expiry}{tag}", a.address, b58(owner))
            }
            Seat::Closed { owner } => println!("  {}  closed, owner {}", a.address, b58(owner)),
        }
    }
    println!("other accounts: {}", accounts.len() - requests.len() - seats.len());
    Ok(())
}
