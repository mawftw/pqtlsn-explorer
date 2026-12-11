// Live view of a sol-pqtlsn program: read every account once, then follow changes over the RPC
// websocket. Accounts are decoded in the browser by the indexer's own decoder, built to wasm.
import init, { describe } from "../../wasm/pkg/pqtlsn_explorer_wasm.js";

const params = new URLSearchParams(location.search);
const RPC = params.get("rpc") ?? "http://127.0.0.1:18899";
const WS = params.get("ws") ?? "ws://127.0.0.1:18900";

type Desc = { kind: string; [k: string]: unknown };
type Row = { address: string; desc: Desc; slot: number; closed: boolean; trail: string[]; changedAt: number };

const rows = new Map<string, Row>();
let lastSlot = 0;

function $(id: string): HTMLElement {
  return document.getElementById(id)!;
}

function decode(b64: string): Desc {
  if (!b64) return { kind: "closed" };
  const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
  return JSON.parse(describe(bytes)) as Desc;
}

/// Keep what an account holds now. A request remembers each state it went through.
function keep(address: string, b64: string, lamports: number, slot: number) {
  const desc: Desc = lamports === 0 ? { kind: "closed" } : decode(b64);
  const prev = rows.get(address);
  if (slot > lastSlot) lastSlot = slot;
  if (desc.kind === "closed") {
    if (prev && !prev.closed) {
      prev.closed = true;
      prev.slot = slot;
      prev.changedAt = Date.now();
      if (prev.desc.kind === "request") prev.trail.push("closed");
    }
    return;
  }
  const trail = prev?.trail ?? [];
  if (desc.kind === "request") {
    const step = String(desc.state) + (desc.settled ? " settled" : "");
    if (trail[trail.length - 1] !== step) trail.push(step);
  }
  rows.set(address, { address, desc, slot, closed: false, trail, changedAt: Date.now() });
}

async function rpc(method: string, params: unknown[]): Promise<any> {
  const r = await fetch(RPC, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  });
  const j = await r.json();
  if (j.error) throw new Error(`${method}: ${JSON.stringify(j.error)}`);
  return j.result;
}

async function findProgram(): Promise<string> {
  const p = params.get("program");
  if (p) return p;
  const r = await fetch("/local/program.id");
  const id = (await r.text()).trim();
  if (!r.ok || !id) throw new Error("No program id: start scripts/local-demo.sh, or add ?program=<id> to the URL");
  return id;
}

function connect(program: string) {
  const ws = new WebSocket(WS);
  const pending = new Map<number, string>(); // accountSubscribe request id -> address
  const subs = new Map<number, string>(); // subscription id -> address
  const watched = new Set<string>();
  let nextId = 2;

  const send = (method: string, params: unknown[], id: number) => ws.send(JSON.stringify({ jsonrpc: "2.0", id, method, params }));
  // A closed account is no longer the program's, so programSubscribe never reports the close:
  // each account also gets its own accountSubscribe, as in the indexer.
  const watch = (address: string) => {
    if (watched.has(address)) return;
    watched.add(address);
    const id = nextId++;
    pending.set(id, address);
    send("accountSubscribe", [address, { encoding: "base64", commitment: "confirmed" }], id);
  };

  ws.onopen = async () => {
    status("live");
    send("programSubscribe", [program, { encoding: "base64", commitment: "confirmed" }], 1);
    try {
      const res = await rpc("getProgramAccounts", [program, { encoding: "base64", commitment: "confirmed", withContext: true }]);
      for (const a of res.value) {
        keep(a.pubkey, a.account.data[0], a.account.lamports, res.context.slot);
        watch(a.pubkey);
      }
      render();
    } catch (e) {
      status("down", String(e));
    }
  };
  ws.onmessage = (ev) => {
    const m = JSON.parse(ev.data);
    if (typeof m.id === "number" && typeof m.result === "number") {
      const addr = pending.get(m.id);
      if (addr) {
        pending.delete(m.id);
        subs.set(m.result, addr);
      }
      return;
    }
    const r = m.params?.result;
    if (!r) return;
    if (m.method === "programNotification") {
      keep(r.value.pubkey, r.value.account.data[0], r.value.account.lamports, r.context.slot);
      watch(r.value.pubkey);
    } else if (m.method === "accountNotification") {
      const addr = subs.get(m.params.subscription);
      if (addr) keep(addr, r.value.data[0], r.value.lamports, r.context.slot);
    }
    render();
  };
  ws.onclose = () => {
    status("down", "disconnected, retrying");
    setTimeout(() => connect(program), 2000);
  };
}

