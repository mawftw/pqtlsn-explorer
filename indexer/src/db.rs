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
    log_cut       INTEGER NOT NULL DEFAULT 0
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
    // An index made before `ix.fields` existed: add the column; `backfill` fills it in.
    let has_fields: bool = db
        .query_row("SELECT COUNT(*) > 0 FROM pragma_table_info('ix') WHERE name = 'fields'", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if !has_fields {
        db.execute_batch("ALTER TABLE ix ADD COLUMN fields TEXT").map_err(|e| e.to_string())?;
    }
    // The same for `tx.log_cut`.
    let has_cut: bool = db
        .query_row("SELECT COUNT(*) > 0 FROM pragma_table_info('tx') WHERE name = 'log_cut'", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if !has_cut {
        db.execute_batch("ALTER TABLE tx ADD COLUMN log_cut INTEGER NOT NULL DEFAULT 0").map_err(|e| e.to_string())?;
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
}

pub struct Ix {
    pub name: String,
    pub tag: u8,
    /// Role (from the wire crate's account list) to address.
    pub accounts: serde_json::Map<String, serde_json::Value>,
    /// The data's fields, for an instruction the wire crate decodes; `{}` for a CreateRequest it
    /// cannot parse.
    pub fields: Option<serde_json::Value>,
}

/// A seat the program logged as not having released the request committed to it.
pub struct Unreleased {
    pub request: String,
    pub seat: String,
}

pub struct TokenChange {
    pub account: String,
    pub mint: String,
    pub decimals: u8,
    pub delta: i64,
}

/// One transaction with its program instructions and token balance changes, all or nothing.
pub fn add_tx(db: &mut Connection, t: &Tx, ixs: &[Ix], tokens: &[TokenChange], unreleased: &[Unreleased]) -> Res<()> {
    let s = db.transaction().map_err(|e| e.to_string())?;
    s.execute(
        "INSERT INTO tx (signature, program, slot, block_time, ok, payer, fee, compute_units, payer_delta, log_cut)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![t.signature, t.program, t.slot, t.block_time, t.ok, t.payer, t.fee, t.compute_units, t.payer_delta, t.log_cut],
    )
    .map_err(|e| e.to_string())?;
    let id = s.last_insert_rowid();
    s.execute("DELETE FROM pending WHERE signature = ?1", [t.signature]).map_err(|e| e.to_string())?;
    for (pos, ix) in ixs.iter().enumerate() {
        let role = |r: &str| ix.accounts.get(r).and_then(|v| v.as_str()).map(String::from);
        s.execute(
            "INSERT INTO ix (tx, pos, name, tag, request, seat, accounts, fields) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![id, pos, ix.name, ix.tag, role("request"), role("seat"), serde_json::Value::Object(ix.accounts.clone()).to_string(), ix.fields.as_ref().map(|f| f.to_string())],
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
    add_unreleased(&s, id, unreleased)?;
    s.commit().map_err(|e| e.to_string())
}

fn add_unreleased(db: &Connection, tx: i64, unreleased: &[Unreleased]) -> Res<()> {
    for e in unreleased {
        db.execute("INSERT OR IGNORE INTO unreleased (tx, request, seat) VALUES (?1, ?2, ?3)", params![tx, e.request, e.seat])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// An index made before `unreleased` (`user_version` 0) or `tx.log_cut` (1) existed: its settlements, to
/// read again once for their logs. Empty once `unreleased_read` has run.
pub fn settles_to_reread(db: &Connection) -> Res<Vec<(i64, String)>> {
    let v: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if v >= 2 {
        return Ok(Vec::new());
    }
    let mut q = db
        .prepare("SELECT DISTINCT tx.id, tx.signature FROM tx JOIN ix ON ix.tx = tx.id WHERE tx.ok AND ix.name = 'SETTLE' ORDER BY tx.id")
        .map_err(|e| e.to_string())?;
    let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// The events of a transaction read again, and whether its log was cut.
pub fn set_unreleased(db: &Connection, tx: i64, unreleased: &[Unreleased], log_cut: bool) -> Res<()> {
    db.execute("UPDATE tx SET log_cut = ?2 WHERE id = ?1", params![tx, log_cut]).map_err(|e| e.to_string())?;
    add_unreleased(db, tx, unreleased)
}

/// Every settlement has been read for its events: new ones are read with them.
pub fn unreleased_read(db: &Connection) -> Res<()> {
    db.execute_batch("PRAGMA user_version = 2").map_err(|e| e.to_string())
}

/// Transactions with a CreateRequest whose fields are not filled in (read before `ix.fields`
/// existed): their id and signature.
pub fn missing_fields(db: &Connection) -> Res<Vec<(i64, String)>> {
    let mut q = db
        .prepare("SELECT DISTINCT t.id, t.signature FROM ix i JOIN tx t ON t.id = i.tx WHERE i.name = 'CREATE_REQUEST' AND i.fields IS NULL")
        .map_err(|e| e.to_string())?;
    let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// Fill in the fields of a transaction's instructions, read again.
pub fn set_fields(db: &Connection, tx: i64, ixs: &[Ix]) -> Res<()> {
    for (pos, ix) in ixs.iter().enumerate() {
        db.execute("UPDATE ix SET fields = ?3 WHERE tx = ?1 AND pos = ?2", params![tx, pos, ix.fields.as_ref().map(|f| f.to_string())])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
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

    /// An index from before `tx.log_cut`: it opens, its settlements are read again once, and the mark
    /// lands on the right transaction.
    #[test]
    fn an_older_index_reads_its_settlements_again_once() {
        let path = std::env::temp_dir().join(format!("pqtlsn-explorer-old-{}.db", std::process::id()));
        let path = path.to_str().unwrap();
        let mut db = open(path).unwrap();
        let ix = || Ix { name: "SETTLE".into(), tag: 12, accounts: serde_json::Map::new(), fields: None };
        for sig in ["S1", "S2"] {
            let t = Tx { signature: sig, program: "P", slot: 1, block_time: Some(1), ok: true, payer: "A", fee: 1, compute_units: None, payer_delta: -1, log_cut: false };
            add_tx(&mut db, &t, &[ix()], &[], &[]).unwrap();
        }
        db.execute_batch("ALTER TABLE tx DROP COLUMN log_cut; PRAGMA user_version = 1").unwrap();
        drop(db);
        let db = open(path).unwrap();
        let again = settles_to_reread(&db).unwrap();
        assert_eq!(again.len(), 2);
        set_unreleased(&db, again[1].0, &[], true).unwrap();
        unreleased_read(&db).unwrap();
        assert!(settles_to_reread(&db).unwrap().is_empty());
        let cut: Vec<String> = db.prepare("SELECT signature FROM tx WHERE log_cut").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
        assert_eq!(cut, ["S2"]);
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
        let t = Tx { signature: "S1", program: "P", slot: 1, block_time: Some(1), ok: true, payer: "A", fee: 5000, compute_units: Some(1), payer_delta: -5000, log_cut: false };
        add_tx(&mut db, &t, &[], &[], &[]).unwrap();
        assert_eq!(pending(&db).unwrap(), ["S2"]);
        assert!(has_tx(&db, "S1").unwrap());
    }
}
