// Models: every Basalt pack in the catalog against this server, fastest first, with resumable, hash-checked downloads.
// A row says what the model reads, its context and its size, the speed to expect, and its actions as icons: Get, then
// Pause and Cancel while it downloads (Resume and Cancel once paused), Use once it is here (a config entry to review and
// save). The loaded model shows its live speed and has the benchmark. A model on the server also has its
// settings (its entry in basalt_config.json: context length, KV cache, cards), edited in the dialog beside the split of
// the draft. Every row shows what fits (fit.ts) in a few words beside the verdict's mark; a row opens a dialog with the
// full split (a bar per card, then system RAM) and every KV format's longest context. The list shows at once: the rows'
// plans run in the background (rowplans.ts), the rows on screen first, and each answer fills its own row. The settings
// open at once from what the page holds; their plans run ahead of the list's.
import { benchmark } from "../benchdialog";
import { confirmDialog, panelDialog } from "../dialog";
import { esc, hexLoad, ic, size } from "../dom";
import { alternatives, ctxWord, fixes, kvTable, mark, measuringCell, rowFit, runsMode, split, verdict, whyLine, type Draft, type FitAnswer, type Offered } from "../fit";
import { cardsValue, draftEntry, kindOf, KV_HINT, MODE_HINT, peerMost, pickerHtml, planHtml, quickHtml, refusalOf, switchHtml, type Choice, type PlanView } from "../modelsettings";
import { Latest, RowPlans } from "../rowplans";
import { hs } from "../dom";
import { addPack, aliases, applyEntry, entryFor } from "../entry";
import { pick, slugAlias } from "../picker";
import { kvChoices, modelRow } from "../kv";
import { loadedModel, req, S, type Hardware, type Transfer } from "../store";
import { alias, inputs, pickFile, type CatalogModel, type ModelsAnswer, type RemoteFile, type Setup } from "./first";
import { act, page, shell, type View } from "./view";

interface Speed { model: string; quant: string; tps: number; runs: number }

/** The rows' last answers by server and model, so the page opens again with them while they are asked again. */
const kept = new Map<string, FitAnswer>();