function status(kind: "live" | "down", text?: string) {
  $("dot").className = `dot ${kind}`;
  $("conn").textContent = text ?? (kind === "live" ? "live" : "offline");
}

function short(a: unknown): string {
  const s = String(a ?? "");
  return s.length > 12 ? `${s.slice(0, 4)}…${s.slice(-4)}` : s;
}

function cell(tr: HTMLTableRowElement, text: string, cls = "", title = "") {
  const td = tr.insertCell();
  td.textContent = text; // chain data is never parsed as HTML
  if (cls) td.className = cls;
  if (title) td.title = title;
  return td;
}

function badge(td: HTMLElement, state: string) {
  const b = document.createElement("span");
  b.className = `badge s-${state.toLowerCase()}`;
  b.textContent = state;
  td.appendChild(b);
}

function host(url: unknown): string {
  try {
    return new URL(String(url)).host;
  } catch {
    return String(url ?? "");
  }
}

function render() {
  $("slot").textContent = lastSlot ? String(lastSlot) : "…";
  const all = [...rows.values()];
  const reqs = all.filter((r) => r.desc.kind === "request").sort((a, b) => Number(b.desc.created_slot) - Number(a.desc.created_slot));
  const seats = all.filter((r) => r.desc.kind === "seat" || r.desc.kind === "seat_closed");

  $("n-open").textContent = String(reqs.filter((r) => !r.closed && !r.desc.settled).length);
  $("n-fulfilled").textContent = String(reqs.filter((r) => r.desc.state === "FULFILLED").length);
  $("n-closed").textContent = String(reqs.filter((r) => r.closed).length);
  $("n-seats").textContent = String(seats.filter((r) => !r.closed).length);

  const fresh = (r: Row) => Date.now() - r.changedAt < 1500;

  const tb = $("requests") as HTMLTableSectionElement;
  tb.replaceChildren();
  for (const r of reqs) {
    const d = r.desc;
    const tr = tb.insertRow();
    if (r.closed) tr.classList.add("closed");
    if (fresh(r)) tr.classList.add("flash");
    cell(tr, short(r.address), "addr", r.address);
    const st = tr.insertCell();
    badge(st, r.closed ? "CLOSED" : String(d.state));
    const trail = document.createElement("div");
    trail.className = "trail";
    trail.textContent = r.trail.join(" → ");
    st.appendChild(trail);
    cell(tr, d.value == null ? "—" : String(d.value), d.value == null ? "muted" : "value");
    cell(tr, host(d.url), "", String(d.url ?? ""));
    cell(tr, Number(d.seat_fee).toLocaleString("en-US"), "mono");
    cell(tr, `slot ${d.created_slot}`, "mono muted");
    cell(tr, `slot ${r.slot}`, "mono muted");
  }
  $("requests-empty").style.display = reqs.length ? "none" : "";

  const sb = $("seats") as HTMLTableSectionElement;
  sb.replaceChildren();
  for (const r of seats) {
    const d = r.desc;
    const tr = sb.insertRow();
    if (r.closed || d.kind === "seat_closed") tr.classList.add("closed");
    if (fresh(r)) tr.classList.add("flash");
    cell(tr, short(r.address), "addr", r.address);
    cell(tr, short(d.owner), "addr", String(d.owner));
    if (d.kind === "seat_closed") {
      cell(tr, "closed", "muted");
      cell(tr, "—");
      cell(tr, "—");
      continue;
    }
    cell(tr, d.retired ? "retired layout" : "active", d.retired ? "muted" : "");
    cell(tr, String(d.epoch), "mono");
    cell(tr, String(d.expiry), "mono muted");
  }
  $("seats-empty").style.display = seats.length ? "none" : "";
}

async function main() {
  await init();
  try {
    const program = await findProgram();
    $("program").textContent = short(program);
    $("program").title = program;
    connect(program);
  } catch (e) {
    status("down", e instanceof Error ? e.message : String(e));
  }
}

main();
