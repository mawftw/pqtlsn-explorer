//! Which build of the program ran a transaction. A program can be upgraded at the same address, and then
//! its accounts and instructions may mean something else; nothing in a call to it says so. But the upgrade
//! is itself a transaction that names the program, so it is among those we read, in its place: `backfill`
//! stops there. `indexer/deployment.json` names the deployments this decoder was made for, each under its row's name in
//! upstream's `sol/DEVNET.md`; it is changed by hand when following a redeploy (`docs/REDEPLOY.md`).

use crate::rpc::{call, Res};
use base64::Engine;
use serde_json::{json, Value};

/// The deployments this decoder was made for, by their row's name in upstream's `sol/DEVNET.md`.
pub const DEPLOYMENT: &str = include_str!("../deployment.json");

/// The deployment of `program`: its row's name and its entry. `None` for a program not listed (a local validator's).
pub fn deployment(program: &str) -> Res<Option<(String, Value)>> {
    let all: serde_json::Map<String, Value> = serde_json::from_str(DEPLOYMENT).map_err(|e| format!("indexer/deployment.json: {e}"))?;
    Ok(all.into_iter().find(|(_, d)| d["program"] == program))
}

/// Why a transaction at `slot` is not for the decoder of the deployment at slot `ours`: an earlier build
/// ran it, or it deploys another build (`upgrades`), which runs all that follow. `None`: read it.
pub fn refusal(ours: u64, slot: u64, upgrades: bool) -> Option<String> {
    if slot < ours {
        return Some(format!("a transaction in slot {slot} was run by an earlier build than the one of slot {ours}: read it with that build's decoder"));
    }
    // The deployment of our own build is in slot `ours`.
    (upgrades && slot > ours).then(|| format!("another build was deployed in slot {slot}"))
}

/// The slot of the program's last deployment, read from the upgradeable loader's accounts: the
/// program's names its data account, whose head holds the slot. `None` when the data account is gone
/// (the program was closed).
pub fn deploy_slot(rpc: &str, program: &str) -> Res<Option<u64>> {
    let Some(head) = account(rpc, program)? else { return Err(format!("{program}: no such account")) };
    let data_account = program_data(&head).ok_or_else(|| format!("{program}: not a program of the upgradeable loader"))?;
    match account(rpc, &data_account)? {
        None => Ok(None),
        Some(d) => slot(&d).map(Some).ok_or_else(|| format!("{data_account}: not a program's data account")),
    }
}

/// The first 45 bytes of an account the upgradeable loader owns, at `finalized`.
fn account(rpc: &str, address: &str) -> Res<Option<Vec<u8>>> {
    let cfg = json!({ "encoding": "base64", "commitment": "finalized", "dataSlice": { "offset": 0, "length": 45 } });
    let r = call(rpc, "getAccountInfo", json!([address, cfg]))?;
    owned_data(&r["value"]).map_err(|e| format!("{address}: {e}"))
}

fn owned_data(value: &Value) -> Res<Option<Vec<u8>>> {
    if value.is_null() {
        return Ok(None);
    }
    if value["owner"] != "BPFLoaderUpgradeab1e11111111111111111111111" {
        return Err("not owned by the upgradeable loader".into());
    }
    let b64 = value["data"][0].as_str().ok_or("no data")?;
    base64::engine::general_purpose::STANDARD.decode(b64).map(Some).map_err(|e| e.to_string())
}

/// The loader's `Program` state: tag 2 (u32), then its data account's address.
fn program_data(d: &[u8]) -> Option<String> {
    (d.get(..4)? == 2u32.to_le_bytes()).then(|| d.get(4..36).map(|k| bs58::encode(k).into_string()))?
}

/// The loader's `ProgramData` state: tag 3 (u32), then the slot of the last deployment.
fn slot(d: &[u8]) -> Option<u64> {
    (d.get(..4)? == 3u32.to_le_bytes()).then(|| d.get(4..12)?.try_into().ok().map(u64::from_le_bytes))?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each deployment indexed has its decoder, made from the commit it runs, and only those; and no two share a program
    /// or an index file.
    #[test]
    fn each_indexed_deployment_has_its_decoder() {
        let all: serde_json::Map<String, Value> = serde_json::from_str(DEPLOYMENT).unwrap();
        for (name, d) in &all {
            let layouts = crate::ledger::layouts_of(name).map(|l| serde_json::from_str::<Value>(l).unwrap());
            assert_eq!(layouts.is_some(), d["index"].is_string(), "{name}");
            assert!(layouts.is_none_or(|l| l["rev"] == d["rev"]), "{name}");
            assert_eq!(deployment(d["program"].as_str().unwrap()).unwrap().unwrap().0, *name);
        }
        let files: std::collections::HashSet<_> = all.values().filter_map(|d| d["index"].as_str()).collect();
        assert_eq!(files.len(), 2);
        assert_eq!(deployment("11111111111111111111111111111111").unwrap(), None);
    }

    #[test]
    fn only_what_our_build_ran_is_read() {
        assert_eq!(refusal(100, 100, true), None, "our own deployment");
        assert_eq!(refusal(100, 101, false), None);
        assert!(refusal(100, 101, true).is_some());
        assert!(refusal(100, 99, false).is_some());
    }

    /// The two accounts of the devnet deployment, as the endpoint returned them on 2026-12-12.
    #[test]
    fn the_devnet_deployment_is_the_one_expected() {
        let info = |data: &str| json!({ "owner": "BPFLoaderUpgradeab1e11111111111111111111111", "data": [data, "base64"] });
        let d = owned_data(&info("AwAAABI5tR8AAAAAATtlqTpmU0aZPjH9btUnepgUw39DB2w2M3LIoQQd83re")).unwrap().unwrap();
        assert_eq!(slot(&d), Some(531_970_322));
        assert_eq!(program_data(&d), None, "a data account is not a program account");
        let p = owned_data(&info("AgAAAOX7BSob+pDo5/bUQHGu7tgDEcZ7Uj4H+iSG6rPwQWG6")).unwrap().unwrap();
        assert!(program_data(&p).is_some());
        assert_eq!(slot(&p), None);
    }

    #[test]
    fn accounts_that_are_not_the_loader_s_are_refused() {
        assert_eq!(owned_data(&Value::Null), Ok(None));
        assert!(owned_data(&json!({ "owner": "11111111111111111111111111111111", "data": ["", "base64"] })).is_err());
        assert_eq!((slot(&[3, 0, 0, 0, 1]), program_data(&[2, 0, 0]), slot(&[])), (None, None, None));
    }
}
