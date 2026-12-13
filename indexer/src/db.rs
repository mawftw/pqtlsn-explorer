//! The index: one SQLite file that `backfill` and `watch` both write and `stats` reads.
//!
//! What it keeps is what history and stats need, decoded, not every byte: a transaction once, each
//! program instruction with its accounts named, the token balance changes of each transaction, and
//! each account change as its decoded JSON. Raw bytes are kept only for the last version of each
//! account (enough to decode it again when a layout changes); the ledger still holds the rest, and
//! `backfill` can read it again.

use crate::rpc::Res;
use rusqlite::{params, Connection, OptionalExtension};

const SCHEMA: &str = "
-- A signature is 88 characters: kept once here, other tables point at `id`.
CREATE TABLE IF NOT EXISTS tx (
    id         INTEGER PRIMARY KEY,
    signature  TEXT NOT NULL UNIQUE,
    program    TEXT NOT NULL,
    slot       INTEGER NOT NULL,
    block_time INTEGER,
    ok         INTEGER NOT NULL,
    -- What the transaction cost whoever paid for it: the fee payer, the fee (lamports), the compute
    -- units it used, and the payer's whole SOL change (fee plus rent deposited or returned).
    payer         TEXT NOT NULL,
    fee           INTEGER NOT NULL,
    compute_units INTEGER,
    payer_delta   INTEGER NOT NULL,
    -- The node cut the transaction's log short: events the program logged may be missing.
    log_cut       INTEGER NOT NULL DEFAULT 0,
    -- Its place in its block: with `slot`, the order the chain ran it in (`id` is the order we read it in).
    position      INTEGER,
    -- What was kept of it: `VERSION` when it was read. One of an older version is read again.
    version       INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS ix (
    tx        INTEGER NOT NULL REFERENCES tx(id),
    pos       INTEGER NOT NULL,
    name      TEXT NOT NULL,
    tag       INTEGER NOT NULL,
    request   TEXT,
    seat      TEXT,
    accounts  TEXT NOT NULL,
    -- The instruction data's fields, where the wire crate decodes them (CreateRequest: its terms).
    fields    TEXT,
    -- The compute units this call used, with what it called; none where the log does not say.
    units     INTEGER,
    PRIMARY KEY (tx, pos)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS ix_request ON ix(request);
CREATE TABLE IF NOT EXISTS token_change (
    tx        INTEGER NOT NULL REFERENCES tx(id),
    account   TEXT NOT NULL,
    mint      TEXT NOT NULL,
    decimals  INTEGER NOT NULL,
    delta     INTEGER NOT NULL,
    PRIMARY KEY (tx, account)
) WITHOUT ROWID;
-- Every account whose SOL the transaction changed (lamports): rent goes back to the one who put it down, whoever pays for
-- the transaction that returns it.
CREATE TABLE IF NOT EXISTS sol_change (
    tx        INTEGER NOT NULL REFERENCES tx(id),
    account   TEXT NOT NULL,
    delta     INTEGER NOT NULL,
    PRIMARY KEY (tx, account)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS change (
    program TEXT NOT NULL,
    address TEXT NOT NULL,
    slot    INTEGER NOT NULL,
    kind    TEXT NOT NULL,
    decoded TEXT NOT NULL,
    PRIMARY KEY (address, slot)
);
CREATE TABLE IF NOT EXISTS raw (
    address  TEXT PRIMARY KEY,
    slot     INTEGER NOT NULL,
    lamports INTEGER NOT NULL,
    data     BLOB NOT NULL
);
-- The program's own `pqtlsn/unreleased` events: the seat that did not release a request committed to it.
CREATE TABLE IF NOT EXISTS unreleased (
    tx      INTEGER NOT NULL,
    request TEXT NOT NULL,
    seat    TEXT NOT NULL,
    PRIMARY KEY (tx, request)
) WITHOUT ROWID;
-- The program's own `pqtlsn/request` events: what it logs when a request concludes, and again when it settles, each
-- with the instruction that logged it (`ix`). `state` and `code` are upstream's `account::request` states and result
-- codes, `value` the first answer: any bytes at all.
CREATE TABLE IF NOT EXISTS request_event (
    tx        INTEGER NOT NULL,
    pos       INTEGER NOT NULL,
    settled   INTEGER NOT NULL,
    state     INTEGER NOT NULL,
    code      INTEGER NOT NULL,
    request   TEXT NOT NULL,
    seat      TEXT,
    submitter TEXT,
    value     BLOB NOT NULL,
    PRIMARY KEY (tx, pos)
) WITHOUT ROWID;
-- A finalized signature whose transaction the endpoint did not return: read again on each run
-- until it is kept, so a missed SETTLE cannot leave a request open for good.
CREATE TABLE IF NOT EXISTS pending (
    signature TEXT PRIMARY KEY
);
-- Which upstream commit the transactions from a slot on were decoded with (the program can be
-- upgraded in place: `deploy.rs`), up to the next row's slot.
CREATE TABLE IF NOT EXISTS build (
    from_slot INTEGER PRIMARY KEY,
    rev       TEXT NOT NULL
);
-- When `backfill` last read the program's whole list of signatures (Unix time): one row.
CREATE TABLE IF NOT EXISTS last_read (
    id   INTEGER PRIMARY KEY CHECK (id = 0),
    time INTEGER NOT NULL
);
";

pub fn open(path: &str) -> Res<Connection> {
    let db = Connection::open(path).map_err(|e| format!("{path}: {e}"))?;
    // WAL lets `stats` read while `watch` writes.
    db.pragma_update(None, "journal_mode", "WAL").map_err(|e| e.to_string())?;
    db.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
    // Columns an older index lacks: `backfill` reads its transactions again to fill them in.
    for (table, column, kind) in [("ix", "fields", "TEXT"), ("tx", "log_cut", "INTEGER NOT NULL DEFAULT 0"), ("tx", "position", "INTEGER"), ("ix", "units", "INTEGER"), ("tx", "version", "INTEGER NOT NULL DEFAULT 0")] {
        let has: bool = db
            .query_row("SELECT COUNT(*) > 0 FROM pragma_table_info(?1) WHERE name = ?2", [table, column], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if !has {
            db.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {kind}")).map_err(|e| e.to_string())?;
        }
    }
    Ok(db)
}

/// Whether a transaction is already in the index.
pub fn has_tx(db: &Connection, signature: &str) -> Res<bool> {
    db.query_row("SELECT 1 FROM tx WHERE signature = ?1", [signature], |_| Ok(()))
        .optional()
        .map(|r| r.is_some())
        .map_err(|e| e.to_string())
}

/// Remember a signature to read again (see the `pending` table).
pub fn add_pending(db: &Connection, signature: &str) -> Res<()> {
    db.execute("INSERT OR IGNORE INTO pending (signature) VALUES (?1)", [signature]).map(|_| ()).map_err(|e| e.to_string())
}

/// The signatures to read again, in the order they were missed.
pub fn pending(db: &Connection) -> Res<Vec<String>> {
    let mut q = db.prepare("SELECT signature FROM pending ORDER BY rowid").map_err(|e| e.to_string())?;
    let rows = q.query_map([], |r| r.get(0)).map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// The index holds every transaction the endpoint listed at `time`, but those `pending`.
pub fn set_last_read(db: &Connection, time: i64) -> Res<()> {
    db.execute("INSERT INTO last_read (id, time) VALUES (0, ?1) ON CONFLICT (id) DO UPDATE SET time = ?1", [time]).map(|_| ()).map_err(|e| e.to_string())
}

/// From `slot` on, the program is the build of upstream's `rev`.
pub fn set_build(db: &Connection, slot: u64, rev: &str) -> Res<()> {
    db.execute("INSERT INTO build (from_slot, rev) VALUES (?1, ?2) ON CONFLICT (from_slot) DO UPDATE SET rev = ?2", params![slot, rev]).map(|_| ()).map_err(|e| e.to_string())
}

pub struct Tx<'a> {
    pub signature: &'a str,
    pub program: &'a str,
    pub slot: u64,
    pub block_time: Option<i64>,
    pub ok: bool,
    pub payer: &'a str,
    pub fee: u64,
    pub compute_units: Option<u64>,
    pub payer_delta: i64,
    pub log_cut: bool,
    pub position: Option<u64>,
}

pub struct Ix {
    pub name: String,
    pub tag: u8,
    /// Role (from the wire crate's account list) to address.
    pub accounts: serde_json::Map<String, serde_json::Value>,
    /// The data's fields, for an instruction the wire crate decodes; `{}` for a CreateRequest it
    /// cannot parse.
    pub fields: Option<serde_json::Value>,
    /// The compute units the call used, where the log says so.
    pub units: Option<u64>,
}

/// A seat the program logged as not having released the request committed to it.
pub struct Unreleased {
    pub request: String,
    pub seat: String,
}

/// A `pqtlsn/request` event: what the program logs when a request concludes, and again when it settles.
#[derive(Debug, Clone, PartialEq)]
pub struct RequestEvent {
    /// Which of the transaction's program instructions logged it.
    pub pos: usize,
    /// Logged by the settlement; otherwise by what concluded the request (an `Open`, or a sealed one's `Release`).
    pub settled: bool,
    /// The request's state and result code after the instruction.
    pub state: u8,
    pub code: u32,
    pub request: String,
    /// The seat that served it and the key that committed it; none for a request nothing committed.
    pub seat: Option<String>,
    pub submitter: Option<String>,
    /// The first answer, as the server or the requester's query made it: any bytes at all.
    pub value: Vec<u8>,
}

pub struct TokenChange {
    pub account: String,
    pub mint: String,
    pub decimals: u8,
    pub delta: i64,
}

pub struct SolChange {
    pub account: String,
    pub delta: i64,
}

/// One transaction with its program instructions and balance changes, all or nothing.
pub fn add_tx(db: &mut Connection, t: &Tx, ixs: &[Ix], tokens: &[TokenChange], sol: &[SolChange], unreleased: &[Unreleased], requests: &[RequestEvent]) -> Res<()> {
    let s = db.transaction().map_err(|e| e.to_string())?;
    // One read again takes the place of what was kept of it.
    let id: Option<i64> = s.query_row("SELECT id FROM tx WHERE signature = ?1", [t.signature], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
    if let Some(id) = id {
        for sql in ["DELETE FROM ix WHERE tx = ?1", "DELETE FROM token_change WHERE tx = ?1", "DELETE FROM sol_change WHERE tx = ?1", "DELETE FROM unreleased WHERE tx = ?1", "DELETE FROM request_event WHERE tx = ?1", "DELETE FROM tx WHERE id = ?1"] {
            s.execute(sql, [id]).map_err(|e| e.to_string())?;
        }
    }
    s.execute(
        "INSERT INTO tx (id, signature, program, slot, block_time, ok, payer, fee, compute_units, payer_delta, log_cut, position, version)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![id, t.signature, t.program, t.slot, t.block_time, t.ok, t.payer, t.fee, t.compute_units, t.payer_delta, t.log_cut, t.position, VERSION],
    )
    .map_err(|e| e.to_string())?;
    let id = s.last_insert_rowid();
    s.execute("DELETE FROM pending WHERE signature = ?1", [t.signature]).map_err(|e| e.to_string())?;
    for (pos, ix) in ixs.iter().enumerate() {
        let role = |r: &str| ix.accounts.get(r).and_then(|v| v.as_str()).map(String::from);
        s.execute(
            "INSERT INTO ix (tx, pos, name, tag, request, seat, accounts, fields, units) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![id, pos, ix.name, ix.tag, role("request"), role("seat"), serde_json::Value::Object(ix.accounts.clone()).to_string(), ix.fields.as_ref().map(|f| f.to_string()), ix.units],
        )
        .map_err(|e| e.to_string())?;
    }
    for c in tokens {
        s.execute(
            "INSERT INTO token_change (tx, account, mint, decimals, delta) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, c.account, c.mint, c.decimals, c.delta],
        )
        .map_err(|e| e.to_string())?;
    }
    for c in sol {
        s.execute("INSERT INTO sol_change (tx, account, delta) VALUES (?1, ?2, ?3)", params![id, c.account, c.delta]).map_err(|e| e.to_string())?;
    }
    for e in unreleased {
        s.execute("INSERT OR IGNORE INTO unreleased (tx, request, seat) VALUES (?1, ?2, ?3)", params![id, e.request, e.seat]).map_err(|e| e.to_string())?;
    }
    for e in requests {
        s.execute(
            "INSERT INTO request_event (tx, pos, settled, state, code, request, seat, submitter, value) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![id, e.pos, e.settled, e.state, e.code, e.request, e.seat, e.submitter, e.value],
        )
        .map_err(|e| e.to_string())?;
    }
    s.commit().map_err(|e| e.to_string())
}

/// What the index holds of each transaction, counted up when that grows.
const VERSION: i64 = 5;

/// The signatures an older version of this index kept, to read again: a run that stops midway goes on from there.
pub fn to_reread(db: &Connection) -> Res<Vec<String>> {
    let mut q = db.prepare("SELECT signature FROM tx WHERE version < ?1 ORDER BY id").map_err(|e| e.to_string())?;
    let rows = q.query_map([VERSION], |r| r.get(0)).map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// One account change seen by `watch`: kept unless it decodes the same as the last one kept for
/// that address (a restart reads every account again). The raw bytes replace the previous ones,
/// except on close, which has none.
pub fn add_change(db: &Connection, program: &str, address: &str, slot: u64, lamports: u64, data: &[u8], decoded: &serde_json::Value) -> Res<bool> {
    let kind = decoded["kind"].as_str().unwrap_or("").to_string();
    let decoded = decoded.to_string();
    let last: Option<String> = db
        .query_row("SELECT decoded FROM change WHERE address = ?1 ORDER BY slot DESC LIMIT 1", [address], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    if lamports > 0 {
        db.execute(
            "INSERT INTO raw (address, slot, lamports, data) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(address) DO UPDATE SET slot = ?2, lamports = ?3, data = ?4 WHERE ?2 >= slot",
            params![address, slot, lamports, data],
        )
        .map_err(|e| e.to_string())?;
    }
    if last.as_deref() == Some(decoded.as_str()) {
        return Ok(false);
    }
    db.execute(
        "INSERT OR IGNORE INTO change (program, address, slot, kind, decoded) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![program, address, slot, kind, decoded],
    )
    .map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tx(signature: &str, position: Option<u64>) -> Tx<'_> {
        Tx { signature, program: "P", slot: 1, block_time: Some(1), ok: true, payer: "A", fee: 5000, compute_units: Some(1), payer_delta: -5000, log_cut: false, position }
    }

    /// An index from before the columns and events added since: it opens, its transactions are read again once, and each
    /// takes its own place (also one that already had its position, as the version before this one kept it), with nothing of what was kept before left beside it.
    #[test]
    fn an_older_index_reads_its_transactions_again_once() {
        let path = std::env::temp_dir().join(format!("pqtlsn-explorer-old-{}.db", std::process::id()));
        let path = path.to_str().unwrap();
        let mut db = open(path).unwrap();
        let ix = |units| Ix { name: "SETTLE".into(), tag: 12, accounts: serde_json::Map::new(), fields: None, units };
        let moved = || [TokenChange { account: "T".into(), mint: "M".into(), decimals: 6, delta: 1 }];
        let rent = || [SolChange { account: "A".into(), delta: -5000 }];
        let missed = || [Unreleased { request: "R".into(), seat: "S".into() }];
        let event = || [RequestEvent { pos: 0, settled: true, state: 4, code: 0, request: "R".into(), seat: None, submitter: None, value: vec![0xff] }];
        for sig in ["S1", "S2"] {
            add_tx(&mut db, &tx(sig, None), &[ix(None), ix(None)], &moved(), &rent(), &missed(), &event()).unwrap();
        }
        db.execute_batch("ALTER TABLE tx DROP COLUMN version; DROP TABLE request_event; DROP TABLE sol_change; UPDATE tx SET position = 5 WHERE signature = 'S1';
             ALTER TABLE tx DROP COLUMN log_cut; ALTER TABLE ix DROP COLUMN units; ALTER TABLE ix DROP COLUMN fields").unwrap();
        drop(db);
        let mut db = open(path).unwrap();
        // The version just before this one is an older one too.
        db.execute("UPDATE tx SET version = ?1 WHERE signature = 'S2'", [4]).unwrap();
        assert_eq!(to_reread(&db).unwrap(), ["S1", "S2"]);
        add_tx(&mut db, &tx("S1", Some(7)), &[ix(Some(9))], &moved(), &rent(), &missed(), &event()).unwrap();
        // A run that stopped here goes on with the other.
        assert_eq!(to_reread(&db).unwrap(), ["S2"]);
        add_tx(&mut db, &tx("S2", Some(8)), &[ix(Some(9))], &moved(), &rent(), &[], &[]).unwrap();
        assert!(to_reread(&db).unwrap().is_empty());
        let count = |table: &str| db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(["tx", "ix", "token_change", "sol_change", "unreleased", "request_event"].map(count), [2, 2, 2, 2, 1, 1]);
        assert_eq!(count("tx WHERE id = 1 AND signature = 'S1' AND position = 7"), 1);
        drop(db);
        for end in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{path}{end}"));
        }
    }

    /// A signature the endpoint did not return stays pending until its transaction is kept.
    #[test]
    fn pending_until_kept() {
        let mut db = open(":memory:").unwrap();
        add_pending(&db, "S1").unwrap();
        add_pending(&db, "S2").unwrap();
        add_pending(&db, "S1").unwrap();
        assert_eq!(pending(&db).unwrap(), ["S1", "S2"]);
        add_tx(&mut db, &tx("S1", Some(0)), &[], &[], &[], &[], &[]).unwrap();
        assert_eq!(pending(&db).unwrap(), ["S2"]);
        assert!(has_tx(&db, "S1").unwrap());
    }
}
