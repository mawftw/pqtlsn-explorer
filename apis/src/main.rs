//! Which public web APIs work with pqtlsn. For each API of `apis.json`, upstream's `pqtlsn` probes the server (nine short
//! connections, one for each post-quantum group and cipher suite, each asking for `GET /`) and notarizes one request for the
//! API's address, with the notary in the same process as the prover; this program verifies the receipt and reads the response
//! as sol-pqtlsn would: its limits, its extractor, the value the question names.
//!
//!     pqtlsn-explorer-apis measure <pqtlsn binary> > run.json
//!     pqtlsn-explorer-apis history <published apis.json | none> <run.json | none> > apis.json
//!
//! What a server answers is hostile input. Every step has a time limit, a receipt a size limit, and nothing a server wrote
//! is in the results: only numbers and words of ours, which `history` checks again before anything is published. Measuring
//! runs on GitHub Actions only, so that a measurement says nothing about where its maintainer is.

use pqtlsn_mpc::receipt::Receipt;
use pqtlsn_sol_extract::{Extractor, Query, Seg, TYPE_BOOL, TYPE_NUMBER, TYPE_STRING};
use pqtlsn_sol_wire::account::request as rq;
use serde_json::{json, Value};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const APIS: &str = include_str!("../apis.json");
/// A probe is nine short connections, a notarization one; a server that has not finished by then counts as not answering.
const PROBE_LIMIT: Duration = Duration::from_secs(60);
const NOTARIZE_LIMIT: Duration = Duration::from_secs(90);
/// The largest receipt read: the chain takes a response of 66,580 bytes, and a receipt is little more than the session's records.
const RECEIPT_LIMIT: u64 = 4 << 20;
/// Between two servers.
const PAUSE: Duration = Duration::from_secs(2);

/// What upstream calls the groups and the suites the program can read, and its names for them on the command line.
const GROUPS: [(&str, &str); 3] = [("MLKEM1024", "pure"), ("X25519MLKEM768", "hybrid"), ("MLKEM768", "mlkem768")];
const SUITES: [(&str, &str); 2] = [("TLS_CHACHA20_POLY1305_SHA256", "chacha20"), ("TLS_AES_128_GCM_SHA256", "aes128")];

/// The only place a published measurement is made from.
const WHERE: &str = "GitHub runner";
/// Runs kept: two years of weekly ones.
const KEEP: usize = 104;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let read = |p: &str| (p != "none").then(|| std::fs::read_to_string(p).unwrap_or_else(|e| fail(&format!("{p}: {e}"))));
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["measure", pqtlsn] => {
            if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
                fail("measurements are made on GitHub Actions only");
            }
            println!("{}", measure_all(pqtlsn));
        }
        ["history", published, run] => match history(read(published).as_deref(), read(run).as_deref()) {
            Ok(h) => println!("{h}"),
            Err(e) => fail(&e),
        },
        _ => fail("usage: pqtlsn-explorer-apis measure <pqtlsn> | history <published apis.json | none> <run.json | none>"),
    }
}

