// Keel web UI: Problem -> Candidates -> Simulation -> Decision.
// All dynamic text is inserted with textContent (never innerHTML).
"use strict";

// ------------------------------------------------------------------ helpers

const $ = (sel, root = document) => root.querySelector(sel);

function h(tag, attrs, ...children) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v === undefined || v === null || v === false) continue;
    if (k === "class") el.className = v;
    else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "value") el.value = v;
    else if (k === "checked") el.checked = !!v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  append(el, children);
  return el;
}
function append(el, children) {
  for (const c of children.flat(Infinity)) {
    if (c === null || c === undefined || c === false) continue;
    el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return el;
}
const SVGNS = "http://www.w3.org/2000/svg";
function s(tag, attrs, ...children) {
  const el = document.createElementNS(SVGNS, tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v === undefined || v === null) continue;
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else el.setAttribute(k, v);
  }
  for (const c of children.flat(Infinity)) {
    if (c === null || c === undefined || c === false) continue;
    el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return el;
}

async function api(method, path, body) {
  const opt = { method, headers: {} };
  if (body !== undefined) {
    opt.headers["Content-Type"] = "application/json";
    opt.body = typeof body === "string" ? body : JSON.stringify(body);
  }
  const r = await fetch(path, opt);
  const ct = r.headers.get("Content-Type") || "";
  const data = ct.startsWith("application/json") ? await r.json() : await r.text();
  if (!r.ok) {
    const errs = (data && data.errors) || [typeof data === "string" ? data : r.statusText];
    const e = new Error(errs.join("\n"));
    e.errors = errs;
    e.status = r.status;
    throw e;
  }
  return data;
}

function flash(msg, kind = "error") {
  const f = $("#flash");
  f.textContent = msg;
  f.className = "flash " + kind;
  f.hidden = !msg;
  if (msg && kind === "ok") setTimeout(() => { if (f.textContent === msg) f.hidden = true; }, 4000);
}

const badgeClass = v => String(v || "").toLowerCase();
const badge = (text, cls) => h("span", { class: "badge " + (cls || badgeClass(text)) }, String(text).replace(/_/g, " "));

function fmtNum(v) {
  if (v === null || v === undefined || Number.isNaN(v)) return "–";
  const a = Math.abs(v);
  if (a !== 0 && (a >= 1e6 || a < 1e-3)) return v.toExponential(2);
  if (Number.isInteger(v)) return v.toLocaleString("en-US");
  if (a >= 100) return v.toLocaleString("en-US", { maximumFractionDigits: 1 });
  return v.toLocaleString("en-US", { maximumFractionDigits: 3 });
}
function fmtBytes(b) {
  if (b === null || b === undefined) return "–";
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (Math.abs(b) >= 1024 && i < u.length - 1) { b /= 1024; i++; }
  return (i ? b.toFixed(1) : b) + " " + u[i];
}
function fmtStat(st, unit) {
  if (!st) return "–";
  if (st.infinite_runs > 0) return "∞" + (st.infinite_runs < st.n + st.infinite_runs ? ` (${st.infinite_runs} run(s))` : "");
  if (st.n === 0) return "n/a";
  const f = unit === "bytes" ? fmtBytes : fmtNum;
  let t = f(st.mean);
  if (st.n > 1 && st.std_dev > 0) t += " ± " + f(st.std_dev);
  return t;
}
const fmtTime = s => s ? new Date(s * 1000).toLocaleString() : "";

// ------------------------------------------------------------------ state

const state = {
  meta: null,
  runs: [],
  runId: null,
  run: null,
  view: "problem",
  draft: null,          // problem form state: {problem, workload|null, objectives, weights, sensitivity, include}
  candidateFilter: { verdict: "", q: "", offset: 0 },
  hiddenSeries: new Set(),
  pollTimer: null,
};

const CAPABILITIES = {
  atomic_local_transaction: "Atomic local transaction (database)",
  durable_broker_log: "Durable broker log",
  conditional_append: "Conditional (expected-version) append",
  durable_staging: "Durable staging area for invisible events",
  committed_change_history: "Committed change history (CDC)",
  atomic_deduplication: "Atomic consumer deduplication",
  durable_journal: "Independent durable journal (event store)",
};
const REQUIREMENTS = {
  db_first_visibility: "Database updated before the event is visible",
  at_most_once_effect: "At most one consumer effect per operation",
  eventual_publication: "Every accepted operation is eventually published",
  eventual_materialization: "Every accepted operation is eventually materialized",
  eventual_consumer_effect: "Every published operation is eventually consumed",
  per_key_order: "Events of one aggregate are published in decision order",
  per_key_convergence: "The newest event of each aggregate is applied last",
};
const FAILURES = {
  client_retries: "Client retries (same operation id)",
  lost_acks: "Lost acknowledgements",
  db_rollback: "Database rollback",
  broker_unavailable: "Broker unavailable on the request path",
  journal_unavailable: "Journal unavailable on the request path",
  dedup_expiry: "Consumer dedup records can expire before the last redelivery",
  append_dedup_window: "Appends are deduplicated only within a window (late retries)",
};
const AUTHORITIES = {
  database: "Database decides (state-first)",
  broker: "Broker log decides (event-first)",
  journal: "Independent journal decides (event sourcing)",
};
const AUTHORITY_ORDER = Object.keys(AUTHORITIES);

// ------------------------------------------------------------------ routing

function route() {
  const m = location.hash.match(/^#\/(\w+)(?:\/([\w-]+))?/);
  const view = m ? m[1] : "problem";
  const id = m && m[2] ? m[2] : null;
  state.view = ["problem", "candidates", "simulation", "decision"].includes(view) ? view : "problem";
  if (id !== state.runId) {
    state.runId = id;
    state.run = null;
    state.candidateFilter = { verdict: "", q: "", offset: 0 };
    state.hiddenSeries.clear();
    if (id) loadRun(id); else { state.draft = state.draft || defaultDraft(); render(); }
  } else {
    render();
  }
}
function go(view, id = state.runId) {
  location.hash = "#/" + view + (id ? "/" + id : "");
}

function defaultDraft() {
  const sc = state.meta.scenarios["db-first"];
  return {
    template: "db-first",
    problem: structuredClone(sc),
    workloadPreset: "outage-benchmark",
    workload: structuredClone(state.meta.workload_presets["outage-benchmark"]),
    objectives: [...state.meta.default_objectives],
    weights: {},
    sensitivity: false,
    include: [],
  };
}
function draftFromRun(run) {
  const r = run.request;
  const weights = {};
  for (const [m, w] of r.weights || []) weights[m] = w;
  return {
    template: "",
    problem: structuredClone(r.problem),
    workloadPreset: r.workload ? "" : "none",
    workload: r.workload ? structuredClone(r.workload) : null,
    objectives: r.objectives && r.objectives.length ? [...r.objectives] : [...state.meta.default_objectives],
    weights,
    sensitivity: !!r.workload_sensitivity,
    include: [...(r.include || [])],
  };
}

// ------------------------------------------------------------------ data

async function loadRuns() {
  try {
    state.runs = (await api("GET", "/runs")).runs;
  } catch (e) { /* keep list */ }
  renderRunList();
}

async function loadRun(id) {
  try {
    state.run = await api("GET", "/runs/" + encodeURIComponent(id));
    state.draft = draftFromRun(state.run);
  } catch (e) {
    flash("Cannot load run " + id + ": " + e.message);
    state.run = null;
  }
  render();
  schedulePoll();
}

function schedulePoll() {
  clearTimeout(state.pollTimer);
  const r = state.run;
  if (r && (r.status === "queued" || r.status === "running")) {
    state.pollTimer = setTimeout(async () => {
      if (!state.run || state.run.id !== r.id) return;
      try {
        const fresh = await api("GET", "/runs/" + encodeURIComponent(r.id));
        const finished = fresh.status !== r.status;
        state.run = fresh;
        if (finished) { render(); loadRuns(); } else renderRunBar();
      } catch (e) { /* retry */ }
      schedulePoll();
    }, 800);
  }
}

// ------------------------------------------------------------------ chrome

function renderRunList() {
  const ul = $("#run-list");
  ul.replaceChildren();
  if (!state.runs.length) ul.append(h("li", { class: "muted small" }, "No runs yet."));
  for (const r of state.runs) {
    ul.append(h("li", {},
      h("button", {
        type: "button",
        class: r.id === state.runId ? "active" : "",
        onclick: () => go(state.view === "problem" ? "candidates" : state.view, r.id),
      },
        h("span", { class: "run-name", title: r.name }, r.name),
        h("span", { class: "run-meta" }, badge(r.status), r.id,
          r.reproduction && r.reproduction.identical !== null
            ? badge(r.reproduction.identical ? "reproduced" : "differs", r.reproduction.identical ? "ok" : "bad") : null,
          r.decision ? h("span", { title: "decision recorded" }, "⚑") : null))));
  }
}

function renderTabs() {
  for (const a of document.querySelectorAll("#tabs a")) {
    const v = a.dataset.view;
    a.classList.toggle("active", v === state.view);
    a.classList.toggle("disabled", v !== "problem" && !state.runId);
    a.href = "#/" + v + (state.runId ? "/" + state.runId : "");
  }
}

function renderRunBar() {
  const bar = $("#run-bar");
  const r = state.run;
  if (!r) { bar.hidden = true; return; }
  bar.hidden = false;
  bar.replaceChildren();
  const kv = (k, v) => h("div", { class: "kv" }, h("span", {}, k), h("span", {}, v));
  bar.append(
    kv("Run", h("strong", {}, r.id)),
    kv("Status", badge(r.status)),
  );
  if (r.status === "running" && r.progress) {
    const p = r.progress;
    const pct = p.total ? Math.round(100 * p.done / p.total) : 0;
    const bar2 = h("div", {});
    bar2.style.width = pct + "%";
    bar.append(kv(p.phase || "working", h("div", { class: "row" },
      h("div", { class: "progress", role: "progressbar", "aria-valuenow": pct, "aria-valuemin": 0, "aria-valuemax": 100 }, bar2),
      h("span", { class: "small muted" }, `${p.done} / ${p.total}`))));
  }
  if (r.status === "queued" || r.status === "running") {
    bar.append(h("button", { type: "button", class: "danger small", onclick: cancelRun }, "Cancel"));
  }
  bar.append(
    kv("Input hash", h("code", { title: "FNV-1a of the canonical request and engine version" }, r.input_hash)),
    kv("Engine", h("code", {}, r.engine_version)),
    kv("Created", fmtTime(r.created_at_unix_s)),
  );
  if (r.elapsed_ms !== null && r.elapsed_ms !== undefined) bar.append(kv("Took", (r.elapsed_ms / 1000).toFixed(1) + " s"));
  if (r.reproduction) {
    const rp = r.reproduction;
    bar.append(kv("Reproduction of", h("span", {}, h("code", {}, rp.source_input_hash), " ",
      rp.identical === null ? badge("pending", "queued") : badge(rp.identical ? "identical" : "differs", rp.identical ? "ok" : "bad"))));
  }
  if (r.results && r.results.partial) bar.append(badge("partial results", "warn"));
  if (r.error) bar.append(h("span", { class: "small" }, r.error));
}

async function cancelRun() {
  try {
    await api("POST", `/runs/${encodeURIComponent(state.run.id)}/cancel`);
    flash("Cancellation requested; finished work is kept as partial results.", "ok");
    loadRun(state.run.id);
  } catch (e) { flash(e.message); }
}

function render() {
  renderTabs();
  renderRunBar();
  renderRunList();
  const v = $("#view");
  v.replaceChildren();
  if (!state.meta) return;
  if (state.runId && !state.run) { v.append(h("div", { class: "empty" }, "Loading…")); return; }
  if (state.view !== "problem" && !state.run) {
    v.append(h("div", { class: "empty" }, "No run selected. Pick a run from the list, or start one from the Problem view."));
    return;
  }
  const views = { problem: viewProblem, candidates: viewCandidates, simulation: viewSimulation, decision: viewDecision };
  v.append(views[state.view]());
}

function notReady() {
  const r = state.run;
  if (r.status === "queued" || r.status === "running")
    return h("div", { class: "empty" }, "The run is " + r.status + "… results appear here when it finishes.");
  return null;
}

// ------------------------------------------------------------------ 1. Problem

function viewProblem() {
  const d = state.draft || (state.draft = defaultDraft());
  const p = d.problem;
  const root = h("div", {});
  root.append(h("h1", {}, state.run ? "Problem — modify and recompute" : "Problem"));
  if (state.run) root.append(h("p", { class: "muted" },
    "These are the immutable inputs of ", h("strong", {}, state.run.id),
    ". Running again creates a new run; the original is kept."));

  // templates
  const tpl = h("select", {
    onchange: e => {
      const name = e.target.value;
      if (!name) return;
      d.template = name;
      d.problem = structuredClone(state.meta.scenarios[name]);
      render();
    },
  }, h("option", { value: "" }, "— start from a template —"),
    Object.keys(state.meta.scenarios).map(n => h("option", { value: n, selected: d.template === n }, n)));
  root.append(h("div", { class: "row card" }, h("strong", {}, "Template"), tpl,
    h("span", { class: "muted small" }, "Problem schema ", h("code", {}, p.schema))));

  const grid = h("div", { class: "grid2" });
  root.append(grid);

  // left: problem
  const left = h("div", { class: "card" });
  grid.append(left);
  left.append(h("h2", {}, "Problem definition"));
  left.append(h("label", { class: "field" }, "Name",
    h("input", { type: "text", value: p.name, oninput: e => { p.name = e.target.value; } })));

  left.append(h("fieldset", {}, h("legend", {}, "Allowed source of truth"),
    Object.entries(AUTHORITIES).map(([a, label]) => h("label", { class: "check" },
      h("input", { type: "checkbox", checked: p.allowed_authorities.includes(a), onchange: e => {
        p.allowed_authorities = p.allowed_authorities.filter(x => x !== a);
        if (e.target.checked) p.allowed_authorities.push(a);
        p.allowed_authorities.sort((x, y) => AUTHORITY_ORDER.indexOf(x) - AUTHORITY_ORDER.indexOf(y));
      } }), label))));

  left.append(h("fieldset", {}, h("legend", {}, "Requirements"),
    Object.entries(REQUIREMENTS).map(([k, label]) => h("label", { class: "check" },
      h("input", { type: "checkbox", checked: p.requirements[k], onchange: e => { p.requirements[k] = e.target.checked; } }), label))));

  const capTable = h("table", {}, h("thead", {}, h("tr", {}, h("th", {}, "Capability"), h("th", {}, "Available"))));
  const tb = h("tbody", {});
  for (const [k, label] of Object.entries(CAPABILITIES)) {
    tb.append(h("tr", {}, h("td", {}, label),
      h("td", {}, h("select", { "aria-label": label, onchange: e => { p.capabilities[k] = e.target.value; } },
        ["yes", "no", "unknown"].map(v => h("option", { value: v, selected: (p.capabilities[k] || "unknown") === v }, v))))));
  }
  capTable.append(tb);
  left.append(h("fieldset", {}, h("legend", {}, "Platform capabilities"),
    h("p", { class: "muted small" }, "Unknown capabilities make designs that need them CONDITIONAL, never verified."), capTable));

  const numField = (label, obj, key, hint, opts = {}) => h("label", { class: "field" }, label,
    h("input", { type: "number", class: "num", value: obj[key], min: opts.min, max: opts.max, step: opts.step || 1,
      oninput: e => { obj[key] = e.target.value === "" ? null : Number(e.target.value); } }),
    hint ? h("span", { class: "hint" }, hint) : null);

  left.append(h("fieldset", {}, h("legend", {}, "Domain (finite model scope)"),
    h("div", { class: "row" },
      numField("Stock", p.domain, "stock", null, { min: 0, max: 255 }),
      h("label", { class: "field" }, "Operation quantities",
        h("input", { type: "text", value: p.domain.quantities.join(", "), oninput: e => {
          p.domain.quantities = e.target.value.split(/[,\s]+/).filter(Boolean).map(Number);
        } }), h("span", { class: "hint" }, "1–3 concurrent operations")),
      h("label", { class: "field" }, "Aggregate keys",
        h("input", { type: "text", value: (p.domain.keys || []).join(", "), oninput: e => {
          const keys = e.target.value.split(/[,\s]+/).filter(Boolean).map(Number);
          if (keys.length) p.domain.keys = keys; else delete p.domain.keys;
        } }), h("span", { class: "hint" }, "one per operation (0–2); empty = one aggregate")))));

  left.append(h("fieldset", {}, h("legend", {}, "Failure model"),
    numField("Max crashes per run", p.failures, "max_crashes", null, { min: 0, max: 3 }),
    Object.entries(FAILURES).map(([k, label]) => h("label", { class: "check" },
      h("input", { type: "checkbox", checked: p.failures[k], onchange: e => { p.failures[k] = e.target.checked; } }), label))));

  left.append(h("fieldset", {}, h("legend", {}, "Search limits"),
    h("div", { class: "row" },
      numField("Max request-path steps", p.limits, "max_steps", null, { min: 1, max: 4 }),
      numField("Max states / candidate", p.limits, "max_states", null, { min: 1 }),
      numField("Max candidates", p.limits, "max_candidates", null, { min: 1 }))));

  // right: workload + objectives
  const right = h("div", {});
  grid.append(right);
  right.append(workloadCard(d), objectivesCard(d));

  // actions
  const actions = h("div", { class: "row card" },
    h("button", { type: "button", onclick: validateProblem }, "Validate problem"),
    h("button", { type: "button", class: "primary", onclick: startRun }, state.run ? "Run again with these inputs" : "Synthesize, verify & simulate"),
    h("span", { class: "muted small" }, "Runs execute in the background; you can cancel them."));
  root.append(actions);
  root.append(h("div", { id: "properties" }));
  return root;
}

function workloadCard(d) {
  const card = h("div", { class: "card" });
  card.append(h("h2", {}, "Workload (simulation)"));
  const presets = state.meta.workload_presets;
  card.append(h("label", { class: "field" }, "Preset",
    h("select", {
      onchange: e => {
        const v = e.target.value;
        d.workloadPreset = v;
        d.workload = v === "none" ? null : v ? structuredClone(presets[v]) : d.workload;
        render();
      },
    },
      h("option", { value: "none", selected: d.workloadPreset === "none" }, "No simulation (verification only)"),
      h("option", { value: "", selected: d.workloadPreset === "" }, "Custom / from run"),
      Object.keys(presets).map(n => h("option", { value: n, selected: d.workloadPreset === n }, n)))));
  if (!d.workload) return card;
  const w = d.workload;
  const json = h("textarea", { rows: 14, spellcheck: "false", "aria-label": "Workload JSON" });
  const sync = () => { json.value = JSON.stringify(w, null, 2); };
  const num = (label, get, set, hint) => h("label", { class: "field" }, label,
    h("input", { type: "number", class: "num", step: "any", value: get(), oninput: e => { set(Number(e.target.value)); d.workloadPreset = ""; sync(); } }),
    hint ? h("span", { class: "hint" }, hint) : null);
  card.append(h("div", { class: "row" },
    h("label", { class: "field" }, "Arrivals",
      h("select", { onchange: e => { w.arrival.kind = e.target.value; sync(); } },
        ["constant", "poisson"].map(k => h("option", { value: k, selected: w.arrival.kind === k }, k)))),
    num("Rate (ops/s)", () => w.arrival.rate_per_s, v => { w.arrival.rate_per_s = v; }),
    num("Duration (s)", () => w.duration_s, v => { w.duration_s = v; }),
    num("Aggregates", () => w.aggregates ?? 1, v => { w.aggregates = v; },
      "ordered workers hold back only the same aggregate"),
    num("Seed", () => w.seed, v => { w.seed = v; }),
    num("Repetitions", () => w.repetitions, v => { w.repetitions = v; })));
  const windows = list => list.map(o => `${o.start_s}-${o.end_s}`).join(", ");
  const parseWindows = t => t.split(",").map(x => x.trim()).filter(Boolean).map(x => {
    const [a, b] = x.split("-").map(Number);
    return { start_s: a, end_s: b };
  });
  card.append(h("div", { class: "row" },
    h("label", { class: "field" }, "Broker outages (s)",
      h("input", { type: "text", value: windows(w.failures.broker_outages), placeholder: "60-120, 200-210",
        oninput: e => { w.failures.broker_outages = parseWindows(e.target.value); d.workloadPreset = ""; sync(); } })),
    h("label", { class: "field" }, "Database outages (s)",
      h("input", { type: "text", value: windows(w.failures.db_outages), placeholder: "none",
        oninput: e => { w.failures.db_outages = parseWindows(e.target.value); d.workloadPreset = ""; sync(); } })),
    h("label", { class: "field" }, "Journal outages (s)",
      h("input", { type: "text", value: windows(w.failures.journal_outages || []), placeholder: "none",
        oninput: e => { w.failures.journal_outages = parseWindows(e.target.value); d.workloadPreset = ""; sync(); } }))));
  sync();
  json.addEventListener("change", () => {
    try {
      d.workload = JSON.parse(json.value);
      d.workloadPreset = "";
      flash("");
      render();
    } catch (e) { flash("Workload JSON: " + e.message); }
  });
  card.append(h("details", {}, h("summary", {}, "All workload parameters (JSON)"),
    h("p", { class: "muted small" }, "Capacities, latencies, ack loss, retries, sizes, storage, costs. Edits apply when the field loses focus."), json));
  return card;
}

function objectivesCard(d) {
  const card = h("div", { class: "card" });
  card.append(h("h2", {}, "Objectives & priorities"));
  card.append(h("p", { class: "muted small" },
    "Selected objectives define Pareto dominance. Weights are optional and only rank the frontier; they are disclosed in the result."));
  const t = h("table", {}, h("thead", {}, h("tr", {}, h("th", {}, "Objective"), h("th", {}, "Direction"), h("th", {}, "Weight"))));
  const tb = h("tbody", {});
  for (const m of state.meta.metrics) {
    const on = d.objectives.includes(m.key);
    tb.append(h("tr", {},
      h("td", {}, h("label", { class: "check" }, h("input", { type: "checkbox", checked: on, onchange: e => {
        d.objectives = d.objectives.filter(x => x !== m.key);
        if (e.target.checked) d.objectives.push(m.key); else delete d.weights[m.key];
        render();
      } }), m.key.replace(/_/g, " "), h("span", { class: "muted small" }, ` (${m.unit})`))),
      h("td", { class: "muted small" }, m.higher_is_better ? "maximize" : "minimize"),
      h("td", {}, on ? h("input", { type: "number", class: "num", min: 0, step: "any", value: d.weights[m.key] ?? "", placeholder: "–",
        "aria-label": "weight for " + m.key,
        oninput: e => { if (e.target.value === "") delete d.weights[m.key]; else d.weights[m.key] = Number(e.target.value); } }) : null)));
  }
  t.append(tb);
  card.append(h("div", { class: "table-wrap" }, t));
  card.append(h("label", { class: "check" }, h("input", { type: "checkbox", checked: d.sensitivity, onchange: e => { d.sensitivity = e.target.checked; } }),
    "Workload sensitivity (re-run with ×0.5 / ×1.5 arrival rate and scaled outages)"));
  card.append(h("details", {}, h("summary", {}, "Also simulate catalog reference designs"),
    state.meta.catalog.map(c => h("label", { class: "check" },
      h("input", { type: "checkbox", checked: d.include.includes(c.id), onchange: e => {
        d.include = d.include.filter(x => x !== c.id);
        if (e.target.checked) d.include.push(c.id);
      } }), c.name, h("code", { class: "muted" }, c.id))),
    h("p", { class: "muted small" }, "They are verified first; only verified designs are simulated.")));
  return card;
}

function buildRequest() {
  const d = state.draft;
  const objectives = state.meta.metrics.map(m => m.key).filter(k => d.objectives.includes(k));
  const isDefault = objectives.length === state.meta.default_objectives.length &&
    state.meta.default_objectives.every(k => objectives.includes(k));
  return {
    problem: d.problem,
    workload: d.workload,
    objectives: isDefault ? [] : objectives,
    weights: Object.entries(d.weights).filter(([k]) => objectives.includes(k)),
    workload_sensitivity: d.sensitivity,
    include: d.include,
  };
}

async function validateProblem() {
  const out = $("#properties");
  out.replaceChildren();
  try {
    const r = await api("POST", "/problems", state.draft.problem);
    flash("Problem is valid (" + r.id + ").", "ok");
    const t = h("table", {}, h("thead", {}, h("tr", {}, ["Code", "Property", "Formula", "Origin"].map(x => h("th", {}, x)))),
      h("tbody", {}, r.properties.map(p => h("tr", {}, h("td", {}, h("strong", {}, p.code)), h("td", {}, p.title), h("td", {}, h("code", {}, p.formula)), h("td", { class: "muted" }, p.origin)))));
    out.append(h("div", { class: "card" }, h("h2", {}, "Properties that will be verified"), t));
  } catch (e) { flash("Invalid problem:\n• " + (e.errors || [e.message]).join("\n• ")); }
}

async function startRun() {
  try {
    const r = await api("POST", "/runs", buildRequest());
    flash("Run " + r.id + " queued.", "ok");
    await loadRuns();
    go("candidates", r.id);
  } catch (e) { flash("Cannot start the run:\n• " + (e.errors || [e.message]).join("\n• ")); }
}

// ------------------------------------------------------------------ 2. Candidates

const PRIMITIVE_LABELS = {
  read_check: ["READ_CHECK", "read & validate"],
  publish: ["PUBLISH", "send event to broker"],
  stage: ["STAGE", "invisible staged event"],
  release: ["RELEASE", "make staged event visible"],
};
function stepLabel(st) {
  if (st.primitive === "db_commit") {
    const parts = [st.check && "check", st.effect && "effect", st.outbox && "outbox row", st.history && "change history"].filter(Boolean);
    return ["DB_COMMIT", parts.join(" + ") || "commit"];
  }
  if (st.primitive === "append") return ["APPEND", st.guard ? "expected-version guard" : "unguarded"];
  if (st.primitive === "journal") return ["JOURNAL", st.guard ? "expected-version guard" : "unguarded"];
  return PRIMITIVE_LABELS[st.primitive] || [st.primitive.toUpperCase(), ""];
}
const ord = w => (w.positional ? ", ordered, replay from position" : w.ordered ? ", ordered" : "");
const WORKER_LABELS = {
  outbox_relay: w => "outbox relay" + (w.positional ? " (replay from position)" : w.ordered ? " (ordered)" : ""),
  outbox_cleanup: w => "outbox cleanup" + (w.require_sent ? " (after send)" : " (unsafe)"),
  projector: () => "projector",
  log_expiry: w => "log expiry" + (w.require_projected ? " (after projection)" : " (unsafe)"),
  history_relay: w => "history relay (CDC" + ord(w) + ")",
  history_expiry: w => "history expiry" + (w.require_published ? " (after publish)" : " (unsafe)"),
  resolver: w => "resolver" + (w.fence || w.ordered ? " (" + [w.fence && "fenced", w.ordered && "ordered"].filter(Boolean).join(", ") + ")" : ""),
  journal_projector: () => "journal projector",
  journal_relay: w => "journal relay" + (w.after_projection || w.ordered
    ? " (" + [w.after_projection && "after projection", w.ordered && "ordered"].filter(Boolean).join(", ") + ")" : ""),
  journal_expiry: w => "journal expiry" + (w.require_done ? " (after projection + publish)" : " (unsafe)"),
};

function protocolDiagram(proto) {
  const steps = proto.steps;
  const bw = 150, bh = 46, gap = 34, x0 = 70;
  const width = Math.max(x0 + steps.length * (bw + gap) + 60, 420);
  const workers = proto.workers || [];
  const height = 70 + (workers.length ? 50 : 0);
  const svg = s("svg", { class: "diagram", viewBox: `0 0 ${width} ${height}`, role: "img",
    "aria-label": "Request path: " + steps.map(st => stepLabel(st)[0]).join(" then ") });
  const defs = s("defs", {}, s("marker", { id: "ah-" + proto.id.replace(/\W/g, ""), viewBox: "0 0 10 10", refX: 9, refY: 5, markerWidth: 7, markerHeight: 7, orient: "auto" },
    s("path", { d: "M0,0 L10,5 L0,10 z", class: "arrowhead" })));
  svg.append(defs);
  const mid = `url(#ah-${proto.id.replace(/\W/g, "")})`;
  svg.append(s("text", { x: 0, y: 33 }, "client"));
  let x = x0;
  svg.append(s("line", { x1: 40, y1: 29, x2: x - 4, y2: 29, class: "arrow", "marker-end": mid }));
  const authority = proto.authority;
  steps.forEach((st, i) => {
    const [title, sub] = stepLabel(st);
    const commit = (authority === "database" && st.primitive === "db_commit") || (authority === "broker" && st.primitive === "append")
      || (authority === "journal" && st.primitive === "journal");
    svg.append(s("rect", { x, y: 6, width: bw, height: bh, rx: 6, class: "box" + (commit ? " commit" : "") }));
    svg.append(s("text", { x: x + 10, y: 25 }, title + (commit ? " ◆" : "")));
    svg.append(s("text", { x: x + 10, y: 41, class: "sub" }, sub.length > 26 ? sub.slice(0, 25) + "…" : sub));
    x += bw;
    if (i < steps.length - 1) {
      svg.append(s("line", { x1: x + 2, y1: 29, x2: x + gap - 4, y2: 29, class: "arrow", "marker-end": mid }));
      x += gap;
    }
  });
  svg.append(s("line", { x1: x + 2, y1: 29, x2: x + 28, y2: 29, class: "arrow", "marker-end": mid }));
  svg.append(s("text", { x: x + 32, y: 33, class: "sub" }, "ack"));
  let wx = x0;
  for (const w of workers) {
    const label = (WORKER_LABELS[w.worker] || (() => w.worker))(w);
    const ww = Math.max(110, label.length * 6.6 + 20);
    svg.append(s("rect", { x: wx, y: 68, width: ww, height: 30, rx: 15, class: "worker" }));
    svg.append(s("text", { x: wx + 12, y: 87, class: "sub" }, "⟳ " + label));
    wx += ww + 10;
  }
  const natural = Math.max(width, wx + 10);
  svg.setAttribute("viewBox", `0 0 ${natural} ${height}`);
  svg.style.maxWidth = natural + "px";
  return svg;
}

function traceTable(ce) {
  if (!ce) return null;
  const rows = [];
  const add = (steps, cls, offset) => steps.forEach((t, i) => rows.push(h("tr", { class: cls }, h("td", {}, offset + i), h("td", {}, t.action), h("td", { class: "state" }, t.state))));
  if (ce.kind === "safety") add(ce.trace, "", 0);
  else { add(ce.prefix, "", 0); add(ce.cycle, "cycle", ce.prefix.length); }
  return h("div", {},
    ce.kind === "safety"
      ? h("p", {}, h("strong", {}, "Violation: "), ce.violation, h("span", { class: "muted" }, ` — shortest trace, ${ce.trace.length - 1} step(s)`))
      : h("p", {}, h("strong", {}, `Liveness counterexample for ${ce.op}: `), "the highlighted cycle repeats forever under fair scheduling",
        ce.stutters ? " (the system can also stop taking progress steps)" : ""),
    h("div", { class: "table-wrap" }, h("table", { class: "trace" }, h("thead", {}, h("tr", {}, h("th", {}, "#"), h("th", {}, "Action"), h("th", {}, "State after"))), h("tbody", {}, rows))));
}

function propertiesTable(report) {
  return h("div", { class: "table-wrap" }, h("table", {},
    h("thead", {}, h("tr", {}, ["Property", "Verdict", "Detail"].map(x => h("th", {}, x)))),
    h("tbody", {}, report.properties.map(pr => [
      h("tr", {}, h("td", {}, h("strong", {}, pr.id), " ", pr.title, h("div", {}, h("code", { class: "muted" }, pr.formula))),
        h("td", {}, badge(pr.verdict)), h("td", {}, pr.detail)),
      pr.counterexample ? h("tr", {}, h("td", { colspan: 3 }, h("details", { open: true }, h("summary", {}, "Counterexample"), traceTable(pr.counterexample)))) : null,
    ]))));
}

async function showCandidate(id, container) {
  container.replaceChildren(h("div", { class: "card detail-panel" }, h("p", { class: "muted" }, "Verifying ", h("code", {}, id), " exhaustively…")));
  container.scrollIntoView({ behavior: "smooth", block: "nearest" });
  try {
    const d = await api("GET", `/runs/${encodeURIComponent(state.run.id)}/candidates/${encodeURIComponent(id)}`);
    const r = d.report;
    const lbl = d.recognition.patterns.length ? d.recognition.patterns.join(" + ") : "unnamed composition";
    container.replaceChildren(h("div", { class: "card detail-panel" },
      h("div", { class: "row" }, h("h2", {}, lbl), badge(r.verdict), h("span", { class: "spacer" }),
        h("button", { type: "button", class: "small", onclick: () => container.replaceChildren() }, "Close")),
      h("p", {}, h("code", {}, r.protocol.id), " — ", h("code", { class: "muted" }, r.signature)),
      protocolDiagram(r.protocol),
      d.recognition.tactics.length ? h("div", { class: "chips" }, d.recognition.tactics.map(t => h("span", { class: "chip" }, t))) : null,
      h("p", { class: "muted small" }, `Explored ${r.exploration.states.toLocaleString()} states, ${r.exploration.transitions.toLocaleString()} transitions`,
        r.exploration.complete ? " (complete)" : " (budget reached — incomplete)",
        `; ${r.exploration.operations} operation(s), ≤ ${r.exploration.max_crashes} crash(es).`),
      r.reasons.length ? h("ul", {}, r.reasons.map(x => h("li", {}, x))) : null,
      propertiesTable(r),
      r.capabilities.length ? h("details", {}, h("summary", {}, "Capabilities needed"),
        h("ul", {}, r.capabilities.map(c => h("li", {}, `${c.capability.replace(/_/g, " ")} — ${c.needed_for} (declared: ${c.declared})`)))) : null,
      h("details", {}, h("summary", {}, "Assumptions"), h("ul", {}, r.assumptions.map(a => h("li", {}, a))))));
  } catch (e) {
    container.replaceChildren(h("div", { class: "card" }, "Cannot load candidate: " + e.message));
  }
}

function designCard(d, detailBox) {
  const r = d.report;
  return h("div", { class: "card design-card" },
    h("h3", {}, d.recognition.patterns.length ? d.recognition.patterns.join(" + ") : "Unnamed composition", badge(r.verdict)),
    h("div", {}, h("code", {}, r.protocol.id)),
    protocolDiagram(r.protocol),
    h("div", { class: "chips" },
      d.recognition.tactics.map(t => h("span", { class: "chip" }, t)),
      h("span", { class: "chip" }, `${r.exploration.states} states`),
      d.extensions ? h("span", { class: "chip", title: "verified candidates that add steps or workers to this design" }, `${d.extensions} verified extensions`) : null,
      d.equivalents.length ? h("span", { class: "chip", title: d.equivalents.join(", ") }, `${d.equivalents.length} behaviourally identical`) : null),
    r.verdict === "CONDITIONAL" ? h("p", { class: "small" }, r.reasons.join("; ")) : null,
    h("button", { type: "button", class: "small", onclick: () => showCandidate(r.protocol.id, detailBox) }, "Evidence & properties"));
}

function viewCandidates() {
  const root = h("div", {});
  const nr = notReady(); if (nr) { root.append(nr); return root; }
  const syn = state.run.results.synthesis;
  if (!syn) { root.append(h("div", { class: "empty" }, state.run.error || "No synthesis results.")); return root; }
  const detailBox = h("div", {});
  const c = syn.counts, st = syn.search;
  const outcomeText = {
    solutions: ["good", "Verified designs found"],
    conditional_only: ["warn", "Only conditional designs — they depend on capabilities declared unknown"],
    no_valid_solution: ["bad", "No valid design under the stated constraints"],
    inconclusive: ["warn", "Inconclusive — budgets reached or the run was cancelled"],
  }[syn.outcome];
  root.append(h("div", { class: "banner " + outcomeText[0] },
    h("h2", {}, outcomeText[1]),
    h("div", {}, `${st.verified_models.toLocaleString()} candidates verified (${st.distinct_models.toLocaleString()} distinct models): `,
      badge(`${c.verified} verified`, "verified"), " ", badge(`${c.conditional} conditional`, "conditional"), " ",
      badge(`${c.inconclusive} inconclusive`, "inconclusive"), " ", badge(`${c.rejected} rejected`, "rejected")),
    h("div", { class: "small muted" }, `Request paths up to ${st.max_steps} steps over ${st.step_variants} step variants; `,
      `${st.sequences_pruned.toLocaleString()} of ${st.sequences_considered.toLocaleString()} sequences and `,
      `${st.combinations_pruned.toLocaleString()} of ${st.combinations_considered.toLocaleString()} combinations pruned by stated rules.`,
      st.truncated ? " Enumeration truncated by max_candidates." : "",
      st.cancelled ? " Cancelled: only part of the candidates were verified." : "")));

  if (syn.minimal_verified.length) {
    root.append(h("h2", {}, "Minimal verified designs"),
      h("p", { class: "muted small" }, "Each holds every property within model scope; no smaller verified design exists inside it."),
      h("div", { class: "grid2" }, syn.minimal_verified.map(d => designCard(d, detailBox))));
  }
  if (syn.minimal_conditional.length) {
    root.append(h("h2", {}, "Conditional designs"),
      h("div", { class: "grid2" }, syn.minimal_conditional.map(d => designCard(d, detailBox))));
  }
  root.append(detailBox);
  if (syn.conflicts.length) {
    root.append(h("div", { class: "card" }, h("h2", {}, "Minimal relaxations"),
      h("p", { class: "muted small" }, "Relaxing these constraints together would admit a verified design.", syn.conflicts_bounded ? " (Analysis budget reached: may not be minimal.)" : ""),
      h("ul", {}, syn.conflicts.map(r => h("li", {}, "Relax ", h("strong", {}, r.relax.join(" and ")), " → admits ",
        h("button", { type: "button", class: "link", onclick: () => showCandidate(r.example, detailBox) }, r.example), ` (${r.label})`)))));
  }
  if (syn.rejections.length) {
    root.append(h("div", { class: "card" }, h("h2", {}, "Why candidates were rejected"),
      h("p", { class: "muted small" }, "Grouped by the first violated property; each group shows the shortest counterexample of one example."),
      syn.rejections.map(g => {
        const pr = g.example.properties.find(p => p.verdict === "REJECTED" && p.counterexample);
        return h("details", {}, h("summary", {}, h("strong", {}, g.property), " ", g.title, " — ",
          `${g.count.toLocaleString()} candidate(s), e.g. `, h("code", {}, g.example.protocol.id)),
          h("div", { class: "card" }, protocolDiagram(g.example.protocol), pr ? traceTable(pr.counterexample) : null));
      })));
  }
  root.append(h("div", { class: "card" }, h("h2", {}, "Pruning rules applied"),
    h("div", { class: "table-wrap" }, h("table", {}, h("thead", {}, h("tr", {}, ["Rule", "Level", "Reason", "Count", "Example"].map(x => h("th", {}, x)))),
      h("tbody", {}, syn.pruning.map(p => h("tr", {}, h("td", {}, h("code", {}, p.rule)), h("td", {}, p.level), h("td", {}, p.reason),
        h("td", { class: "num" }, p.count.toLocaleString()), h("td", {}, h("code", {}, p.example)))))))));
  root.append(candidateTable(detailBox));
  return root;
}

function candidateTable(detailBox) {
  const f = state.candidateFilter;
  const card = h("div", { class: "card" });
  const body = h("tbody", {});
  const status = h("span", { class: "muted small" });
  const pager = h("div", { class: "row" });
  const load = async () => {
    const q = new URLSearchParams({ verdict: f.verdict, q: f.q, offset: f.offset, limit: 50 });
    try {
      const r = await api("GET", `/runs/${encodeURIComponent(state.run.id)}/candidates?${q}`);
      body.replaceChildren(...r.items.map(c => h("tr", { class: "clickable", tabindex: 0, onclick: () => showCandidate(c.id, detailBox),
        onkeydown: e => { if (e.key === "Enter") showCandidate(c.id, detailBox); } },
        h("td", {}, h("code", {}, c.id)), h("td", {}, badge(c.verdict)), h("td", {}, c.violated.join(", ")),
        h("td", { class: "num" }, c.states.toLocaleString()), h("td", {}, c.minimal ? "minimal" : ""),
        h("td", {}, c.recognition.patterns.join(" + ")), h("td", { class: "muted" }, c.equivalent_to ? "≡ " + c.equivalent_to : ""))));
      status.textContent = `${r.total.toLocaleString()} match(es); showing ${r.total ? f.offset + 1 : 0}–${Math.min(f.offset + 50, r.total)}`;
      pager.replaceChildren(
        h("button", { type: "button", class: "small", disabled: f.offset === 0, onclick: () => { f.offset = Math.max(0, f.offset - 50); load(); } }, "‹ Prev"),
        h("button", { type: "button", class: "small", disabled: f.offset + 50 >= r.total, onclick: () => { f.offset += 50; load(); } }, "Next ›"));
    } catch (e) { status.textContent = e.message; }
  };
  let timer;
  card.append(h("h2", {}, "All candidates"),
    h("div", { class: "row" },
      h("select", { "aria-label": "verdict filter", onchange: e => { f.verdict = e.target.value; f.offset = 0; load(); } },
        ["", "VERIFIED", "CONDITIONAL", "INCONCLUSIVE", "UNKNOWN", "REJECTED"].map(v => h("option", { value: v, selected: f.verdict === v }, v || "all verdicts"))),
      h("input", { type: "search", placeholder: "filter by id, property, pattern…", value: f.q, "aria-label": "filter candidates",
        oninput: e => { clearTimeout(timer); timer = setTimeout(() => { f.q = e.target.value; f.offset = 0; load(); }, 250); } }),
      status, h("span", { class: "spacer" }), pager),
    h("div", { class: "table-wrap" }, h("table", {}, h("thead", {}, h("tr", {}, ["Candidate", "Verdict", "Violated", "States", "", "Structure resembles", "Equivalent to"].map(x => h("th", {}, x)))), body)));
  load();
  return card;
}

// ------------------------------------------------------------------ 3. Simulation

const SERIES_VARS = ["--series-1", "--series-2", "--series-3", "--series-4", "--series-5", "--series-6", "--series-7", "--series-8"];
function seriesColor(i) {
  return getComputedStyle(document.documentElement).getPropertyValue(SERIES_VARS[i % SERIES_VARS.length]).trim();
}

/// Line chart with crosshair tooltip. series: [{key, name, color, points:[[x,y]]}]
function lineChart({ title, series, yFmt, xLabel, windows }) {
  const W = 720, H = 260, m = { l: 64, r: 16, t: 12, b: 34 };
  const wrap = h("div", { class: "chart" });
  wrap.append(h("h3", {}, title));
  const visible = series.filter(se => !state.hiddenSeries.has(se.key));
  const legend = h("div", { class: "legend" }, series.map(se => h("button", {
    type: "button", class: state.hiddenSeries.has(se.key) ? "off" : "", "aria-pressed": String(!state.hiddenSeries.has(se.key)),
    onclick: () => { state.hiddenSeries.has(se.key) ? state.hiddenSeries.delete(se.key) : state.hiddenSeries.add(se.key); render(); },
  }, (() => { const sw = h("span", { class: "sw" }); sw.style.background = se.color; return sw; })(), se.name)));
  wrap.append(legend);
  const xs = series.flatMap(se => se.points.map(p => p[0]));
  const xMax = Math.max(1, ...xs);
  const yMax = Math.max(1, ...visible.flatMap(se => se.points.map(p => p[1])));
  const nice = v => { const p = Math.pow(10, Math.floor(Math.log10(v))); const f = v / p; return (f <= 1 ? 1 : f <= 2 ? 2 : f <= 2.5 ? 2.5 : f <= 5 ? 5 : 10) * p; };
  const yStep = nice(yMax / 4);
  const yTicks = Math.max(1, Math.ceil(yMax / yStep - 1e-9));
  const yTop = yStep * yTicks;
  const X = x => m.l + (x / xMax) * (W - m.l - m.r);
  const Y = y => H - m.b - (y / yTop) * (H - m.t - m.b);
  const svg = s("svg", { viewBox: `0 0 ${W} ${H}`, role: "img", "aria-label": title });
  for (const w of windows || []) {
    svg.append(s("rect", { x: X(w.start_s), y: m.t, width: Math.max(1, X(w.end_s) - X(w.start_s)), height: H - m.t - m.b, class: "outage" }));
    svg.append(s("text", { x: X(w.start_s) + 3, y: m.t + 11, class: "outage-label" }, w.label));
  }
  const g = s("g", { class: "axis" });
  for (let i = 0; i <= yTicks; i++) {
    const v = yStep * i;
    g.append(s("line", { x1: m.l, x2: W - m.r, y1: Y(v), y2: Y(v), class: i ? "gridline" : "baseline" }));
    g.append(s("text", { x: m.l - 6, y: Y(v) + 4, "text-anchor": "end" }, yFmt(v)));
  }
  const xt = nice(xMax / 6);
  for (let v = 0; v <= xMax + 1e-9; v += xt) g.append(s("text", { x: X(v), y: H - m.b + 16, "text-anchor": "middle" }, fmtNum(v)));
  g.append(s("text", { x: W - m.r, y: H - 2, "text-anchor": "end", class: "axis-label" }, xLabel));
  svg.append(g);
  for (const se of visible) {
    const d = se.points.map((p, i) => (i ? "L" : "M") + X(p[0]).toFixed(1) + "," + Y(p[1]).toFixed(1)).join("");
    svg.append(s("path", { d, class: "series", stroke: se.color }));
  }
  // direct labels at line ends when few series
  if (visible.length <= 4) {
    const placed = [];
    for (const se of visible) {
      const last = se.points[se.points.length - 1];
      if (!last) continue;
      let y = Y(last[1]) - 6;
      while (placed.some(p => Math.abs(p - y) < 12)) y -= 12;
      placed.push(y);
      svg.append(s("text", { x: X(last[0]) - 4, y, "text-anchor": "end", class: "direct" }, se.short || se.name));
    }
  }
  const cross = s("line", { y1: m.t, y2: H - m.b, class: "crosshair", visibility: "hidden" });
  const dots = s("g", {});
  svg.append(cross, dots);
  const tip = h("div", { class: "tooltip", hidden: true });
  const hit = s("rect", { x: m.l, y: m.t, width: W - m.l - m.r, height: H - m.t - m.b, fill: "transparent" });
  const move = ev => {
    const pt = svg.createSVGPoint(); pt.x = ev.clientX; pt.y = ev.clientY;
    const loc = pt.matrixTransform(svg.getScreenCTM().inverse());
    const xv = (loc.x - m.l) / (W - m.l - m.r) * xMax;
    cross.setAttribute("x1", loc.x); cross.setAttribute("x2", loc.x); cross.setAttribute("visibility", "visible");
    dots.replaceChildren();
    const rows = [];
    for (const se of visible) {
      let best = se.points[0];
      for (const p of se.points) if (Math.abs(p[0] - xv) < Math.abs(best[0] - xv)) best = p;
      if (!best) continue;
      dots.append(s("circle", { cx: X(best[0]), cy: Y(best[1]), r: 4, fill: se.color, class: "dot" }));
      const sw = h("span", { class: "sw" }); sw.style.background = se.color;
      rows.push(h("div", {}, sw, se.name + ": ", h("strong", {}, yFmt(best[1]))));
    }
    tip.replaceChildren(h("div", { class: "muted" }, `t = ${fmtNum(Math.round(xv * 10) / 10)} s`), ...rows);
    tip.hidden = false;
    const box = wrap.getBoundingClientRect();
    const left = ev.clientX - box.left + 14;
    tip.style.left = Math.min(left, box.width - 260) + "px";
    tip.style.top = (ev.clientY - box.top + 10) + "px";
  };
  hit.addEventListener("mousemove", move);
  hit.addEventListener("mouseleave", () => { tip.hidden = true; cross.setAttribute("visibility", "hidden"); dots.replaceChildren(); });
  svg.append(hit);
  wrap.append(svg, tip);
  return wrap;
}

function metricInfo(key) { return state.meta.metrics.find(m => m.key === key) || { unit: "", higher_is_better: false }; }

function viewSimulation() {
  const root = h("div", {});
  const nr = notReady(); if (nr) { root.append(nr); return root; }
  const res = state.run.results;
  const cmp = res.comparison;
  if (!cmp) {
    root.append(h("div", { class: "empty" }, h("p", {}, "No simulation results."), (res.comparison_errors || []).map(e => h("p", {}, e))));
    return root;
  }
  const w = cmp.request.workload;
  const designs = cmp.designs;
  const frontier = new Set(cmp.pareto.frontier);
  const dominatedBy = Object.fromEntries(cmp.pareto.dominated.map(d => [d.id, d.dominated_by]));
  const colorOf = Object.fromEntries(designs.map((d, i) => [d.id, seriesColor(i)]));
  const shortName = d => (d.label || d.id).split(" / ")[0].split(" + ")[0] + (d.role.includes("retention") ? " + retention" : "");

  root.append(h("div", { class: "card" }, h("h2", {}, "Workload: " + w.name),
    h("p", { class: "muted" }, `${w.arrival.kind} arrivals at ${w.arrival.rate_per_s}/s for ${w.duration_s} s (warm-up ${w.warmup_s} s, drain ${w.drain_s} s); `,
      `${w.aggregates ?? 1} aggregate(s); seed ${w.seed}, ${w.repetitions} repetition(s) with common random numbers. `,
      w.failures.broker_outages.length ? `Broker outages: ${w.failures.broker_outages.map(o => o.start_s + "–" + o.end_s + " s").join(", ")}. ` : "",
      w.failures.db_outages.length ? `Database outages: ${w.failures.db_outages.map(o => o.start_s + "–" + o.end_s + " s").join(", ")}. ` : "",
      (w.failures.journal_outages || []).length ? `Journal outages: ${w.failures.journal_outages.map(o => o.start_s + "–" + o.end_s + " s").join(", ")}. ` : ""),
    h("p", { class: "small muted" }, "Only VERIFIED designs are simulated. Differences within twice the combined standard error count as ties.")));

  // metrics table
  const objs = cmp.pareto.objectives;
  const best = {};
  for (const o of objs) {
    const vals = designs.map(d => d.simulation.summary[o.metric]).filter(st => st && st.n > 0 && !st.infinite_runs).map(st => st.mean);
    if (vals.length) best[o.metric] = o.direction === "maximize" ? Math.max(...vals) : Math.min(...vals);
  }
  const table = h("table", {},
    h("thead", {}, h("tr", {}, h("th", {}, "Design"), h("th", {}, "Pareto"),
      objs.map(o => h("th", { class: "num", title: metricInfo(o.metric).unit }, o.metric.replace(/_/g, " "), " ", o.direction === "maximize" ? "↑" : "↓")))),
    h("tbody", {}, designs.map(d => {
      const sw = h("span", { class: "sw" }); sw.style.background = colorOf[d.id];
      return h("tr", {},
        h("td", {}, h("div", {}, sw, h("strong", {}, d.label)), h("code", { class: "muted small" }, d.id), h("div", { class: "small muted" }, d.role)),
        h("td", {}, frontier.has(d.id) ? badge("frontier") : h("span", { title: "dominated by " + (dominatedBy[d.id] || []).join(", ") }, badge("dominated"))),
        objs.map(o => {
          const st = d.simulation.summary[o.metric];
          const isBest = st && st.n > 0 && !st.infinite_runs && best[o.metric] === st.mean;
          return h("td", { class: "num" + (isBest ? " best-cell" : "") }, isBest ? h("strong", {}, fmtStat(st, metricInfo(o.metric).unit)) : fmtStat(st, metricInfo(o.metric).unit));
        }));
    })));
  root.append(h("div", { class: "card" }, h("h2", {}, "Metrics (mean ± standard deviation over repetitions)"),
    h("p", { class: "small muted" }, "Bold = best observed value per objective. ∞ = the backlog never recovered."),
    h("div", { class: "table-wrap" }, table),
    cmp.pareto.not_applicable.length ? h("p", { class: "small" }, "Not applicable to this workload: ",
      cmp.pareto.not_applicable.map(([m, why]) => `${m} (${why})`).join("; ")) : null));

  // charts (first repetition)
  const outages = [...w.failures.broker_outages.map(o => ({ ...o, label: "broker outage" })), ...w.failures.db_outages.map(o => ({ ...o, label: "database outage" })),
    ...(w.failures.journal_outages || []).map(o => ({ ...o, label: "journal outage" }))];
  const mk = (field) => designs.map(d => ({
    key: d.id, name: d.label + (d.role.includes("retention") ? " + retention" : ""), short: shortName(d), color: colorOf[d.id],
    points: (d.simulation.runs[0].series || []).map(p => [p.t_s, p[field]]),
  }));
  root.append(h("div", { class: "card" },
    h("p", { class: "small muted" }, `Time series of the first repetition (seed ${w.seed}). Designs with identical values draw on top of each other: click a legend entry to hide a design; hover for values.`),
    lineChart({ title: "Outstanding operations (accepted, not yet published or materialized)", series: mk("outstanding_gap"), yFmt: fmtNum, xLabel: "time (s)", windows: outages }),
    lineChart({ title: "Storage held for recovery", series: mk("storage_bytes"), yFmt: fmtBytes, xLabel: "time (s)", windows: outages })));

  // analytic checks
  const analytic = designs.filter(d => d.simulation.analytic);
  if (analytic.length) {
    root.append(h("div", { class: "card" }, h("h2", {}, "Analytical check (λ·d and λ·d / (μ − λ))"),
      h("table", {}, h("thead", {}, h("tr", {}, ["Design", "Resource", "Expected backlog", "Simulated peak", "Expected clearance", "Simulated recovery"].map(x => h("th", { class: x === "Design" || x === "Resource" ? "" : "num" }, x)))),
        h("tbody", {}, analytic.map(d => {
          const a = d.simulation.analytic;
          return h("tr", {}, h("td", {}, d.label), h("td", {}, a.resource), h("td", { class: "num" }, fmtNum(a.expected_backlog)),
            h("td", { class: "num" }, fmtNum(a.simulated_backlog)),
            h("td", { class: "num" }, a.expected_clearance_s === null ? "never (μ ≤ λ)" : fmtNum(a.expected_clearance_s) + " s"),
            h("td", { class: "num" }, a.simulated_recovery_s === null ? "not recovered" : fmtNum(a.simulated_recovery_s) + " s"));
        }))),
      h("p", { class: "small muted" }, "Assumptions: " + analytic[0].simulation.analytic.assumptions)));
  }

  // pareto & ranking
  const pareto = h("div", { class: "card" }, h("h2", {}, "Pareto frontier"),
    h("ul", {}, designs.filter(d => frontier.has(d.id)).map(d => h("li", {}, badge("frontier"), " ", d.label, " ", h("code", { class: "muted" }, d.id)))),
    cmp.pareto.dominated.length ? h("details", {}, h("summary", {}, `${cmp.pareto.dominated.length} dominated design(s) (still inspectable)`),
      h("ul", {}, cmp.pareto.dominated.map(x => h("li", {}, h("code", {}, x.id), " is dominated by ", x.dominated_by.map(y => h("code", {}, y, " ")))))) : null,
    cmp.pareto.incomparable.length ? h("details", {}, h("summary", {}, `${cmp.pareto.incomparable.length} incomparable pair(s)`),
      h("ul", {}, cmp.pareto.incomparable.map(x => h("li", {}, `${x.a} vs ${x.b} on ${x.metric}: ${x.reason}`)))) : null);
  const ranking = h("div", { class: "card" }, h("h2", {}, "Priorities"));
  if (cmp.ranking) {
    ranking.append(h("p", { class: "small muted" }, "Disclosed weights: ", cmp.ranking.weights.map(([m, v]) => `${m} ${v.toFixed(2)}`).join(", "), ". ", cmp.ranking.normalization),
      h("table", {}, h("tbody", {}, cmp.ranking.scores.map(sc => h("tr", {}, h("td", {}, h("code", {}, sc.id)),
        h("td", { class: "num" }, sc.score === null ? "not scored: " + sc.excluded_reason : sc.score.toFixed(3)))))));
  } else ranking.append(h("p", { class: "muted small" }, "No weights given: the frontier is not ranked."));
  ranking.append(h("h3", {}, "Priority sensitivity"),
    h("table", {}, h("tbody", {}, cmp.priority_sensitivity.map(x => h("tr", {}, h("td", {}, x.emphasis), h("td", {}, x.winners.join(", ") + (x.winners.length > 1 ? " (tie)" : "")))))));
  if (cmp.workload_sensitivity.length) {
    ranking.append(h("h3", {}, "Workload sensitivity"),
      h("table", {}, h("tbody", {}, cmp.workload_sensitivity.map(v => h("tr", {}, h("td", {}, v.variant),
        h("td", {}, v.frontier.join(", ")), h("td", {}, v.frontier_changed ? badge("frontier changed", "warn") : badge("same frontier", "ok")))))));
  }
  root.append(h("div", { class: "grid2" }, pareto, ranking));
  if (cmp.skipped.length) {
    root.append(h("div", { class: "card" }, h("h2", {}, "Not simulated"),
      h("ul", {}, cmp.skipped.map(x => h("li", {}, h("code", {}, x.id), " — ", x.reason)))));
  }
  return root;
}

// ------------------------------------------------------------------ 4. Decision

function viewDecision() {
  const root = h("div", {});
  const nr = notReady(); if (nr) { root.append(nr); return root; }
  const run = state.run;
  const id = encodeURIComponent(run.id);
  const exports = h("div", { class: "row" },
    h("a", { class: "button", href: `/runs/${id}/export?format=md`, download: `${run.id}.adr.md` }, "Download ADR (Markdown)"),
    h("a", { class: "button", href: `/runs/${id}/export?format=json`, download: `${run.id}.bundle.json` }, "Download bundle (JSON)"),
    h("span", { class: "muted small" }, "The bundle re-imports into this engine version and must reproduce the results."));
  const preview = h("pre", { class: "adr" }, "Loading ADR…");
  const loadPreview = () => api("GET", `/runs/${id}/export?format=md`).then(t => { preview.textContent = t; }).catch(e => { preview.textContent = e.message; });

  if (run.status !== "completed") {
    root.append(h("div", { class: "banner warn" }, h("h2", {}, "This run is " + run.status),
      h("p", {}, "A decision can only be recorded on a completed run. Partial results can still be exported for the record.")));
  } else if (!run.choosable.length) {
    root.append(h("div", { class: "banner bad" }, h("h2", {}, "No verified design to choose"),
      h("p", {}, "Change the constraints (see the minimal relaxations in Candidates) and run again.")));
  } else {
    root.append(decisionForm(run, loadPreview));
  }
  if (run.decisions.length) {
    root.append(h("div", { class: "card" }, h("h2", {}, "Decision history"),
      h("p", { class: "muted small" }, "Decisions are appended, never overwritten; the latest one is current."),
      h("table", {}, h("tbody", {}, run.decisions.slice().reverse().map(d => h("tr", {},
        h("td", {}, "#" + d.seq), h("td", {}, fmtTime(d.recorded_at_unix_s)), h("td", {}, h("code", {}, d.chosen)),
        h("td", {}, d.decided_by || ""), h("td", {}, d.rationale)))))));
  }
  root.append(h("div", { class: "card" }, h("h2", {}, "Export"), exports,
    h("h3", {}, "ADR preview"), preview,
    h("h3", {}, "Limitations"), h("ul", {}, run.limitations.map(l => h("li", {}, l)))));
  loadPreview();
  return root;
}

function decisionForm(run, onSaved) {
  const last = run.decisions[run.decisions.length - 1];
  const form = { chosen: last ? last.chosen : "", rationale: "", rejected: {}, unresolved: last ? last.unresolved.join("\n") : "", decided_by: last ? last.decided_by || "" : "" };
  const card = h("div", { class: "card" });
  card.append(h("h2", {}, "Record a decision"),
    h("p", { class: "muted small" }, "Choose among the verified designs. Frontier designs are trade-offs; choosing a dominated design needs a stated reason."));
  const options = h("div", {});
  const draw = () => {
    options.replaceChildren(...run.choosable.map(o => {
      const selected = form.chosen === o.id;
      return h("div", { class: "option" + (selected ? " selected" : "") },
        h("label", { class: "check" },
          h("input", { type: "radio", name: "chosen", value: o.id, checked: selected, onchange: () => { form.chosen = o.id; draw(); } }),
          h("strong", {}, o.label), " ", h("code", { class: "muted" }, o.id), " ", o.frontier ? badge("frontier") : badge("dominated")),
        !selected && form.chosen ? h("input", { type: "text", placeholder: "Why not this one? (optional; defaults to the Pareto result)",
          value: form.rejected[o.id] || "", "aria-label": "reason for not choosing " + o.id,
          oninput: e => { form.rejected[o.id] = e.target.value; } }) : null);
    }));
  };
  draw();
  card.append(options,
    h("label", { class: "field" }, "Rationale (required)",
      h("textarea", { class: "prose", rows: 4, value: form.rationale, oninput: e => { form.rationale = e.target.value; } })),
    h("label", { class: "field" }, "Unresolved items (one per line)",
      h("textarea", { class: "prose", rows: 3, value: form.unresolved, oninput: e => { form.unresolved = e.target.value; } })),
    h("label", { class: "field" }, "Decided by (optional)",
      h("input", { type: "text", value: form.decided_by, oninput: e => { form.decided_by = e.target.value; } })),
    h("button", { type: "button", class: "primary", onclick: async () => {
      try {
        await api("POST", `/runs/${encodeURIComponent(run.id)}/decisions`, {
          chosen: form.chosen,
          rationale: form.rationale,
          rejected: Object.entries(form.rejected).filter(([k, v]) => v.trim() && k !== form.chosen).map(([id, rationale]) => ({ id, rationale })),
          unresolved: form.unresolved.split("\n").map(x => x.trim()).filter(Boolean),
          decided_by: form.decided_by.trim() || null,
        });
        flash("Decision recorded.", "ok");
        await loadRun(run.id);
        loadRuns();
        onSaved();
      } catch (e) { flash("Cannot record the decision:\n• " + (e.errors || [e.message]).join("\n• ")); }
    } }, "Record decision"));
  return card;
}

// ------------------------------------------------------------------ boot

async function importBundle(ev) {
  const file = ev.target.files[0];
  ev.target.value = "";
  if (!file) return;
  try {
    const text = await file.text();
    const r = await api("POST", "/runs/import", text);
    flash(`Bundle imported as ${r.id}; re-running to check reproduction…`, "ok");
    await loadRuns();
    go("candidates", r.id);
  } catch (e) { flash("Cannot import: " + e.message); }
}

async function boot() {
  try {
    state.meta = await api("GET", "/meta");
  } catch (e) { flash("Cannot reach the Keel server: " + e.message); return; }
  $("#engine-version").textContent = state.meta.engine_version;
  $("#new-run").addEventListener("click", () => { state.draft = state.run ? draftFromRun(state.run) : defaultDraft(); state.runId = null; state.run = null; location.hash = "#/problem"; render(); });
  $("#import-file").addEventListener("change", importBundle);
  window.addEventListener("hashchange", route);
  await loadRuns();
  route();
}
boot();