export function modelsView(): View {
  const el = page("scroll", `<div class="page"><h1>Models</h1><p class="sub"></p><div class="fld msearch" style="margin-bottom:12px">${ic("search")}<input placeholder="Search models" spellcheck="false" aria-label="Search models"><button type="button" class="icon" data-addfile aria-label="Add a model file" title="Add a model file">${ic("fplus")}</button></div><div class="list"></div></div>`);
  let data: ModelsAnswer | null = null, setups: Setup[] = [], speeds: Speed[] = [], q = "", shownLoaded = loadedModel();
  const files = new Map<string, RemoteFile[]>();
  const seen = new Set<string>();
  let entryAlias = new Map<string, string>();
  // the engine's plan of each model's recommended start (or of its entry in the config), as last answered
  const server = S.machine?.name ?? "";
  const fits = new Map<string, FitAnswer>([...kept].filter(([k]) => k.startsWith(`${server}\0`)).map(([k, a]) => [k.slice(server.length + 1), a]));
  let cfgText = "", hw: Hardware | null = S.hardware;
  // which models were here when the rows were last planned: a download or a delete plans the row again
  const here = new Map<string, boolean>();
  let engineRan = S.server.state === "running";
  const input = el.querySelector("input") as HTMLInputElement;
  const plannable = (m: CatalogModel) => !!m.repo || locals(m).length > 0;
  const rows = new RowPlans<FitAnswer>({
    order: () => order().filter(plannable).map((m) => m.id),
    visible: () => {
      const box = el.getBoundingClientRect(), on = new Set<string>();
      el.querySelectorAll<HTMLElement>(".mrow[data-model]").forEach((r) => { const b = r.getBoundingClientRect(); if (b.bottom > box.top && b.top < box.bottom) on.add(r.dataset.model as string); });
      return on;
    },
    // a model here is planned with its entry in the config, any other with the recommended setup
    plan: (id, signal) => {
      const m = data?.catalog.models.find((x) => x.id === id), l = m && locals(m)[0], entry = l && cfgText ? entryFor(cfgText, l.path) : null;
      return req<FitAnswer>("POST", "/m/v1/models/fit", { model: id, ...(entry ? { entry } : {}), background: true }, signal)
        .catch((e: Error) => { if (signal.aborted) throw e; return { error: e.message }; });
    },
    answer: (id, a) => { fits.set(id, a); kept.set(`${server}\0${id}`, a); patch(id); },
    // a model that does not fit goes to the end of the list once every row has its answer
    finished: () => { const ids = [...el.querySelectorAll<HTMLElement>(".mrow[data-model]")].map((r) => r.dataset.model); if (order().some((m, i) => m.id !== ids[i])) draw(); },
  });

  async function load(): Promise<void> {
    [data, setups, speeds] = await Promise.all([req<ModelsAnswer>("GET", "/m/v1/models"), req<{ setups: Setup[] }>("GET", "/m/v1/recommend").then((r) => r.setups),
      req<{ speeds: Speed[] }>("GET", "/m/v1/speeds").then((r) => r.speeds, () => [])]);
    // a pack added from a file is loaded by the alias its config entry gives it
    const extra = data.local.filter((l) => !l.model);
    const [cfg, h] = await Promise.all([req<{ text: string }>("GET", "/m/v1/config").catch(() => null), hw ? Promise.resolve(hw) : req<Hardware>("GET", "/m/v1/hardware").catch(() => null)]);
    cfgText = cfg?.text ?? "";
    hw = S.hardware ?? h;
    entryAlias = new Map(extra.map((l) => [l.path, (cfg && entryFor(cfg.text, l.path)?.alias) || ""]));
    for (const m of data.catalog.models) {
      const now = locals(m).length > 0;
      if (here.has(m.id) && here.get(m.id) !== now) rows.forget(m.id);
      here.set(m.id, now);
    }
    draw();
    void rows.run();
  }
  /** One row's fit and speed again, from its answer, in place: the rest of the list is left as it is. */
  function patch(id: string): void {
    const r = el.querySelector<HTMLElement>(`.mrow[data-model="${CSS.escape(id)}"]`), m = data?.catalog.models.find((x) => x.id === id);
    if (!r || !m) return;
    const cell = r.querySelector(".mfit");
    if (cell) cell.outerHTML = fitCell(m);
    (r.querySelector(".spd") as HTMLElement).innerHTML = speedCell(m);
    r.classList.toggle("plan", !!fits.get(id)?.memory);
  }
  async function filesOf(m: CatalogModel): Promise<RemoteFile[]> {
    if (!m.repo) return [];
    if (!files.get(m.id)?.length) files.set(m.id, await req<RemoteFile[]>("GET", `/m/v1/models/files?repo=${encodeURIComponent(m.repo)}`));
    return files.get(m.id) ?? [];
  }

  const locals = (m: CatalogModel) => data?.local.filter((l) => l.model === m.id) || [];
  const transfers = (m: CatalogModel): Transfer[] => [...S.downloads.values()].filter((d) => (d as Transfer & { repo?: string }).repo === m.repo);
  // the engine names a loaded model by its config alias, which this page writes as alias(id)
  const isLoaded = (m: CatalogModel): boolean => locals(m).length > 0 && loadedModel().toLowerCase() === alias(m.id);
  const setupOf = (m: CatalogModel): Setup | undefined => setups.find((x) => x.model === m.id);
  /** The community speed on this server's main card for the NVFP4 pack, the one Get downloads; none without such runs. */
  const speedOf = (m: CatalogModel): number | undefined => speeds.find((x) => x.model === m.id.toLowerCase() && /nvfp4/i.test(x.quant))?.tps;
  const pausedOf = (m: CatalogModel) => data?.paused.find((p) => p.file.toLowerCase().startsWith(m.id.toLowerCase()));

  const running = (m: CatalogModel) => transfers(m).find((x) => x.state === "running" || x.state === "verifying");
  /** "Paused at 12%" for a paused download of the model. */
  function pausedWord(m: CatalogModel): string {
    const p = pausedOf(m), s = setupOf(m);
    if (!p) return "";
    const total = s?.pack_gib ? s.pack_gib * 1024 ** 3 : 0;
    return total ? `Paused at ${Math.floor((p.done / total) * 100)}%` : `Paused, ${size(p.done)} here`;
  }
  /** The row's speed column: the download's progress, a paused download (unless the model is here too: then it is a
   * quiet word under the name), the live speed, or the community's. */
  function speedCell(m: CatalogModel): string {
    const t = running(m), best = isLoaded(m) ? S.frame?.best?.decode?.tok_s : null;
    if (t) return `${t.state === "verifying" ? `${hexLoad(13)} Checking` : `${Math.floor((t.done / t.total) * 100)}%`}${t.rate && t.state === "running" ? ` · ${Math.round(t.rate / 1e6)} MB/s` : ""}`;
    if (pausedOf(m) && !locals(m).length) return pausedWord(m);
    const paused = pausedOf(m) ? `<span class="spd-note">${esc(pausedWord(m))}</span>` : "";
    if (fits.get(m.id)?.memory?.verdict === "no") return paused;
    if (best) return `<b>${Math.round(best)}</b> tok/s${paused}`;
    if (speedOf(m)) return `up to <b>${speedOf(m)}</b> tok/s${paused}`;
    return paused;
  }
  function row(m: CatalogModel): string {
    const l = locals(m)[0], s = setupOf(m), loaded = isLoaded(m), t = running(m);
    const paused = t ? undefined : pausedOf(m);
    const where = l ? `on ${S.machine?.name ?? "this server"}` : s?.pack_gib ? size(s.pack_gib * 1024 ** 3) : "";
    const what = [inputs(m.input), `${ctxWord(m.maxContext)} context`, where].filter(Boolean).join(" · ");
    const btn = (attr: string, icon: Parameters<typeof ic>[0], label: string) => `<button type="button" class="icon" ${attr} aria-label="${esc(label)}" title="${esc(label)}">${ic(icon)}</button>`;
    const gear = l ? btn(`data-msettings="${esc(m.id)}"`, "gear", `Settings for ${m.name}`) : "";
    // a paused download can always be cancelled, also when the model is here from another folder
    const drop = paused ? btn(`data-cancel="${esc(paused.file)}"${l ? " data-here" : ""}`, "x", "Cancel the download") : "";
    const action = loaded ? `${btn(`data-bench="${esc(m.id)}"`, "bench", `Benchmark ${m.name}`)}${gear}${drop}`
      : t ? `${t.state === "running" ? btn(`data-pause="${esc(t.id)}"`, "pause", "Pause") : ""}${btn(`data-cancel="${esc(t.file)}" data-cancel-id="${esc(t.id)}"`, "x", "Cancel the download")}`
        : l ? `${btn(`data-use="${esc(m.id)}"`, "use", "Use this model")}${gear}${drop}`
          : paused ? `${btn(`data-get="${esc(m.id)}"`, "play", "Resume")}${drop}`
            : m.repo ? btn(`data-get="${esc(m.id)}"`, "down", `Get ${m.name}`) : `<span class="tag dim">Not published</span>`;
    const can = !!fits.get(m.id)?.memory;
    return `<div class="mrow fit${loaded ? " cur" : ""}${can ? " plan" : ""}" data-model="${esc(m.id)}"><div><b>${esc(m.name)}</b><span>${esc(what)}</span></div>${fitCell(m)}<div class="spd">${speedCell(m)}</div><span class="macts">${action}</span></div>`;
  }
  /** The row's fit: the verdict's mark and a few words ("Fits · 1M context"); with a plan it is the button that opens
   * the full split. */
  function fitCell(m: CatalogModel): string {
    const a = fits.get(m.id);
    if (!a && !plannable(m)) return `<div class="mfit"></div>`;
    if (!a) return measuringCell();
    const f = rowFit(a), inner = `${hs(f.st, f.title)}<span>${esc(f.text)}</span>`;
    return a?.memory ? `<button type="button" class="mfit" data-fit="${esc(m.id)}" title="${esc(f.title)}" aria-label="What fits: ${esc(f.text)}">${inner}</button>` : `<div class="mfit" title="${esc(f.title)}">${inner}</div>`;
  }
  /** The fit dialog: the verdict, the full split of the start the row plans, and every KV format's longest context. */
  function fitDialog(m: CatalogModel): void {
    const a = fits.get(m.id), mm = a?.memory;
    if (!a || !mm) return;
    const v = verdict(a), e = a.entry ?? {};
    const l = locals(m)[0], own = !!l && !!cfgText && !!entryFor(cfgText, l.path);
    const how = [own ? "its entry in the config" : a.setup ? "the recommended setup" : (mm.largest_context[mm.kv]?.fits ?? 0) === mm.context ? "the longest context that keeps the model on the cards" : "the longest context that starts", e.kv ? `${e.kv} KV` : "", own || a.setup ? `${ctxWord(mm.context)} context` : `${ctxWord(mm.context)} with ${mm.kv} KV`, a.from === "stub" ? "planned from the pack's header before it is downloaded" : ""].filter(Boolean).join(", ");
    void panelDialog({
      label: `What fits: ${m.name}`, cls: "dlg fit-dlg", key: "fit",
      build(card, done) {
        card.innerHTML = `<div class="dlg-h"><b>${esc(m.name)}</b><button type="button" class="icon x" data-x aria-label="Close">${ic("x")}</button></div>`
          + `<div class="fit-verdict">${mark(a)}<span>${esc(v.word)}</span></div>${mm.verdict === "no" ? `<p class="fit-note" title="${esc(mm.why)}">${esc(whyLine(a))}</p>` : ""}`
          + `${split(a)}${kvTable(mm)}<p class="fit-note">The engine's own plan of this start (${esc(how)}): the placement it does at load, with nothing allocated.</p>`;
        card.querySelector("[data-x]")?.addEventListener("click", () => done(null));
      },
    });
  }

  /** The catalog as the rows show it: the loaded model, then the ones here, then by speed; what does not fit last. */
  function order(): CatalogModel[] {
    if (!data) return [];
    const speed = (m: CatalogModel) => (isLoaded(m) ? 1e9 : 0) + (locals(m).length ? 1e8 : 0) + (fits.get(m.id)?.memory?.verdict === "no" ? -1e8 : 0) + (speedOf(m) ?? 0);
    return data.catalog.models.filter((m) => !q || `${m.name} ${m.id} ${m.input.join(" ")}`.toLowerCase().includes(q)).sort((a, b) => speed(b) - speed(a));
  }

  function draw(): void {
    if (!data) return;
    (el.querySelector(".sub") as HTMLElement).textContent = `What runs on ${S.machine?.name ?? "this server"}, fastest first.`;
    const shown = order();
    // packs added from a file that no catalog model claims, by the name in their header
    const added = data.local.filter((l) => !l.model && l.name && (!q || `${l.name} ${l.file}`.toLowerCase().includes(q))).map((l) => {
      const on = !!loadedModel() && entryAlias.get(l.path)?.toLowerCase() === loadedModel().toLowerCase();
      return `<div class="mrow${on ? " cur" : ""}" data-pack="${esc(l.path)}"><div><b>${esc(l.name)}</b><span>${esc([l.file, size(l.size)].join(" · "))}</span></div><div class="spd"></div><span class="macts">${on ? `<button type="button" class="icon" data-bench aria-label="Benchmark ${esc(l.name)}" title="Benchmark ${esc(l.name)}">${ic("bench")}</button>` : ""}</span></div>`;
    });
    (el.querySelector(".list") as HTMLElement).innerHTML = shown.map(row).join("") + added.join("") || `<p class="pnull">No model matches.</p>`;
  }

  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    if (t.closest("[data-addfile]")) { void addFile(); return; }
    const get = t.closest<HTMLButtonElement>("[data-get]");
    if (get) {
      const m = data?.catalog.models.find((x) => x.id === get.dataset.get);
      if (!m?.repo) return;
      get.disabled = true;
      void act(async () => {
        const f = pickFile(await filesOf(m), m.id);
        if (!f) throw new Error(`${m.name} has no pack to download yet`);
        await req("POST", "/m/v1/models/download", { repo: m.repo, file: f.file });
      }).finally(load);
      return;
    }
    const cancel = t.closest<HTMLElement>("[data-cancel]");
    if (cancel) {
      const file = cancel.dataset.cancel as string, id = cancel.dataset.cancelId;
      const text = cancel.hasAttribute("data-here") ? `What is downloaded of ${file} is deleted. The model already here stays.` : `What is downloaded of ${file} is deleted. Get starts it over.`;
      void confirmDialog({ title: "Cancel the download?", text, yes: "Cancel the download", no: "Keep it", danger: true }).then((yes) => {
        if (!yes) return;
        void act(async () => {
          if (id) await req("DELETE", `/m/v1/models/download/${encodeURIComponent(id)}`).catch(() => undefined);
          await req("DELETE", "/m/v1/models/partial", { file });
        }).then(load);
      });
      return;
    }
    const bench = t.closest<HTMLElement>("[data-bench]");
    if (bench) { void benchmark(); return; }
    const p = t.closest<HTMLElement>("[data-pause]");
    if (p) { void act(() => req("DELETE", `/m/v1/models/download/${encodeURIComponent(p.dataset.pause as string)}`)).then(load); return; }
    const ms = t.closest<HTMLElement>("[data-msettings]");
    if (ms) { const m = data?.catalog.models.find((x) => x.id === ms.dataset.msettings); if (m) modelSettings(m); return; }
    // the fit control, or the row itself outside its buttons, opens the fit dialog
    const rowEl = t.closest<HTMLElement>(".mrow[data-model]");
    if (rowEl && (t.closest("[data-fit]") || !t.closest("button"))) {
      const m = data?.catalog.models.find((x) => x.id === rowEl.dataset.model);
      if (m && fits.get(m.id)?.memory) { fitDialog(m); return; }
    }
    const use = t.closest<HTMLElement>("[data-use]");
    if (use) {
      const m = data?.catalog.models.find((x) => x.id === use.dataset.use);
      const l = m && locals(m)[0];
      if (m && l) shell.go("settings", { add: { model: l.path, alias: alias(m.id), ...(setupOf(m)?.entry ?? {}) } });
    }
  });
  /** A pack picked on the server becomes a config entry, named after its model; one already in the config is shown. */
  async function addFile(): Promise<void> {
    const p = await pick({ mode: "file", side: "server", title: "Add a model file", yes: "Add model", accept: [".basalt"] });
    if (!p) return;
    const cfg = await act(() => req<{ text: string }>("GET", "/m/v1/config"));
    if (!cfg) return;
    if (!entryFor(cfg.text, p.path)) {
      // a pack the catalog knows takes the alias this page knows it by; any other is named after its model
      const known = data?.catalog.models.filter((m) => p.name.toLowerCase().startsWith(m.id.toLowerCase())).sort((a, b) => b.id.length - a.id.length)[0];
      const taken = aliases(cfg.text);
      const name = known && !taken.includes(alias(known.id)) ? alias(known.id) : slugAlias(p.model || p.name.replace(/\.basalt$/i, ""), taken);
      const ok = await act(async () => { await req("PUT", "/m/v1/config", { text: addPack(cfg.text, { model: p.path, alias: name }) }); return true; });
      if (!ok) return;
      shell.toast(`Added ${p.model || p.name} as ${name}.`, true);
      await act(load);
    }
    const l = data?.local.find((x) => x.path === p.path);
    const target = l?.model ? el.querySelector(`[data-model="${CSS.escape(l.model)}"]`) : el.querySelector(`[data-pack="${CSS.escape(p.path)}"]`);
    target?.scrollIntoView({ block: "center", behavior: "smooth" });
  }
  /** A model's own settings, its entry in the config, beside the engine's plan of the draft (modelsettings.ts): the
   * plan changes as the values do, and a draft that does not fit offers the changes that make it fit. Saving restarts a
   * running engine to use them. The dialog opens at once from what the page holds (the config, the cards, the KV
   * formats); the plans fill it in as they come, the newest draft's only, ahead of the list's. */
  function modelSettings(m: CatalogModel): void {
    const l = locals(m)[0];
    if (!l) return;
    const e = entryFor(cfgText, l.path) ?? { alias: alias(m.id), model: l.path };
    const running = S.server.state === "running";
    const gpus = (S.hardware ?? hw)?.gpus ?? [];
    const asks = new Latest();
    const plan = (entry: Record<string, unknown>, signal?: AbortSignal) => req<FitAnswer>("POST", "/m/v1/models/fit", { model: m.id, entry }, signal)
      .catch((x: Error) => { if (signal?.aborted) throw x; return { error: x.message } as FitAnswer; });
    // what the page knows of the model: the list's plan of its entry, the engine's row while it runs
    const known = fits.get(m.id);
    const curKv = e.kv == null ? "" : String(e.kv);
    const row = modelRow(S.frame, e.alias);
    const kvOf = (planKv: FitAnswer["kv"]) => kvChoices(row?.kv ? row : planKv ? { kv: planKv } : row, curKv);
    let kv = kvOf(known?.kv), ple = !!known?.memory?.host.ple_mode || e["ple-io"] != null;
    const max = m.maxContext;
    const gpuNow = e.gpu == null ? "" : String(e.gpu);
    const v: Record<string, string> = {
      ctx: e["max-context"] == null ? "" : String(e["max-context"]), kv: curKv, gpu: gpuNow,
      pool: e["kv-pool"] === "full" ? "full" : "",
      mode: e["gpu-mode"] === "split" || e["gpu-mode"] === "peer" ? String(e["gpu-mode"]) : kindOf(known, m.type) === "dense" ? "split" : "peer", ple: e["ple-io"] == null ? "" : String(e["ple-io"]),
    };
    // the gpu-modes the engine refuses for this model, and why; peer's most cards once a plan names it
    const why: Record<string, string> = {};
    let peerMax = 0, open: string | null = null, view: PlanView = known?.update ? { kind: "update" } : { kind: "measuring" };
    // an unset gpu is the first card alone, as the engine reads it
    const picked = (gpu = v.gpu): string[] => (gpu === "all" ? gpus.map((g) => String(g.index)) : gpu ? gpu.split(",").filter(Boolean) : gpus.slice(0, 1).map((g) => String(g.index)));
    /** The entry the values make; with two cards or more, the gpu-mode picked. */
    const draft = (x: Record<string, string>): Record<string, unknown> => {
      const d = draftEntry({ ctx: x.ctx, kv: x.kv, gpu: x.gpu, mode: x.mode, ple: x.ple, pool: x.pool }, gpus.map((g) => String(g.index)), gpuNow);
      // off is the key absent (the engine's pool grows as used); a count the entry holds stays as it is
      if (x.pool !== "full") d["kv-pool"] = e["kv-pool"] === "full" ? null : e["kv-pool"] ?? null;
      return d;
    };
    let lastPlan: FitAnswer | undefined = known;
    const kind = () => kindOf(lastPlan, m.type);
    // the plan does not say whether a model has a KV pool: one whose cards back less KV at start than the whole context has one
    let poolSeen = !!v.pool || !!known?.memory?.cards.some((c) => c.kv.full > c.kv.bytes);
    const offered = (): Offered => ({ kv: kv.hidden ? [] : kv.options.map((o) => o.value), gpus: gpus.map((g) => ({ value: String(g.index), label: g.name.replace(/^NVIDIA (GeForce )?/, ""), total: g.vram_mib })), modes: ["peer", "split"].filter((k) => !modeWhy(k)) });
    const asDraft = (d: Record<string, unknown>, mm: FitAnswer["memory"]): Draft => ({ ctx: Number(d["max-context"] ?? mm?.context ?? 0), kv: String(d.kv ?? ""), gpu: String(d.gpu ?? ""), mode: String(d["gpu-mode"] ?? "") });
    const modeWhy = (k: string): string | undefined => why[k] ?? (k === "peer" && peerMax && picked().length > peerMax ? `Max ${peerMax} cards` : undefined);
    const problem = (): string => {
      if (!v.ctx) return "";
      const n = Number(v.ctx);
      if (!Number.isInteger(n) || n < 1024) return "The context length is a whole number of at least 1,024 tokens.";
      if (max && n > max) return `${m.name} reads at most ${max.toLocaleString("en-US")} tokens.`;
      return "";
    };
    const short = (name: string) => name.replace(/^NVIDIA (GeForce )?/, "");
    const gb = (mib: number) => `${Math.round(mib / 1024)} GB`;

    /** The settings' fields, as menus. */
    const fieldsHtml = (): string => {
      const kvOpts: Choice[] = kv.options.map((o) => ({ value: o.value, label: o.value ? o.label : "Default", hint: o.value ? (o.note ?? KV_HINT[o.value] ?? "") : (/\((.+)\)/.exec(o.label)?.[1] ?? "Engine default") }));
      const kvCur = kvOpts.find((o) => o.value === v.kv) ?? kvOpts[0];
      let out = kv.hidden ? "" : pickerHtml("kv", "KV cache", kvOpts, [v.kv], open === "kv", kvCur.label, kvCur.hint);
      if (poolSeen) out += switchHtml("pool", "Preallocate", v.pool === "full" ? "Full context held" : "Grows as used", v.pool === "full");
      if (gpus.length > 1) {
        const on = picked(), cardOpts: Choice[] = gpus.map((g) => ({ value: String(g.index), label: gpus.length > 2 ? `${g.index} · ${short(g.name).replace(/^RTX /, "")}` : short(g.name), hint: gb(g.vram_mib) }));
        const names = cardOpts.filter((c) => on.includes(c.value)).map((c) => c.label);
        const sum = gpus.filter((g) => on.includes(String(g.index))).reduce((n, g) => n + g.vram_mib, 0);
        out += pickerHtml("gpu", "Cards", cardOpts, on, open === "gpu", cardsValue(names, on, gpus.length), gb(sum));
        if (on.length > 1) {
          const modes: Choice[] = [{ value: "peer", label: "Peer", hint: MODE_HINT("peer", kind()), why: modeWhy("peer") }, { value: "split", label: "Split", hint: MODE_HINT("split", kind()), why: modeWhy("split") }];
          const cur = modes.find((x) => x.value === v.mode) ?? modes[0];
          out += pickerHtml("mode", "Card mode", modes, [v.mode], open === "mode", cur.label, cur.why ?? cur.hint);
        }
      }
      if (ple) {
        const opts: Choice[] = [{ value: "", label: "From the SSD", hint: "Default" }, { value: "ram", label: "In RAM", hint: "Faster reads" }];
        const cur = opts.find((x) => x.value === v.ple) ?? opts[0];
        out += pickerHtml("ple", "N-gram table", opts, [v.ple], open === "ple", cur.label, cur.hint);
      }
      return out;
    };
    const quick = [131072, 262144, 524288, 1048576].filter((n) => !max || n <= max);
    let card: HTMLElement | null = null, tried = new Map<string, FitAnswer>();
    const drawFields = () => {
      if (!card) return;
      (card.querySelector(".ms-pickers") as HTMLElement).innerHTML = fieldsHtml();
      (card.querySelector(".ms-quick") as HTMLElement).innerHTML = quickHtml(quick, Number(v.ctx));
      const p = problem(), err = card.querySelector(".ms-err") as HTMLElement;
      err.textContent = p;
      (card.querySelector("[data-save]") as HTMLButtonElement).disabled = !!p;
    };
    const drawPlan = () => {
      if (!card) return;
      const box = card.querySelector(".ms-planbox") as HTMLElement;
      if (view.kind === "plan") {
        const a = view.a, d = draft(v);
        view = { ...view, fixes: fixes(a, asDraft(d, a.memory), offered(), tried), why: a.memory?.verdict === "no" ? whyLine(a) : undefined };
      }
      box.innerHTML = planHtml(view);
      box.style.opacity = "1";
    };
    /** What the first plan says that the page did not know: the KV formats, the n-gram table, then which gpu-modes run. */
    let learned = false;
    const learn = (a: FitAnswer) => {
      if (learned) return;
      learned = true;
      if (!row?.kv && !known?.kv && a.kv) kv = kvOf(a.kv);
      if (a.memory?.host.ple_mode) ple = true;
      drawFields();
      if (gpus.length < 2) return;
      void (async () => {
        for (const k of ["peer", "split"]) {
          const p = await plan({ ...e, gpu: gpus.slice(0, 2).map((g) => g.index).join(","), "gpu-mode": k }).catch(() => null);
          if (p && !runsMode(p)) why[k] = refusalOf(p.error ?? "").line;
        }
        // peer on every card: the engine says how many cards it takes at most
        if (!why.peer && !peerMax && gpus.length > 2) {
          const p = await plan({ ...e, gpu: gpus.map((g) => g.index).join(","), "gpu-mode": "peer" }).catch(() => null);
          if (p) peerMax = peerMost(p);
        }
        // a mode the model does not run is not kept picked
        if (modeWhy(v.mode)) { const other = ["peer", "split"].find((k) => !modeWhy(k)); if (other) { v.mode = other; changed(); return; } }
        drawFields();
      })();
    };
    let first = true, timer: ReturnType<typeof setTimeout> | undefined, slow: ReturnType<typeof setTimeout> | undefined;
    /** The values changed: the fields again, then the plan of the newest draft. A plan that takes a moment shows the
     * measuring state; one that comes back at once replaces the last without it. */
    const changed = () => {
      if (modeWhy(v.mode)) { const other = ["peer", "split"].find((k) => !modeWhy(k)); if (other) v.mode = other; }
      drawFields();
      if (problem()) return;
      clearTimeout(timer);
      clearTimeout(slow);
      const box = card?.querySelector(".ms-planbox") as HTMLElement | null;
      if (box && view.kind === "plan") box.style.opacity = ".6";
      if (!first) slow = setTimeout(() => { if (view.kind !== "update") { view = { kind: "measuring" }; drawPlan(); } }, 600);
      timer = setTimeout(() => {
        const ask = asks.next(), x = { ...v };
        void (async () => {
          const a = await plan({ ...e, ...draft(x) }, ask.signal);
          if (peerMost(a)) peerMax = peerMost(a);
          const t = new Map<string, FitAnswer>();
          for (const f of alternatives(a, asDraft(draft(x), a.memory), offered())) t.set(f.label, await plan({ ...e, ...draft({ ...x, ...f.set }) }, ask.signal));
          return { a, t };
        })().then(({ a, t }) => {
          if (!ask.current()) return;
          clearTimeout(slow);
          tried = t;
          view = a.update ? { kind: "update" } : { kind: "plan", a, fixes: [] };
          lastPlan = a.memory ? a : lastPlan;
          if (a.memory?.cards.some((c) => c.kv.full > c.kv.bytes) && !poolSeen) { poolSeen = true; drawFields(); }
          drawPlan();
          learn(a);
          // a draft past peer's most cards runs split
          if (modeWhy(v.mode)) changed(); else if (peerMax) drawFields();
        }, () => undefined);
      }, first ? 0 : 250);
      first = false;
    };
    const engine = running ? `${hs("ready", "Running")}Running` : `${hs("idle", "Stopped")}Stopped`;
    void panelDialog<Record<string, string>>({
      label: `${m.name} settings`, cls: "dlg ms", key: "msettings",
      escape: () => { if (!open) return false; open = null; drawFields(); return true; },
      build(c, done) {
        card = c;
        c.innerHTML = `<div class="ms-head"><div><h2>${esc(m.name)}</h2><p><code>basalt_config.json</code></p></div><div class="ms-eng">${engine}</div></div>`
          + `<div class="ms-body"><div class="ms-form"><div class="ms-f"><label class="ms-lbl" for="ms-ctx">Context</label><div class="ms-inp"><input id="ms-ctx" name="ctx" type="number" value="${esc(v.ctx)}" placeholder="Default" spellcheck="false"><span>${max ? `Max ${ctxWord(max)}` : ""}</span></div><div class="ms-quick"></div></div><div class="ms-pickers"></div></div>`
          + `<div class="ms-planbox" aria-live="polite"></div></div>`
          + `<div class="ms-foot"><span class="ms-err"></span><button class="btn" type="button" data-cancel-settings>Cancel</button><button class="btn primary" type="button" data-save>${running ? "Save and restart" : "Save"}</button></div>`;
        drawFields();
        drawPlan();
        changed();
        const input = c.querySelector("#ms-ctx") as HTMLInputElement;
        input.addEventListener("input", () => { v.ctx = input.value.trim(); changed(); });
        c.addEventListener("click", (ev) => {
          const t = ev.target as HTMLElement;
          const opener = t.closest<HTMLElement>("[data-open]");
          if (opener) { open = open === opener.dataset.open ? null : (opener.dataset.open as string); drawFields(); return; }
          const item = t.closest<HTMLButtonElement>("[data-k]");
          if (item && !item.disabled) {
            const k = item.dataset.k as string, val = item.dataset.v as string;
            if (k === "gpu") {
              // cards toggle, at least one stays on, and the menu stays open
              const on = new Set(picked());
              if (on.has(val) && on.size > 1) on.delete(val); else on.add(val);
              const ids = gpus.map((g) => String(g.index)).filter((x) => on.has(x));
              const before = picked().length;
              v.gpu = ids.length === gpus.length ? "all" : ids.join(",");
              // a second card on a dense model is used for its memory: the layers divided; a mixture of experts overflows to it
              if (before === 1 && ids.length > 1 && kind()) v.mode = kind() === "dense" ? "split" : "peer";
            } else { v[k] = val; open = null; }
            changed();
            return;
          }
          const sw = t.closest<HTMLElement>("[data-sw]");
          if (sw) { v.pool = v.pool === "full" ? "" : "full"; changed(); return; }
          const q = t.closest<HTMLElement>("[data-ctx]");
          if (q) { v.ctx = q.dataset.ctx as string; input.value = v.ctx; changed(); return; }
          const fix = t.closest<HTMLElement>("[data-set]");
          if (fix) { Object.assign(v, JSON.parse(fix.dataset.set as string) as Record<string, string>); input.value = v.ctx; changed(); return; }
          if (t.closest("[data-update]")) { done(null); shell.go("engine"); return; }
          if (t.closest("[data-cancel-settings]")) { done(null); return; }
          if (t.closest("[data-save]")) { if (!problem()) done({ ...v }); return; }
          // a click anywhere else closes an open menu
          if (open && !t.closest(".ms-menu")) { open = null; drawFields(); }
        });
        input.focus();
      },
    }).then(async (got) => {
      asks.stop();
      clearTimeout(timer);
      clearTimeout(slow);
      if (!got) return;
      await act(async () => {
        const cfg = await req<{ text: string }>("GET", "/m/v1/config");
        const text = applyEntry(cfg.text, { alias: e.alias, model: l.path, ...draft(got) });
        await req("PUT", "/m/v1/config", { text });
        if (running) { await req("POST", "/m/v1/server/stop"); await req("POST", "/m/v1/server/start"); await shell.refreshServer(); }
        shell.toast(`Saved ${m.name}'s settings${running ? "; the engine is starting again" : ""}.`, true);
      });
      fits.delete(m.id);
      rows.forget(m.id);
      await load();
    });
  }

  input.addEventListener("input", () => { q = input.value.trim().toLowerCase(); draw(); });
  void act(load);

  return {
    el,
    unmount() { rows.stop(); },
    update(why) {
      if (why === "download") {
        const ended = [...S.downloads.values()].filter((x) => (x.state === "done" || x.state === "paused") && !seen.has(x.id));
        ended.forEach((x) => seen.add(x.id));
        if (ended.length) void load(); else draw();
      }
      // a frame comes several times a second; the rows change only when the loaded model does
      if (why === "server" || (why === "state" && loadedModel() !== shownLoaded)) { shownLoaded = loadedModel(); draw(); }
      // the engine started or stopped: the plans say again what its memory is (counted free, as a start frees it)
      if (why === "server" && (S.server.state === "running") !== engineRan) { engineRan = S.server.state === "running"; rows.done.clear(); void rows.run(); }
    },
  };
}