fn fail(e: &str) -> ! {
    eprintln!("{e}");
    std::process::exit(2);
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn measure_all(pqtlsn: &str) -> Value {
    let started = now();
    let apis: Vec<Value> = serde_json::from_str(APIS).expect("apis.json is tested");
    let mut rows = Vec::new();
    for api in &apis {
        let mut row = measure(pqtlsn, api);
        for k in ["name", "topic", "url", "pointer", "type", "terms"] {
            row[k] = api[k].clone();
        }
        eprintln!("{}", row);
        rows.push(row);
        std::thread::sleep(PAUSE);
    }
    json!({ "where": WHERE, "upstream": env!("PQTLSN_REV"), "started": started, "apis": rows })
}

/// The published history with a new run at its end, every run checked as hostile input: what is published holds only the
/// fields, numbers and words this program writes.
fn history(published: Option<&str>, run: Option<&str>) -> Result<Value, String> {
    let mut runs = match published {
        Some(t) => serde_json::from_str::<Value>(t).map_err(|e| format!("the published history: {e}"))?["runs"].as_array().ok_or("the published history has no runs")?.clone(),
        None => Vec::new(),
    };
    if let Some(t) = run {
        runs.push(serde_json::from_str(t).map_err(|e| format!("the run: {e}"))?);
    }
    for (i, r) in runs.iter().enumerate() {
        check_run(r).map_err(|e| format!("run {i}: {e}"))?;
    }
    let from = runs.len().saturating_sub(KEEP);
    Ok(json!({ "runs": runs[from..] }))
}

const RESULTS: [&str; 9] = [
    "works",
    "the server did not answer in time",
    "no post-quantum group",
    "no cipher suite the program reads",
    "the notarization did not finish in time",
    "the notarization failed",
    "the answer is larger than the program takes",
    "the receipt does not verify",
    "the answer is not HTTP/1.1",
];

fn check_run(r: &Value) -> Result<(), String> {
    let o = r.as_object().ok_or("not an object")?;
    if o.len() != 4 || r["where"] != WHERE {
        return Err("not a run of ours".into());
    }
    let rev = r["upstream"].as_str().unwrap_or_default();
    if rev.len() != 40 || !rev.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err("no upstream commit".into());
    }
    r["started"].as_u64().ok_or("no start")?;
    let rows = r["apis"].as_array().filter(|a| a.len() <= 200).ok_or("no list of APIs")?;
    for row in rows {
        check_row(row).map_err(|e| format!("{}: {e}", row["name"].as_str().unwrap_or("an API")))?;
    }
    Ok(())
}

fn check_row(r: &Value) -> Result<(), String> {
    let o = r.as_object().ok_or("not an object")?;
    let text = |k: &str, max: usize| r[k].as_str().filter(|s| !s.is_empty() && s.len() <= max && s.bytes().all(|b| (b' '..=b'~').contains(&b) && !b"<>\"".contains(&b)));
    for (k, max) in [("name", 80), ("topic", 80), ("pointer", 200)] {
        text(k, max).ok_or(format!("bad {k}"))?;
    }
    for (k, max) in [("url", rq::MAX_URL), ("terms", 300)] {
        text(k, max).filter(|s| s.starts_with("https://")).ok_or(format!("bad {k}"))?;
    }
    for k in o.keys() {
        let ok = match k.as_str() {
            "name" | "topic" | "pointer" | "url" | "terms" => true,
            "type" => ["number", "string", "bool"].iter().any(|t| r[k] == *t),
            "at" | "bytes" | "records" => r[k].as_u64().is_some(),
            "status" => r[k].as_u64().is_some_and(|s| (100..1000).contains(&s)),
            "seconds" => r[k].as_f64().is_some_and(|s| (0.0..10_000.0).contains(&s)),
            "verified" => r[k].is_boolean(),
            "group" => GROUPS.iter().any(|g| r[k] == g.0),
            "suite" => SUITES.iter().any(|s| r[k] == s.0),
            "groups" => r[k].as_array().is_some_and(|a| a.len() <= 3 && a.iter().all(|x| GROUPS.iter().any(|g| *x == g.0))),
            "result" => result_is_ours(r[k].as_str().unwrap_or_default()),
            _ => false,
        };
        if !ok {
            return Err(format!("bad {k}"));
        }
    }
    for k in ["at", "type", "result"] {
        o.get(k).ok_or(format!("no {k}"))?;
    }
    Ok(())
}

fn result_is_ours(s: &str) -> bool {
    let word = |w: &str| (1..=40).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_alphanumeric());
    RESULTS.contains(&s)
        || s.strip_prefix("the server answered ").is_some_and(|n| n.len() == 3 && n.bytes().all(|b| b.is_ascii_digit()))
        || s.strip_prefix("the extractor refuses the answer: ").is_some_and(word)
}

