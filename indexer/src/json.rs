//! An account's bytes as JSON: the one description the indexer logs and the browser shows, so both
//! read an account the same way.

use crate::{decode_request, decode_seat, mode_name, state_name, Seat};
use serde_json::{json, Value};

/// What an account's data holds: a request, a seat, a closed account, or another layout.
pub fn describe_data(data: &[u8]) -> Value {
    if data.is_empty() {
        return json!({ "kind": "closed" });
    }
    if let Some(r) = decode_request(data) {
        return json!({
            "kind": "request",
            "layout": r.layout,
            "state": state_name(r.state),
            "mode": mode_name(r.mode),
            "settled": r.settled,
            "nonce": r.nonce,
            "requester": b58(&r.requester),
            "seat": b58(&r.seat),
            "prover": b58(&r.prover),
            "prover_fee": r.prover_fee,
            "seat_fee": r.seat_fee,
            "created_slot": r.created_slot,
            "deadline_slot": r.deadline_slot,
            "settle_slot": r.settle_slot,
            "result_code": r.result_code,
            "url": r.url,
            "value": r.value,
        });
    }
    match decode_seat(data) {
        Some(Seat::Open { owner, epoch, expiry, retired }) => json!({
            "kind": "seat", "owner": b58(&owner), "epoch": epoch, "expiry": expiry, "retired": retired,
        }),
        Some(Seat::Closed { owner }) => json!({ "kind": "seat_closed", "owner": b58(&owner) }),
        None => json!({ "kind": "other", "len": data.len() }),
    }
}

pub fn b58(key: &[u8; 32]) -> String {
    bs58::encode(key).into_string()
}
