// The stats page: draws stats.json, the output of `stats --json` over the index.

type Row = Record<string, string | number | null>;
interface Stats {
  summary: Row;
  per_day: Row[];
  outcomes: Row[];
  requests: Row[];
  seats: Row[];
  owners: Row[];
  seat_days: Row[];
  fees: Row[];
  provers: Row[];
  pool: Row[];
  costs: Row[];
  steps: Row[];
  // Only where `stats` was given an archived deployment's index.
  across?: Row[];
  // Only where `stats` was given the registry sentry's index.
  sentry?: Row[];
  unindexed?: Row[];
  // Only where `stats` was given the lockfile attestation's index.
  lockfile?: Row[];
}

const CLUSTER = "devnet";
const $ = (id: string) => document.getElementById(id)!;
const num = (v: Row[string] | undefined) => Number(v ?? 0);
const fmt = (n: number, digits = 0) => n.toLocaleString("en-US", { minimumFractionDigits: digits, maximumFractionDigits: digits });

function el(tag: string, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElement {
  const e = document.createElement(tag);
  // A style through the DOM, not as an attribute: the page's policy allows no inline styles.
  for (const [k, v] of Object.entries(attrs)) k === "style" ? (e.style.cssText = v) : e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

/** An address, shortened, linking to the cluster's explorer so any number can be checked. */
function addr(a: Row[string] | undefined): Node {
  if (!a) return el("span", { class: "muted" }, "unknown");
  const s = String(a);
  return el("a", { class: "addr", href: `https://explorer.solana.com/address/${s}?cluster=${CLUSTER}`, title: s }, `${s.slice(0, 4)}…${s.slice(-4)}`);
}

/** A horizontal bar list: one row per item, the bar's length its share of the largest. */
function bars(target: HTMLElement, items: { label: string; value: number; text: string; tone?: string; note?: string }[]) {
  const max = Math.max(1, ...items.map((i) => i.value));
  target.replaceChildren(
    ...items.map((i) =>
      el(
        "div",
        { class: "bar-row", title: `${i.label}: ${i.text}` },
        el("span", { class: "bar-label" }, i.label, ...(i.note ? [el("small", {}, i.note)] : [])),
        el("span", { class: "bar-track" }, el("span", { class: `bar ${i.tone ?? ""}`, style: `width:${(i.value / max) * 100}%` })),
        el("span", { class: "bar-value" }, i.text),
      ),
    ),
  );
}

/** A share as a bar: green from 95%, amber from 50%, red below; a dash when there is nothing to share. */
function rate(part: number, whole: number): Node {
  if (whole === 0) return el("span", { class: "muted" }, "—");
  const r = (part * 100) / whole;
  return el("span", { class: "rate" }, el("span", { class: "bar-track" }, el("span", { class: `bar ${r >= 95 ? "good" : r >= 50 ? "warn" : "bad"}`, style: `width:${r}%` })), el("span", { class: "bar-value" }, `${fmt(r)}%`));
}

/** A transaction, shortened, linking to the cluster's explorer. */
function txLink(sig: Row[string] | undefined, label: string): Node {
  if (!sig) return el("span", { class: "muted" }, "—");
  const s = String(sig);
  return el("a", { class: "addr", href: `https://explorer.solana.com/tx/${s}?cluster=${CLUSTER}`, title: s }, label);
}

/** An outcome's short label for the requests table (the full one is the badge's tooltip) and its tone. */
function ending(outcome: string): { label: string; tone: string } {
  const label = outcome.split(/[:,(]/)[0].trim();
  if (outcome === "expired: the seat did not release") return { label: "unreleased", tone: "bad" };
  if (label === "not settled yet") return { label: "open", tone: "" };
  return { label, tone: label === "fulfilled" || label === "sealed" ? "good" : label === "faulted" ? "bad" : "warn" };
}

/** A request's outcome as a badge, with the reason beside it. */
function outcome(r: Row): DocumentFragment {
  const { label, tone } = ending(String(r.outcome));
  const out = document.createDocumentFragment();
  out.append(el("span", { class: `badge ${tone ? `o-${tone}` : "muted"}`, title: String(r.outcome) }, label), ...(r.reason ? [el("small", { class: "reason" }, String(r.reason))] : []));
  return out;
}

/** A Unix time as month, day, hour and minute (UTC). */
const when = (t: Row[string] | undefined) => (t == null ? "?" : new Date(num(t) * 1000).toISOString().slice(5, 16).replace("T", " "));

/** Base units of the program's mint as tokens. */
function tokens(amount: Row[string] | undefined, decimals: Row[string] | undefined): string {
  const n = num(amount) / 10 ** num(decimals ?? 6);
  // So small an amount is not nothing.
  return fmt(n, n > 0 && n < 0.01 ? 6 : 2);
}

/** A length of time in its largest fitting unit. */
const span = (s: number) => (s < 120 ? `${s} s` : s < 7200 ? `${fmt(s / 60)} min` : s < 172800 ? `${fmt(s / 3600)} h` : `${fmt(s / 86400)} days`);

/** The steps that only an attested seat takes (one in a machine whose state Intel's hardware attests to), in plain words. */
const STEP_NOTE: Record<string, string> = {
  POST_TDX_CA: "attested seat: keeps the key of an Intel certificate on the chain",
  POST_TDX_CRL: "attested seat: keeps Intel's list of revoked certificates",
  POST_TDX_TCB_INFO: "attested seat: keeps Intel's ratings of its platform's versions",
  POST_TDX_QE_IDENTITY: "attested seat: keeps what identifies Intel's quoting enclave, which signs the machines' proofs",
  REGISTER_ATTESTED_SEAT: "attested seat: checks the machine's proof and records it, or renews it",
  CLOSE_ATTESTATION: "attested seat: removes the record of a seat that closed or expired",
  TDX_BUFFER_WRITE: "attested seat: uploads a part of an Intel document too large for one transaction",
  TDX_BUFFER_POST: "attested seat: checks an uploaded document's signature, a part in each transaction",
  TDX_BUFFER_CLOSE: "attested seat: discards an uploaded document",
};

function draw(s: Stats) {
  const sum = s.summary;
  $("program").textContent = String(sum.program ?? "…");
  $("slot").textContent = fmt(num(sum.last_slot));
  // When the chain was last read, apart from its newest transaction: no news is not the same as not looking.
  const utc = (t: number) => `${new Date(t * 1000).toISOString().slice(0, 16).replace("T", " ")} UTC`;
  const ageDays = Math.floor((Date.now() / 1000 - num(sum.last_read)) / 86_400);
  const left = num(sum.pending);
  const cut = num(sum.cut_logs);
  // A page under archive/ is frozen on purpose.
  const archived = location.pathname.includes("/archive/");
  $("updated").textContent = `chain read ${utc(num(sum.last_read))}`;
  $("last-tx").textContent = utc(num(sum.last_time));
  const late = [
    ageDays >= 1 && !archived ? `The chain was last read ${ageDays === 1 ? "over a day" : `${ageDays} days`} ago: anything newer is missing here.` : "",
    left > 0 ? `${fmt(left)} known ${left === 1 ? "transaction is" : "transactions are"} not read yet: the endpoint did not return ${left === 1 ? "it" : "them"}.` : "",
    cut > 0 ? `In ${fmt(cut)} ${cut === 1 ? "transaction" : "transactions"} that ended an attempt the node cut the log: a missing release there may not be counted below.` : "",
  ].filter(Boolean);
  $("late").textContent = late.join(" ");
  $("late").hidden = late.length === 0;
  $("n-requests").textContent = fmt(num(sum.requests));
  $("n-seats").textContent = fmt(num(sum.seats));
  $("n-tx").textContent = fmt(num(sum.transactions));
  // Of the settled requests: one still open has not ended either way.
  $("n-released").textContent = `${fmt((num(sum.released) * 100) / Math.max(1, num(sum.settled)))}%`;

  bars($("outcomes"), s.outcomes.map((o) => {
    const [label, note] = String(o.outcome).split(": ");
    return { label, note, value: num(o.requests), text: fmt(num(o.requests)), tone: ending(String(o.outcome)).tone };
  }));

  $("requests").replaceChildren(
    ...s.requests.map((r) => {
      const fee = r.seat_fee == null ? "—" : tokens(r.seat_fee, r.decimals);
      return el(
        "tr",
        {},
        el("td", { class: "mono" }, when(r.created)),
        el("td", {}, addr(r.request)),
        r.url == null ? el("td", { class: "muted" }, "older layout") : el("td", { class: "url", title: String(r.url) }, String(r.url).replace(/^https:\/\//, "")),
        el("td", {}, outcome(r)),
        el("td", { class: "num value" }, fee),
        el("td", { class: "txs" }, txLink(r.create_signature, "created"), " ", ...(r.end_signature ? [txLink(r.end_signature, "concluded"), " "] : []), txLink(r.settle_signature, "settled")),
      );
    }),
  );

  // The 30 days the strips cover, ending on the day of the newest transaction.
  const last = num(sum.last_time) * 1000;
  const days = Array.from({ length: 30 }, (_, i) => new Date(last - (29 - i) * 86_400_000).toISOString().slice(0, 10));
  const byDay = new Map(s.seat_days.map((d) => [`${d.seat} ${d.day}`, d]));
  const strip = (seat: Row[string]) =>
    el(
      "span",
      { class: "strip" },
      ...days.map((day) => {
        const d = byDay.get(`${seat} ${day}`);
        const [rel, unreleased] = [num(d?.released), num(d?.unreleased)];
        const tone = unreleased > 0 ? "bad" : rel > 0 ? "good" : "";
        return el("span", { class: `day ${tone}`, title: `${day}: ${rel} released, ${unreleased} not released` });
      }),
    );

  $("seats").replaceChildren(
    ...s.seats.map((r) => {
      const [sealed, rel] = [num(r.sealed), num(r.released)];
      return el(
        "tr",
        {},
        // A seat its owner closed, from the index's CloseSeat: the close's transaction, labelled with its slot.
        el("td", {}, addr(r.seat), ...(r.closed_signature ? [el("small", { class: "reason" }, "closed, ", txLink(r.closed_signature, `slot ${fmt(num(r.closed_slot))}`))] : [])),
        el("td", {}, addr(r.owner)),
        el("td", { class: "num" }, `${rel} of ${sealed}`),
        el("td", { class: "wide" }, rate(rel, sealed)),
        el("td", {}, strip(r.seat)),
      );
    }),
  );

  $("owners").replaceChildren(
    ...s.owners.map((r) => {
      const [answered, rel] = [num(r.answered), num(r.released)];
      return el(
        "tr",
        {},
        el("td", {}, addr(r.owner)),
        el("td", { class: "num" }, fmt(num(r.seats))),
        el("td", { class: "num" }, fmt(num(r.seats_answering))),
        el("td", { class: "num" }, `${rel} of ${answered}`),
        el("td", { class: "wide" }, rate(rel, answered)),
      );
    }),
  );

  // Each key's count and first transaction in one deployment.
  const created = (n: Row[string], role: Row[string], sig: Row[string]) => {
    const what = role === "seat owner" ? (num(n) === 1 ? "seat" : "seats") : num(n) === 1 ? "request" : "requests";
    return el("td", {}, `${fmt(num(n))} ${what}, first `, txLink(sig, "created"));
  };
  const across = s.across ?? [];
  $("across-part").hidden = across.length === 0 || !sum.archive;
  if (sum.archive) {
    const a = String(sum.archive);
    $("across-archive").replaceChildren(`${a.slice(0, 5)}…`);
    $("across-archive").setAttribute("href", `archive/${encodeURIComponent(a)}/`);
  }
  $("across").replaceChildren(
    ...across.map((r) =>
      el("tr", {}, el("td", {}, String(r.role)), el("td", {}, addr(r.who)), created(r.archived_count, r.role, r.archived_signature), created(r.count, r.role, r.signature)),
    ),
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

  $("pool").replaceChildren(
    ...s.pool.map((r) =>
      el(
        "tr",
        {},
        el("td", { class: "mono" }, when(r.created)),
        el("td", {}, addr(r.request)),
        el("td", {}, addr(r.prover)),
        el("td", {}, outcome(r)),
        el("td", { class: "num value" }, r.offered == null ? "—" : tokens(r.offered, r.decimals)),
        el("td", { class: "num value" }, r.paid != null ? tokens(r.paid, r.decimals) : num(r.settled) ? "not known" : "not settled"),
        el("td", { class: "num value" }, r.bond == null ? "not known" : num(r.bond) > 0 ? tokens(r.bond, r.decimals) : "—"),
        el("td", { class: "num" }, fmt(num(r.transactions), 1)),
        el("td", { class: "num value" }, fmt(num(r.fee_lamports) / 1e9, 6)),
        el("td", { class: "num value" }, r.locked_lamports == null ? "—" : fmt(num(r.locked_lamports) / 1e9, 6)),
        el("td", { class: "num" }, num(r.locked_now) ? "still held" : r.locked_seconds == null ? "—" : span(num(r.locked_seconds))),
      ),
    ),
  );

  $("provers").replaceChildren(
    ...s.provers.map((r) =>
      el(
        "tr",
        {},
        el("td", {}, addr(r.prover)),
        el("td", { class: "num" }, fmt(num(r.requests))),
        el("td", { class: "num" }, fmt(num(r.self))),
        el("td", { class: "num" }, fmt(num(r.released))),
        el("td", { class: "num value" }, tokens(r.fee_offered, r.decimals)),
        el("td", { class: "num value" }, tokens(r.fee_paid, r.decimals), ...(num(r.fee_unknown) > 0 ? [el("small", { class: "reason" }, `${fmt(num(r.fee_unknown))} not known`)] : [])),
        el("td", { class: "num" }, fmt(num(r.transactions), 1)),
        el("td", { class: "num value" }, fmt(num(r.fee_lamports) / 1e9, 6)),
        el("td", { class: "num value" }, fmt(num(r.net_lamports) / 1e9, 6)),
        el("td", { class: "num" }, fmt(num(r.compute_units))),
      ),
    ),
  );

  bars($("steps"), s.steps.map((r) => ({ label: String(r.step), value: num(r.compute_units), text: `${fmt(num(r.compute_units))} CU`, note: STEP_NOTE[String(r.step)] })));

  $("fees").replaceChildren(
    ...s.fees.map((r) =>
      el(
        "tr",
        {},
        el("td", {}, String(r.role)),
        el("td", { class: "num value" }, tokens(r.amount, r.decimals)),
        el("td", { class: "num" }, fmt(num(r.settlements))),
        el("td", {}, addr(r.mint)),
      ),
    ),
  );

  bars($("per-day"), s.per_day.map((r) => ({ label: String(r.day), value: num(r.requests), text: fmt(num(r.requests)) })));

  drawSentry(s);
  drawLockfile(s);
}

/** The registry sentry's instructions, newest first, and the programs deployed beside it that nothing has called. */
function drawSentry(s: Stats) {
  const about = s.summary.sentry as unknown as Row | undefined;
  const rows = s.sentry ?? [];
  $("sentry-part").hidden = !about || rows.length === 0;
  if (!about || rows.length === 0) return;
  $("sentry-program").replaceChildren(addr(about.program));
  const left = num(about.pending);
  $("sentry-meta").textContent = `${fmt(num(about.instructions))} instructions in ${fmt(num(about.transactions))} transactions, chain read ${when(about.last_read)} UTC${left > 0 ? `, ${fmt(left)} not read yet` : ""}`;
  const muted = (t: string) => el("span", { class: "muted" }, t);
  const read = (request: Row[string], ended: Row[string], index: Row[string], n: Row[string]) => [
    el("td", { class: "num" }, n == null ? muted("—") : `${fmt(num(index) + 1)} of ${fmt(num(n))}`),
    el("td", {}, request == null ? muted("—") : addr(request)),
    el("td", {}, request == null ? muted("—") : ended == null ? muted("not in this index") : outcome({ outcome: ended })),
  ];
  $("sentry").replaceChildren(
    ...rows.slice().reverse().flatMap((r) => {
      const failed = num(r.ok) ? [] : [el("small", { class: "reason" }, "failed")];
      const main = el(
        "tr",
        {},
        el("td", { class: "mono" }, when(r.time)),
        el("td", {}, String(r.action), ...failed),
        el("td", {}, addr(r.signer)),
        el("td", {}, addr(r.subject)),
        ...read(r.request, r.outcome, r.at_index, r.at_n),
        el("td", { class: "txs" }, txLink(r.signature, "transaction"), ...(r.request_created ? [" ", txLink(r.request_created, "request created")] : [])),
      );
      // A Contradict reads two requests: the second on a line of its own.
      const second = r.request_b == null ? [] : [el("tr", {}, el("td", {}), el("td", { class: "muted" }, "and"), el("td", {}), el("td", {}), ...read(r.request_b, r.outcome_b, r.at_b_index, r.at_b_n), el("td", {}))];
      return [main, ...second];
    }),
  );
  $("unindexed").replaceChildren(
    ...(s.unindexed ?? []).map((p) => el("li", {}, `${String(p.name)} `, addr(p.program), ": no action since deploy (", txLink(p.deploy_tx, "deployed"), ")")),
  );
}

/** The lockfile attestation's instructions, newest first. Crate names and versions come from instruction data, which anyone
 * can write: they reach the page as text only. */
function drawLockfile(s: Stats) {
  const about = s.summary.lockfile as unknown as Row | undefined;
  const rows = s.lockfile ?? [];
  $("lockfile-part").hidden = !about || rows.length === 0;
  if (!about || rows.length === 0) return;
  $("lockfile-program").replaceChildren(addr(about.program));
  const left = num(about.pending);
  $("lockfile-meta").textContent = `${fmt(num(about.instructions))} instructions in ${fmt(num(about.transactions))} transactions, chain read ${when(about.last_read)} UTC${left > 0 ? `, ${fmt(left)} not read yet` : ""}`;
  const muted = (t: string) => el("span", { class: "muted" }, t);
  const entries = (first: Row[string], n: Row[string]) => (num(n) === 1 ? `entry ${num(first)}` : `entries ${num(first)} to ${num(first) + num(n) - 1}`);
  // What the instruction names beside its accounts, by action.
  const what = (r: Row): (Node | string)[] => {
    switch (r.action) {
      case "Create":
        return r.subject == null ? [] : ["attests ", addr(r.subject), ` (package ${String(r.root)}, ${fmt(num(r.count))} entries)`];
      case "Post":
        return r.count == null ? [] : [`${fmt(num(r.count))} entries`, el("small", { class: "reason" }, String(r.crates))];
      case "Flag":
        return r.kind == null ? [] : [`${String(r.kind)} entry ${num(r.entry)}`, ...(r.first == null ? [] : [el("small", { class: "reason" }, `from a reading of ${entries(r.first, r.count)}`)])];
      case "Sweep":
        return r.first == null ? [] : [entries(r.first, r.count)];
      default:
        return r.entry == null ? [] : [`entry ${num(r.entry)}`];
    }
  };
  $("lockfile").replaceChildren(
    ...rows.slice().reverse().map((r) => {
      const failed = num(r.ok) ? [] : [el("small", { class: "reason" }, "failed")];
      const detail = what(r);
      return el(
        "tr",
        {},
        el("td", { class: "mono" }, when(r.time)),
        el("td", {}, String(r.action), ...failed),
        el("td", {}, r.signer == null ? muted("—") : addr(r.signer)),
        el("td", {}, addr(r.attestation)),
        el("td", {}, ...(detail.length ? detail : [muted("—")])),
        el("td", { class: "num" }, r.at_n == null ? muted("—") : `${fmt(num(r.at_index) + 1)} of ${fmt(num(r.at_n))}`),
        el("td", {}, r.request == null ? muted("—") : addr(r.request)),
        el("td", {}, r.request == null ? muted("—") : r.outcome == null ? muted("not in this index") : outcome({ outcome: r.outcome })),
        el("td", { class: "txs" }, txLink(r.signature, "transaction"), ...(r.request_created ? [" ", txLink(r.request_created, "request created")] : [])),
      );
    }),
  );
}

/** The API table: the newest run of apis.json, each row beside its result in the run before. */
function drawApis(h: { runs: { upstream: string; started: number; apis: Row[] }[] }) {
  const runs = h.runs ?? [];
  const last = runs[runs.length - 1];
  if (!last) {
    $("apis-meta").textContent = "no measurement yet";
    return;
  }
  const before = new Map((runs[runs.length - 2]?.apis ?? []).map((r) => [String(r.url), String(r.result)]));
  const works = last.apis.filter((r) => r.result === "works").length;
  $("apis-meta").textContent = `${String(last.upstream).slice(0, 7)}, measured ${when(last.started)} UTC: ${works} of ${last.apis.length} work`;
  const short: Record<string, string> = { TLS_CHACHA20_POLY1305_SHA256: "ChaCha20", TLS_AES_128_GCM_SHA256: "AES-128" };
  const muted = (t: string) => el("span", { class: "muted" }, t);
  $("apis-rows").replaceChildren(
    ...last.apis.map((r) => {
      const result = String(r.result);
      const was = before.get(String(r.url));
      const groups = Array.isArray(r.groups) ? (r.groups as string[]) : [];
      return el(
        "tr",
        {},
        el("td", {}, String(r.name), el("small", { class: "reason" }, String(r.topic))),
        el("td", {}, el("span", { class: "url" }, String(r.url)), el("small", { class: "reason" }, `${String(r.pointer)} (${String(r.type)})`)),
        el("td", {}, el("span", { class: `badge ${result === "works" ? "o-good" : "o-bad"}`, title: result }, result === "works" ? "works" : "does not work"), ...(result === "works" ? [] : [el("small", { class: "reason" }, result)])),
        el("td", { class: "mono" }, ...(groups.length ? groups.flatMap((g, i) => (i ? [el("br"), g] : [g])) : [muted("none")])),
        el("td", { class: "mono" }, ...(r.group ? [short[String(r.suite)] ?? String(r.suite), el("small", { class: "reason" }, String(r.group))] : [muted("—")])),
        el("td", { class: "num" }, r.seconds == null ? muted("—") : fmt(num(r.seconds), 1)),
        el("td", { class: "num" }, r.bytes == null ? muted("—") : fmt(num(r.bytes))),
        el("td", {}, was === undefined ? muted("—") : was === result ? muted("same") : was),
        el("td", {}, String(r.terms).startsWith("https://") ? el("a", { href: String(r.terms), rel: "noopener noreferrer" }, "terms") : muted("—")),
      );
    }),
  );
}

fetch(new URL("apis.json", location.href))
  .then((r) => (r.status === 404 ? { runs: [] } : r.ok ? r.json() : Promise.reject(new Error(`apis.json: HTTP ${r.status}`))))
  .then(drawApis)
  .catch((e) => ($("apis-meta").textContent = String(e.message ?? e)));

fetch(new URL("stats.json", location.href))
  .then((r) => (r.ok ? r.json() : Promise.reject(new Error(`stats.json: HTTP ${r.status}`))))
  .then(draw)
  .catch((e) => ($("updated").textContent = String(e.message ?? e)));
