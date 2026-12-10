// Decode every account in a `watch` log with the wasm build and compare with what the native
// indexer logged. Usage: node scripts/check-wasm.mjs [events.jsonl]
import { readFileSync } from "node:fs";
import { initSync, describe } from "../wasm/pkg/pqtlsn_explorer_wasm.js";

initSync({ module: readFileSync(new URL("../wasm/pkg/pqtlsn_explorer_wasm_bg.wasm", import.meta.url)) });

const path = process.argv[2] ?? ".local/events.jsonl";
const lines = readFileSync(path, "utf8").split("\n").filter(Boolean);
let same = 0, skipped = 0, diff = 0;
for (const line of lines) {
  const e = JSON.parse(line);
  if (e.lamports === 0) { skipped++; continue; } // closed: the native side knows it from lamports
  const wasm = JSON.parse(describe(Buffer.from(e.data, "base64")));
  if (JSON.stringify(wasm) === JSON.stringify(e.account)) {
    same++;
  } else {
    diff++;
    console.log(`slot ${e.slot} ${e.address}\n  native ${JSON.stringify(e.account)}\n  wasm   ${JSON.stringify(wasm)}`);
  }
}
console.log(`${lines.length} events: ${same} same, ${diff} different, ${skipped} closed (skipped)`);
process.exit(diff === 0 ? 0 : 1);
