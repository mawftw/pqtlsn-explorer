//! The published history of API measurements, and the one check every run passes before it is published: the weekly
//! measurement (`pqtlsn-explorer-apis history`) and the hourly page build (the indexer's `apis-history`) both compile this
//! file. A run holds only the fields, numbers and words the measurement writes; nothing a server said.

use pqtlsn_sol_wire::account::request as rq;
use serde_json::{json, Value};

/// The only place a published measurement is made from.
pub const WHERE: &str = "GitHub runner";
/// Runs kept: two years of weekly ones.
pub const KEEP: usize = 104;
/// The largest history read.
pub const MAX_BYTES: u64 = 8 << 20;
/// Upstream's names for the groups and the suites the program reads.
pub const GROUP_NAMES: [&str; 3] = ["MLKEM1024", "X25519MLKEM768", "MLKEM768"];
pub const SUITE_NAMES: [&str; 2] = ["TLS_CHACHA20_POLY1305_SHA256", "TLS_AES_128_GCM_SHA256"];

pub const WORKS: &str = "works";
pub const PROBE_LATE: &str = "the probe did not finish in time";
pub const PROBE_FAILED: &str = "the probe failed";
pub const NO_PROBE: &str = "no probe completed";
pub const NO_SUITE: &str = "no cipher suite the program reads";
pub const NOTARIZE_LATE: &str = "the notarization did not finish in time";
pub const NOTARIZE_FAILED: &str = "the notarization failed";
pub const TOO_LARGE: &str = "the answer is larger than the program takes";
pub const NOT_VERIFIED: &str = "the receipt does not verify";
pub const NOT_HTTP: &str = "the answer is not HTTP/1.1";
/// Followed by the status's three digits.
pub const ANSWERED: &str = "the server answered ";
/// Followed by the extractor's own name for its refusal.
pub const REFUSED: &str = "the extractor refuses the answer: ";
const RESULTS: [&str; 10] = [WORKS, PROBE_LATE, PROBE_FAILED, NO_PROBE, NO_SUITE, NOTARIZE_LATE, NOTARIZE_FAILED, TOO_LARGE, NOT_VERIFIED, NOT_HTTP];

/// The published history with a new run at its end. Every run is checked as hostile input, and an error names a run and a
/// row by number only: nothing of what was rejected reaches a log.
pub fn history(published: Option<&str>, run: Option<&str>, now: u64) -> Result<Value, String> {
    let mut runs = match published {
        Some(t) => {
            let v: Value = serde_json::from_str(t).map_err(|_| "the published history is not JSON")?;
            match v.as_object() {
                Some(o) if o.len() == 1 => o["runs"].as_array().ok_or("the published history has no runs")?.clone(),
                _ => return Err("the published history is not one of ours".into()),
            }
        }
        None => Vec::new(),
    };
    if let Some(t) = run {
        runs.push(serde_json::from_str(t).map_err(|_| "the run is not JSON")?);
    }
    let from = runs.len().saturating_sub(KEEP);
    for (i, r) in runs[from..].iter().enumerate() {
        check_run(r, now).map_err(|e| format!("run {i}: {e}"))?;
    }
    Ok(json!({ "runs": runs[from..] }))
}

pub fn check_run(r: &Value, now: u64) -> Result<(), String> {
    let o = r.as_object().ok_or("not an object")?;
    if o.len() != 4 || r["where"] != WHERE {
        return Err("not a run of ours".into());
    }
    let rev = r["upstream"].as_str().unwrap_or_default();
    if rev.len() != 40 || !rev.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err("no upstream commit".into());
    }
    time(&r["started"], now).ok_or("no start")?;
    let rows = r["apis"].as_array().filter(|a| !a.is_empty() && a.len() <= 200).ok_or("no list of APIs")?;
    for (i, row) in rows.iter().enumerate() {
        check_row(row, now).map_err(|e| format!("row {i}: {e}"))?;
    }
    Ok(())
}

/// A time of our runs: after this project began, and not in the future.
fn time(v: &Value, now: u64) -> Option<u64> {
    v.as_u64().filter(|t| (1_790_000_000..=now + 86_400).contains(t))
}

pub fn check_row(r: &Value, now: u64) -> Result<(), &'static str> {
    let o = r.as_object().ok_or("not an object")?;
    let text = |k: &str, max: usize| r[k].as_str().is_some_and(|s| !s.is_empty() && s.len() <= max && s.bytes().all(|b| (b' '..=b'~').contains(&b) && !b"<>\"\\".contains(&b)));
    for k in o.keys() {
        let ok = match k.as_str() {
            "name" | "topic" => text(k, 80),
            "pointer" => text(k, 200) && r[k].as_str().is_some_and(|p| p.starts_with('/')),
            "content_type" => text(k, 100),
            "url" => text(k, rq::MAX_URL) && r[k].as_str().is_some_and(|s| s.starts_with("https://")),
            "terms" => text(k, 300) && r[k].as_str().is_some_and(|s| s.starts_with("https://")),
            "type" => ["number", "string", "bool"].iter().any(|t| r[k] == *t),
            "at" => time(&r[k], now).is_some(),
            "bytes" => r[k].as_u64().is_some_and(|n| n <= 16 << 20),
            "records" => r[k].as_u64().is_some_and(|n| n <= 1 << 20),
            "status" => r[k].as_u64().is_some_and(|s| (100..600).contains(&s)),
            "seconds" => r[k].as_f64().is_some_and(|s| (0.0..=1000.0).contains(&s)),
            "verified" => r[k] == true,
            "group" => GROUP_NAMES.iter().any(|g| r[k] == *g),
            "suite" => SUITE_NAMES.iter().any(|s| r[k] == *s),
            "groups" => r[k].as_array().is_some_and(|a| a.len() <= 3 && a.iter().all(|x| GROUP_NAMES.iter().any(|g| x == g))),
            "result" => result_is_ours(r[k].as_str().unwrap_or_default()),
            _ => false,
        };
        if !ok {
            return Err("a field that is not ours");
        }
    }
    for k in ["at", "name", "topic", "url", "pointer", "type", "terms", "result"] {
        if !o.contains_key(k) {
            return Err("a field missing");
        }
    }
    if r["result"] == WORKS && !["verified", "status", "bytes", "records", "group", "suite", "seconds"].iter().all(|k| o.contains_key(*k)) || r["result"] == WORKS && r["status"] != 200 {
        return Err("works without what shows it");
    }
    Ok(())
}