fn measure(pqtlsn: &str, api: &Value) -> Value {
    let url = api["url"].as_str().unwrap_or_default();
    let at = now();
    let probed = run(Command::new(pqtlsn).args(["--json", "probe", host(url)]), PROBE_LIMIT);
    let found = match &probed {
        Ok((out, _)) => handshakes(out),
        Err(_) => return json!({ "at": at, "result": "the server did not answer in time" }),
    };
    let groups: Vec<&str> = GROUPS.iter().map(|g| g.0).filter(|g| found.iter().any(|f| f.0 == *g)).collect();
    let mut row = json!({ "at": at, "groups": groups });
    // The order upstream's client prefers.
    let pick = GROUPS.iter().flat_map(|g| SUITES.iter().map(move |s| (g, s))).find(|(g, s)| found.contains(&(g.0, s.0)));
    let Some((group, suite)) = pick else {
        row["result"] = if groups.is_empty() { "no post-quantum group" } else { "no cipher suite the program reads" }.into();
        return row;
    };
    (row["group"], row["suite"]) = (group.0.into(), suite.0.into());

    let receipt = std::env::temp_dir().join("receipt.pqtlsn");
    std::fs::remove_file(&receipt).ok();
    let done = run(Command::new(pqtlsn).args(["notarize", url, "--disclose", "--group", group.1, "--suite", suite.1, "-o"]).arg(&receipt), NOTARIZE_LIMIT);
    let Ok((_, took)) = done else {
        row["result"] = match done {
            Err(Failed::Late) => "the notarization did not finish in time",
            _ => "the notarization failed",
        }
        .into();
        return row;
    };
    row["seconds"] = ((took.as_secs_f64() * 10.0).round() / 10.0).into();
    let size = std::fs::metadata(&receipt).map_or(u64::MAX, |m| m.len());
    if size > RECEIPT_LIMIT {
        row["result"] = "the answer is larger than the program takes".into();
        return row;
    }
    let read = std::fs::read(&receipt).map_err(|e| e.to_string()).and_then(|b| read_receipt(&b, host(url)));
    let (response, lens) = match read {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{:?}", short(&e));
            row["result"] = "the receipt does not verify".into();
            return row;
        }
    };
    row["verified"] = true.into();
    for (k, v) in judge(&response, &lens, &question(api).expect("apis.json is tested")) {
        row[k] = v;
    }
    row
}

enum Failed {
    Late,
    Ended,
}

