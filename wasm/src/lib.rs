//! The indexer's decoder, for the browser: account bytes in, the same JSON the indexer logs out.

use wasm_bindgen::prelude::*;

/// What an account's data holds, as a JSON string (see `pqtlsn_explorer_indexer::json`).
#[wasm_bindgen]
pub fn describe(data: &[u8]) -> String {
    pqtlsn_explorer_indexer::json::describe_data(data).to_string()
}