pub fn result_is_ours(s: &str) -> bool {
    let word = |w: &str| (1..=40).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_alphanumeric());
    RESULTS.contains(&s)
        || s.strip_prefix(ANSWERED).is_some_and(|n| n.len() == 3 && n.bytes().all(|b| b.is_ascii_digit()) && ("100".."600").contains(&n))
        || s.strip_prefix(REFUSED).is_some_and(word)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_797_200_000;

    pub fn run_of(rows: Value) -> String {
        json!({ "where": WHERE, "upstream": "1b44a7ff3c42ac4e00513f4c38f279bebea36476", "started": 1797128822, "apis": rows }).to_string()
    }

    pub fn row() -> Value {
        json!({ "at": 1797128830, "name": "Frankfurter", "topic": "exchange rates", "url": "https://api.frankfurter.dev/v1/latest", "pointer": "/rates/USD",
            "type": "number", "terms": "https://frankfurter.dev/", "groups": ["X25519MLKEM768"], "group": "X25519MLKEM768", "suite": "TLS_CHACHA20_POLY1305_SHA256",
            "seconds": 4.6, "verified": true, "status": 200, "bytes": 1353, "records": 3, "result": "works" })
    }

    #[test]
    fn the_history_keeps_runs_of_ours_and_nothing_else() {
        let one = history(None, Some(&run_of(json!([row()]))), NOW).unwrap();
        let mut down = row();
        down["result"] = "the server answered 503".into();
        down["status"] = 503.into();
        let two = history(Some(&one.to_string()), Some(&run_of(json!([row(), down]))), NOW).unwrap();
        assert_eq!(two["runs"].as_array().unwrap().len(), 2);
        assert_eq!(history(Some(&two.to_string()), None, NOW).unwrap(), two);
        assert_eq!(history(None, None, NOW).unwrap(), json!({ "runs": [] }));
        let mut full = two.clone();
        full["runs"] = json!(vec![two["runs"][0].clone(); KEEP]);
        assert_eq!(history(Some(&full.to_string()), Some(&run_of(json!([row()]))), NOW).unwrap()["runs"].as_array().unwrap().len(), KEEP);
        // A field, a word, a number or a place that is not ours stops the publishing of all of it.
        for (k, v) in [
            ("result", json!("works <script>")), ("result", json!("the server answered 20x")), ("result", json!("the server answered 042")), ("result", json!("the extractor refuses the answer: a b")),
            ("name", json!("<img src=x>")), ("name", json!("x\u{202e}")), ("url", json!("javascript:alert(1)")), ("terms", json!("http://x")), ("pointer", json!("rates")),
            ("group", json!("X25519")), ("groups", json!(["MLKEM768", "x"])), ("status", json!("200")), ("status", json!(null)), ("status", json!(42)), ("seconds", json!(-1)),
            ("seconds", json!(5000)), ("ip", json!("192.0.2.1")), ("verified", json!("yes")), ("verified", json!(false)), ("pointer", json!("")), ("type", json!("object")),
            ("at", json!(4_000_000_000u64)), ("at", json!(5)),
        ] {
            let mut r = row();
            r[k] = v.clone();
            assert!(history(None, Some(&run_of(json!([r]))), NOW).is_err(), "{k} {v}");
        }
        for k in ["result", "status", "verified", "name"] {
            let mut r = row();
            r.as_object_mut().unwrap().remove(k);
            assert!(history(None, Some(&run_of(json!([r]))), NOW).is_err(), "without {k}");
        }
        for bad in [run_of(json!([row()])).replace(WHERE, "a laptop"), run_of(json!([row()])).replace("1b44a7ff", "1B44A7FF"), run_of(json!([])), run_of(json!([row()])).replace("1797128822", "9797128822"), "[]".into(), "{".into()] {
            assert!(history(None, Some(&bad), NOW).is_err(), "{bad}");
        }
        for bad in [r#"{"runs": "x"}"#, r#"{"runs": [], "notes": "x"}"#, r#"{"runs": []}{"runs": []}"#] {
            assert!(history(Some(bad), None, NOW).is_err(), "{bad}");
        }
        // Nothing of what was rejected is in the error.
        let mut r = row();
        r["name"] = "198.51.100.7 <x>".into();
        assert_eq!(history(None, Some(&run_of(json!([row(), r]))), NOW).unwrap_err(), "run 0: row 1: a field that is not ours");
    }
}
