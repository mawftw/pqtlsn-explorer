//! Keep every change to the program's accounts, as it happens.
//!
//!   watch --program ID [--rpc URL] [--ws URL] [--db FILE] [--out FILE]
//!
//! Subscribes with `programSubscribe` at `confirmed` first, then reads every account once
//! (`getProgramAccounts`), so nothing that changes between the two is lost. Each change goes into
//! the index (`db.rs`) decoded, with the account's latest raw bytes, so it can be decoded again when
//! a layout changes. Closed accounts are recorded too: a request account vanishes when it is closed.
//! With `--out`, each change is also one JSON line in FILE with its raw bytes (base64), the input of
//! `scripts/check-wasm.mjs`.

use base64::Engine;
use pqtlsn_explorer_indexer::db;
use pqtlsn_explorer_indexer::rpc::{describe, parse_account, program_accounts, summary, Account, Res};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use tungstenite::Message;

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let program = arg("--program").ok_or("usage: watch --program ID [--rpc URL] [--ws URL] [--db FILE] [--out FILE]")?;
    let rpc = arg("--rpc").unwrap_or_else(|| "http://127.0.0.1:18899".into());
    let ws = arg("--ws").unwrap_or_else(|| "ws://127.0.0.1:18900".into());
    let path = arg("--db").unwrap_or_else(|| "index.db".into());
    let file = match arg("--out") {
        Some(out) => Some(std::fs::OpenOptions::new().create(true).append(true).open(&out).map_err(|e| format!("{out}: {e}"))?),
        None => None,
    };
    let mut log = Log { db: db::open(&path)?, program: program.clone(), file, last: HashMap::new() };

    let (mut socket, _) = tungstenite::connect(ws.as_str()).map_err(|e| format!("{ws}: {e}"))?;
    let sub = json!({
        "jsonrpc": "2.0", "id": 1, "method": "programSubscribe",
        "params": [program, { "encoding": "base64", "commitment": "confirmed" }],
    });
    socket.send(Message::Text(sub.to_string().into())).map_err(|e| e.to_string())?;
    eprintln!("subscribed to {program} at {ws}, writing {path}");

    // A closed account is no longer the program's, so `programSubscribe` never reports the close.
    // Each account seen also gets its own `accountSubscribe`, which does.
    let mut subs = Subs { next_id: 2, pending: HashMap::new(), active: HashMap::new(), watched: HashSet::new() };

    let (slot, accounts) = program_accounts(&rpc, &program, None)?;
    for a in &accounts {
        log.keep(slot, "snapshot", a)?;
        subs.watch(&mut socket, &a.address)?;
    }
    eprintln!("snapshot at slot {slot}: {} accounts", accounts.len());

    loop {
        let msg = socket.read().map_err(|e| e.to_string())?;
        let Message::Text(text) = msg else { continue };
        let v: Value = serde_json::from_str(text.as_str()).map_err(|e| e.to_string())?;
        // The answer to one of our accountSubscribe calls: its subscription id.
        if let (Some(id), Some(sub)) = (v["id"].as_u64(), v["result"].as_u64()) {
            if let Some(addr) = subs.pending.remove(&id) {
                subs.active.insert(sub, addr);
            }
            continue;
        }
        let r = &v["params"]["result"];
        let slot = r["context"]["slot"].as_u64().unwrap_or(0);
        match v["method"].as_str() {
            Some("programNotification") => {
                let a = parse_account(&r["value"]["pubkey"], &r["value"]["account"])?;
                log.keep(slot, "program", &a)?;
                subs.watch(&mut socket, &a.address)?;
            }
            Some("accountNotification") => {
                let Some(addr) = v["params"]["subscription"].as_u64().and_then(|s| subs.active.get(&s)) else { continue };
                let a = parse_account(&json!(addr), &r["value"])?;
                log.keep(slot, "account", &a)?;
            }
            _ => {}
        }
    }
}

type Socket = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>;

struct Subs {
    next_id: u64,
    /// Request id of an accountSubscribe call not answered yet, to the address it is for.
    pending: HashMap<u64, String>,
    /// Subscription id to address.
    active: HashMap<u64, String>,
    watched: HashSet<String>,
}

impl Subs {
    fn watch(&mut self, socket: &mut Socket, address: &str) -> Res<()> {
        if !self.watched.insert(address.to_string()) {
            return Ok(());
        }
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({
            "jsonrpc": "2.0", "id": id, "method": "accountSubscribe",
            "params": [address, { "encoding": "base64", "commitment": "confirmed" }],
        });
        socket.send(Message::Text(req.to_string().into())).map_err(|e| e.to_string())?;
        self.pending.insert(id, address.to_string());
        Ok(())
    }
}

struct Log {
    db: rusqlite::Connection,
    program: String,
    file: Option<std::fs::File>,
    /// The last bytes kept per address, so an unchanged account is not written twice.
    last: HashMap<String, (u64, Vec<u8>)>,
}

impl Log {
    fn keep(&mut self, slot: u64, source: &str, a: &Account) -> Res<()> {
        let now = (a.lamports, a.data.clone());
        if self.last.get(&a.address) == Some(&now) {
            return Ok(());
        }
        let d = describe(a);
        db::add_change(&self.db, &self.program, &a.address, slot, a.lamports, &a.data, &d)?;
        if let Some(file) = &mut self.file {
            let line = json!({
                "slot": slot,
                "source": source,
                "address": a.address,
                "lamports": a.lamports,
                "account": d,
                "data": base64::engine::general_purpose::STANDARD.encode(&a.data),
            });
            writeln!(file, "{line}").map_err(|e| e.to_string())?;
        }
        println!("slot {slot:>6}  {}", summary(a, &d));
        self.last.insert(a.address.clone(), now);
        Ok(())
    }
}