/// A command's standard output and how long it took. Its time is limited, it sees none of our environment, and what it
/// writes on standard error goes to the log quoted: a server's words must not read as instructions to the runner.
fn run(c: &mut Command, limit: Duration) -> Result<(Vec<u8>, Duration), Failed> {
    let dir = std::env::temp_dir();
    let (out, err) = (dir.join("out"), dir.join("err"));
    let file = |p: &std::path::Path| std::fs::File::create(p).map(Stdio::from).expect("the temporary directory is writable");
    let start = Instant::now();
    let mut child = c.env_clear().stdin(Stdio::null()).stdout(file(&out)).stderr(file(&err)).spawn().expect("the pqtlsn binary runs");
    let status = loop {
        match child.try_wait().expect("a child can be waited for") {
            Some(s) => break Some(s),
            None if start.elapsed() > limit => {
                child.kill().ok();
                child.wait().ok();
                break None;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let took = start.elapsed();
    match status {
        Some(s) if s.success() => std::fs::read(&out).map(|o| (o, took)).map_err(|_| Failed::Ended),
        s => {
            eprintln!("{:?}", short(&String::from_utf8_lossy(&std::fs::read(&err).unwrap_or_default())));
            Err(if s.is_none() { Failed::Late } else { Failed::Ended })
        }
    }
}

/// The end of a message, where the reason is.
fn short(s: &str) -> String {
    let skip = s.chars().count().saturating_sub(400);
    s.chars().skip(skip).collect()
}

/// The groups and suites a probe completed, as our own names for them.
fn handshakes(probe: &[u8]) -> Vec<(&'static str, &'static str)> {
    let v: Value = serde_json::from_slice(probe).unwrap_or_default();
    let rows = v["probes"].as_array().cloned().unwrap_or_default();
    let known = |list: &[&'static str], v: &Value| list.iter().find(|n| v == **n).copied();
    rows.iter()
        .filter(|r| r["supported"] == true)
        .filter_map(|r| {
            let suites = [SUITES[0].0, SUITES[1].0, "TLS_AES_256_GCM_SHA384"];
            Some((known(&GROUPS.map(|g| g.0), &r["group"])?, known(&suites, &r["cipher_suite"])?))
        })
        .collect()
}

/// The response of a receipt that verifies, its server's certificate too, and its records' lengths.
fn read_receipt(bytes: &[u8], host: &str) -> Result<(Vec<u8>, Vec<usize>), String> {
    let receipt = Receipt::from_bytes(bytes).map_err(|e| e.to_string())?;
    let v = receipt.verify().map_err(|e| e.to_string())?;
    receipt.verify_chain(&pqtlsn_tls::webpki::Roots::Mozilla, pqtlsn_tls::webpki::P256CaPolicy::ChromeSunset2027).map_err(|e| e.to_string())?;
    if v.statement.server_name != host {
        return Err("another server's".into());
    }
    Ok((v.response_plaintext.ok_or("no response in it")?, receipt.response_records.iter().map(Vec::len).collect()))
}

/// What sol-pqtlsn would make of a response: its status, its size against the largest limits a request can declare, and
/// whether the extractor finds the value.
fn judge(response: &[u8], lens: &[usize], question: &Query) -> Vec<(&'static str, Value)> {
    let status = status(response);
    let fits = pqtlsn_wire::records::over_limit(lens.iter().copied(), rq::LARGEST_RECORDS.into(), rq::MAX_BUFFER) == pqtlsn_wire::records::Over::Within;
    let mut x = Extractor::init(question).expect("apis.json is tested");
    let value = x.feed(question, response).and_then(|()| x.finish(question)).map(|_| ());
    let result = match (status, fits, value) {
        (None, ..) => "the answer is not HTTP/1.1".to_string(),
        (Some(s), ..) if s != 200 => format!("the server answered {s}"),
        (_, false, _) => "the answer is larger than the program takes".into(),
        // The extractor's own name for it: one of a fixed list.
        (_, _, Err(e)) => format!("the extractor refuses the answer: {e:?}"),
        (_, _, Ok(())) => "works".into(),
    };
    vec![("status", status.into()), ("bytes", lens.iter().sum::<usize>().into()), ("records", lens.len().into()), ("result", result.into())]
}

/// The final status, after any interim ones (RFC 9110 section 15.2).
fn status(mut response: &[u8]) -> Option<u16> {
    loop {
        let s = std::str::from_utf8(response.strip_prefix(b"HTTP/1.1 ")?.get(..3)?).ok()?;
        let s: u16 = s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse().ok())??;
        if !pqtlsn_sol_extract::interim(s) {
            return Some(s);
        }
        let end = response.windows(4).position(|w| w == b"\r\n\r\n")?;
        response = &response[end + 4..];
    }
}

/// An API's question as the program takes it, as upstream's client writes it: a pointer's number selects an element, and the
/// server must date its answer.
fn question(api: &Value) -> Option<Query> {
    let keys: Vec<String> = api["pointer"].as_str()?.strip_prefix('/')?.split('/').map(|p| p.replace("~1", "/").replace("~0", "~")).collect();
    let path: Vec<Seg> = keys.iter().map(|k| k.parse().map_or(Seg::Key(k.as_bytes()), Seg::Index)).collect();
    let ty = match api["type"].as_str()? {
        "number" => TYPE_NUMBER,
        "string" => TYPE_STRING,
        "bool" => TYPE_BOOL,
        _ => return None,
    };
    let media = api["content_type"].as_str().unwrap_or("application/json");
    Query::json(media.as_bytes(), &path, ty, rq::MAX_BUFFER, true).ok()
}

fn host(url: &str) -> &str {
    url.strip_prefix("https://").and_then(|u| u.split('/').next()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apis() -> Vec<Value> {
        serde_json::from_str(APIS).unwrap()
    }

    /// Adding an API is one line of `apis.json`: this says whether the line is right.
    #[test]
    fn every_api_asks_a_question_the_program_takes_of_a_server_of_its_own() {
        let apis = apis();
        let mut hosts: Vec<&str> = apis.iter().map(|a| host(a["url"].as_str().unwrap())).collect();
        for a in &apis {
            let url = a["url"].as_str().unwrap();
            assert!(url.len() <= rq::MAX_URL && url.bytes().all(|b| b.is_ascii_graphic()), "{url}");
            assert!(host(url).contains('.') && host(url).bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-".contains(&b)), "{url}");
            assert!(question(a).is_some(), "{url}");
            assert!(a["name"].is_string() && a["topic"].is_string() && a["terms"].as_str().is_some_and(|t| t.starts_with("https://")), "{url}");
            assert!(a.as_object().unwrap().keys().all(|k| ["name", "topic", "url", "pointer", "type", "content_type", "terms"].contains(&k.as_str())), "{url}");
            for word in ["key=", "token=", "apikey", "@"] {
                assert!(!url.contains(word), "{url}");
            }
        }
        hosts.sort_unstable();
        hosts.dedup();
        assert_eq!(hosts.len(), apis.len(), "one request to a server in a run");
    }

    fn answer(head: &str, body: &str) -> Vec<u8> {
        format!("HTTP/1.1 {head}\r\nDate: Sun, 13 Dec 2026 02:00:00 GMT\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    fn result(response: &[u8], lens: &[usize]) -> String {
        let q = question(&json!({ "pointer": "/data/0/price", "type": "number" })).unwrap();
        judge(response, lens, &q).into_iter().find(|(k, _)| *k == "result").unwrap().1.as_str().unwrap().to_string()
    }

    #[test]
    fn an_answer_works_only_if_the_program_would_read_the_value() {
        let good = answer("200 OK", r#"{"data":[{"price":1.5}]}"#);
        assert_eq!(result(&good, &[300]), "works");
        let interim = [b"HTTP/1.1 103 Early Hints\r\nLink: x\r\n\r\n".as_slice(), &good].concat();
        assert_eq!(result(&interim, &[300]), "works");
        assert_eq!(result(&answer("401 Unauthorized", r#"{"data":[{"price":1.5}]}"#), &[300]), "the server answered 401");
        assert_eq!(result(&good, &[rq::MAX_BUFFER as usize + 1]), "the answer is larger than the program takes");
        assert_eq!(result(&good, &[10; rq::LARGEST_RECORDS as usize + 1]), "the answer is larger than the program takes");
        assert_eq!(result(&answer("200 OK", r#"{"data":[{"price":"1.5"}]}"#), &[300]), "the extractor refuses the answer: TargetTypeMismatch");
        assert!(result(&good[..good.len() - 3], &[300]).starts_with("the extractor refuses the answer: "));
    }

    /// A server that writes whatever it likes puts no word of its own in the results.
    #[test]
    fn nothing_a_server_wrote_is_in_the_results() {
        let long = "::error::<script>".repeat(5000);
        for r in [
            answer(&format!("200 {long}"), &long),
            answer("200 OK", &format!(r#"{{"data":[{{"price":"{long}"}}]}}"#)),
            long.clone().into_bytes(),
            b"HTTP/1.1 2x0 OK\r\n\r\n".to_vec(),
            b"HTTP/1.1 100".to_vec(),
            b"HTTP/1.1 +99 OK\r\n\r\n".to_vec(),
            vec![0xff; 100_000],
            Vec::new(),
        ] {
            let q = question(&json!({ "pointer": "/data/0/price", "type": "number" })).unwrap();
            let said = format!("{:?}", judge(&r, &[r.len()], &q));
            assert!(!said.contains("script") && !said.contains("::") && said.len() < 400, "{said}");
            assert!(!said.contains("works"));
        }
        assert!(read_receipt(long.as_bytes(), "x").is_err());
        assert!(handshakes(long.as_bytes()).is_empty());
        let odd = json!({ "host": "x", "probes": [{ "group": "<script>", "cipher_suite": "TLS_AES_128_GCM_SHA256", "supported": true }, { "group": "MLKEM768", "cipher_suite": "TLS_AES_128_GCM_SHA256", "supported": true, "status_line": "::error::" }, { "group": "MLKEM1024", "cipher_suite": "TLS_AES_128_GCM_SHA256", "supported": false }] });
        assert_eq!(handshakes(odd.to_string().as_bytes()), [("MLKEM768", "TLS_AES_128_GCM_SHA256")]);
    }

    fn run_of(rows: Value) -> String {
        json!({ "where": WHERE, "upstream": "1b44a7ff3c42ac4e00513f4c38f279bebea36476", "started": 1797128822, "apis": rows }).to_string()
    }

    fn row() -> Value {
        json!({ "at": 1797128830, "name": "Frankfurter", "topic": "exchange rates", "url": "https://api.frankfurter.dev/v1/latest", "pointer": "/rates/USD",
            "type": "number", "terms": "https://frankfurter.dev/", "groups": ["X25519MLKEM768"], "group": "X25519MLKEM768", "suite": "TLS_CHACHA20_POLY1305_SHA256",
            "seconds": 4.6, "verified": true, "status": 200, "bytes": 1353, "records": 3, "result": "works" })
    }

    #[test]
    fn the_history_keeps_runs_of_ours_and_nothing_else() {
        let one = history(None, Some(&run_of(json!([row()])))).unwrap();
        let mut down = row();
        down["result"] = "the server answered 503".into();
        let two = history(Some(&one.to_string()), Some(&run_of(json!([row(), down])))).unwrap();
        assert_eq!(two["runs"].as_array().unwrap().len(), 2);
        assert_eq!(history(Some(&two.to_string()), None).unwrap(), two);
        assert_eq!(history(None, None).unwrap(), json!({ "runs": [] }));
        let mut full = two.clone();
        full["runs"] = json!(vec![two["runs"][0].clone(); KEEP]);
        assert_eq!(history(Some(&full.to_string()), Some(&run_of(json!([])))).unwrap()["runs"].as_array().unwrap().len(), KEEP);
        // A field, a word or a place that is not ours stops the publishing of all of it.
        for (k, v) in [
            ("result", json!("works <script>")), ("result", json!("the server answered 20x")), ("result", json!("the extractor refuses the answer: a b")),
            ("name", json!("<img src=x>")), ("name", json!("x\u{202e}")), ("url", json!("javascript:alert(1)")), ("terms", json!("http://x")),
            ("group", json!("X25519")), ("groups", json!(["MLKEM768", "x"])), ("status", json!("200")), ("seconds", json!(-1)), ("ip", json!("192.0.2.1")),
            ("verified", json!("yes")), ("pointer", json!("")), ("type", json!("object")),
        ] {
            let mut r = row();
            r[k] = v.clone();
            assert!(history(None, Some(&run_of(json!([r])))).is_err(), "{k} {v}");
        }
        let mut r = row();
        r.as_object_mut().unwrap().remove("result");
        assert!(history(None, Some(&run_of(json!([r])))).is_err());
        for bad in [run_of(json!([row()])).replace(WHERE, "a laptop"), run_of(json!([row()])).replace("1b44a7ff", "1B44A7FF"), "[]".into(), "{".into()] {
            assert!(history(None, Some(&bad)).is_err(), "{bad}");
        }
        assert!(history(Some(r#"{"runs": "x"}"#), None).is_err());
    }

    #[test]
    fn every_result_the_measurement_writes_passes_the_history_check() {
        for s in RESULTS {
            assert!(result_is_ours(s));
        }
        assert!(result_is_ours("the server answered 401") && result_is_ours("the extractor refuses the answer: TargetTypeMismatch"));
    }

    #[test]
    fn a_command_that_does_not_end_is_stopped() {
        let start = Instant::now();
        assert!(matches!(run(Command::new("/bin/sleep").arg("30"), Duration::from_millis(200)), Err(Failed::Late)));
        assert!(start.elapsed() < Duration::from_secs(5));
        std::env::set_var("SECRET_OF_OURS", "1");
        assert!(run(&mut Command::new("/usr/bin/env"), Duration::from_secs(5)).is_ok_and(|(out, _)| out.is_empty()));
    }
}
