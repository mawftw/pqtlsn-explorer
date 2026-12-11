// The stats page: draws stats.json, the output of `stats --json` over the index.

type Row = Record<string, string | number | null>;
interface Stats {
  summary: Row;
  per_day: Row[];
  outcomes: Row[];
  seats: Row[];
  fees: Row[];
  costs: Row[];
  steps: Row[];
}

const CLUSTER = "devnet";
const $ = (id: string) => document.getElementById(id)!;
const num = (v: Row[string] | undefined) => Number(v ?? 0);
const fmt = (n: number, digits = 0) => n.toLocaleString("en-US", { minimumFractionDigits: digits, maximumFractionDigits: digits });

function el(tag: string, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElement {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

/** An address, shortened, linking to the cluster's explorer so any number can be checked. */
function addr(a: Row[string]): Node {
  if (!a) return el("span", { class: "muted" }, "unknown");
  const s = String(a);
  return el("a", { class: "addr", href: `https://explorer.solana.com/address/${s}?cluster=${CLUSTER}`, title: s }, `${s.slice(0, 4)}…${s.slice(-4)}`);
}

/** A horizontal bar list: one row per item, the bar's length its share of the largest. */
function bars(target: HTMLElement, items: { label: string; value: number; text: string; tone?: string }[]) {
  const max = Math.max(1, ...items.map((i) => i.value));
  target.replaceChildren(
    ...items.map((i) =>
      el(
        "div",
        { class: "bar-row", title: `${i.label}: ${i.text}` },
        el("span", { class: "bar-label" }, i.label),
        el("span", { class: "bar-track" }, el("span", { class: `bar ${i.tone ?? ""}`, style: `width:${(i.value / max) * 100}%` })),
        el("span", { class: "bar-value" }, i.text),
      ),
    ),
  );
}

const OUTCOME_TONE: Record<string, string> = {
  "proved, released by the seat": "good",
  "settled without a proof": "warn",
  "sealed, never released by the seat": "bad",
};

function draw(s: Stats) {
  const sum = s.summary;
  $("program").textContent = String(sum.program ?? "…");
  $("slot").textContent = fmt(num(sum.last_slot));
  $("updated").textContent = `data up to ${new Date(num(sum.last_time) * 1000).toISOString().slice(0, 16).replace("T", " ")} UTC`;
  $("n-requests").textContent = fmt(num(sum.requests));
  $("n-seats").textContent = fmt(num(sum.seats));
  $("n-tx").textContent = fmt(num(sum.transactions));
  const released = num(s.outcomes.find((o) => o.outcome === "proved, released by the seat")?.requests);
  $("n-released").textContent = `${fmt((released * 100) / Math.max(1, num(sum.requests)))}%`;

  bars($("outcomes"), s.outcomes.map((o) => ({ label: String(o.outcome), value: num(o.requests), text: fmt(num(o.requests)), tone: OUTCOME_TONE[String(o.outcome)] })));

  $("seats").replaceChildren(
    ...s.seats.map((r) => {
      const [sealed, rel] = [num(r.sealed), num(r.released)];
      const rate = (rel * 100) / Math.max(1, sealed);
      return el(
        "tr",
        {},
        el("td", {}, addr(r.seat)),
        el("td", {}, addr(r.owner)),
        el("td", { class: "num" }, `${rel} of ${sealed}`),
        el(
          "td",
          { class: "wide" },
          el("span", { class: "rate" }, el("span", { class: "bar-track" }, el("span", { class: `bar ${rate >= 95 ? "good" : rate >= 50 ? "warn" : "bad"}`, style: `width:${rate}%` })), el("span", { class: "bar-value" }, `${fmt(rate)}%`)),
        ),
      );
    }),
  );

  $("costs").replaceChildren(
    ...s.costs.map((r) =>
      el(
        "tr",
        {},
        el("td", {}, String(r.role)),
        el("td", { class: "num" }, fmt(num(r.requests))),
        el("td", { class: "num" }, fmt(num(r.transactions), 1)),
        el("td", { class: "num value" }, fmt(num(r.fee_lamports) / 1e9, 6)),
        el("td", { class: "num value" }, fmt(num(r.net_lamports) / 1e9, 6)),
        el("td", { class: "num" }, fmt(num(r.compute_units))),
      ),
    ),
  );

  bars($("steps"), s.steps.map((r) => ({ label: String(r.step), value: num(r.compute_units), text: `${fmt(num(r.compute_units))} CU` })));

  $("fees").replaceChildren(
    ...s.fees.map((r) =>
      el(
        "tr",
        {},
        el("td", {}, String(r.role)),
        el("td", { class: "num value" }, fmt(num(r.amount) / 10 ** num(r.decimals), 2)),
        el("td", { class: "num" }, fmt(num(r.settlements))),
        el("td", {}, addr(r.mint)),
      ),
    ),
  );

  bars($("per-day"), s.per_day.map((r) => ({ label: String(r.day), value: num(r.requests), text: fmt(num(r.requests)) })));
}

fetch(new URL("stats.json", location.href))
  .then((r) => (r.ok ? r.json() : Promise.reject(new Error(`stats.json: HTTP ${r.status}`))))
  .then(draw)
  .catch((e) => ($("updated").textContent = String(e.message ?? e)));
