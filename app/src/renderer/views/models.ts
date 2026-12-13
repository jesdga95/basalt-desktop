// Models: every Basalt pack in the catalog against this server, fastest first, with resumable, hash-checked downloads.
// A row says what the model reads, its context and its size, the speed to expect, and one action: Get, Pause or
// Resume while it downloads, Use once it is here (a config entry to review and save), or Loaded. A model on the server
// also has its settings (its entry in basalt_config.json: context length, KV cache, cards), edited in the dialog.
import { formDialog } from "../dialog";
import { esc, ic, size } from "../dom";
import { addPack, aliases, applyEntry, entryFor } from "../entry";
import { pick, slugAlias } from "../picker";
import { loadedModel, req, S, type Transfer } from "../store";
import { alias, inputs, pickFile, type CatalogModel, type ModelsAnswer, type RemoteFile, type Setup } from "./first";
import { act, page, shell, type View } from "./view";

interface Speed { model: string; quant: string; tps: number; runs: number }

const ctxWord = (n: number): string => (n >= 1048576 ? `${Math.round(n / 1048576)}M` : `${Math.round(n / 1024)}K`);

export function modelsView(): View {
  const el = page("scroll", `<div class="page"><h1>Models</h1><p class="sub"></p><div class="fld msearch" style="margin-bottom:12px">${ic("search")}<input placeholder="Search models" spellcheck="false" aria-label="Search models"><button type="button" class="icon" data-addfile aria-label="Add a model file" title="Add a model file">${ic("fplus")}</button></div><div class="list"></div></div>`);
  let data: ModelsAnswer | null = null, setups: Setup[] = [], speeds: Speed[] = [], q = "", shownLoaded = loadedModel();
  const files = new Map<string, RemoteFile[]>();
  const seen = new Set<string>();
  let entryAlias = new Map<string, string>();
  const input = el.querySelector("input") as HTMLInputElement;

  async function load(): Promise<void> {
    [data, setups, speeds] = await Promise.all([req<ModelsAnswer>("GET", "/m/v1/models"), req<{ setups: Setup[] }>("GET", "/m/v1/recommend").then((r) => r.setups),
      req<{ speeds: Speed[] }>("GET", "/m/v1/speeds").then((r) => r.speeds, () => [])]);
    // a pack added from a file is loaded by the alias its config entry gives it
    const extra = data.local.filter((l) => !l.model);
    const cfg = extra.length ? await req<{ text: string }>("GET", "/m/v1/config").catch(() => null) : null;
    entryAlias = new Map(extra.map((l) => [l.path, (cfg && entryFor(cfg.text, l.path)?.alias) || ""]));
    draw();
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
  /** The community speed on this server's main card: the NVFP4 pack's (the one Get downloads), else the best measured. */
  const speedOf = (m: CatalogModel): number | undefined => {
    const all = speeds.filter((x) => x.model === m.id.toLowerCase());
    return (all.find((x) => /nvfp4/i.test(x.quant)) ?? all.sort((a, b) => b.runs - a.runs)[0])?.tps;
  };
  const pausedOf = (m: CatalogModel) => data?.paused.find((p) => p.file.toLowerCase().startsWith(m.id.toLowerCase()));

  function row(m: CatalogModel): string {
    const l = locals(m)[0], s = setupOf(m), loaded = isLoaded(m);
    const t = transfers(m).find((x) => x.state === "running" || x.state === "verifying");
    const where = l ? `on ${S.machine?.name ?? "this server"}` : s?.pack_gib ? size(s.pack_gib * 1024 ** 3) : "";
    const what = [inputs(m.input), `${ctxWord(m.maxContext)} context`, where].filter(Boolean).join(" · ");
    const best = loaded ? S.frame?.best?.decode?.tok_s : null;
    let spd: string;
    if (t) spd = `${t.state === "verifying" ? "Checking" : `${Math.floor((t.done / t.total) * 100)}%`}${t.rate && t.state === "running" ? ` · ${Math.round(t.rate / 1e6)} MB/s` : ""}`;
    else if (s?.fit === "no") spd = "Does not fit";
    else if (best) spd = `<b>${Math.round(best)}</b> tok/s`;
    else if (speedOf(m)) spd = `up to <b>${speedOf(m)}</b> tok/s`;
    else spd = "";
    const paused = pausedOf(m);
    const gear = l ? `<button type="button" class="icon" data-msettings="${esc(m.id)}" aria-label="Settings for ${esc(m.name)}" title="Settings">${ic("gear")}</button>` : "";
    const action = loaded ? `<span class="tag">Loaded</span>${gear}`
      : t ? `<button type="button" class="btn" data-pause="${esc(t.id)}">Pause</button>`
        : l ? `<button type="button" class="btn" data-use="${esc(m.id)}">Use</button>${gear}`
          : m.repo ? `<button type="button" class="btn" data-get="${esc(m.id)}">${paused ? "Resume" : "Get"}</button>` : `<span class="tag dim">Not published</span>`;
    return `<div class="mrow${loaded ? " cur" : ""}" data-model="${esc(m.id)}"><div><b>${esc(m.name)}</b><span>${esc(what)}</span></div><div class="spd">${spd}</div><span class="macts">${action}</span></div>`;
  }

  function draw(): void {
    if (!data) return;
    (el.querySelector(".sub") as HTMLElement).textContent = `What runs on ${S.machine?.name ?? "this server"}, fastest first.`;
    const speed = (m: CatalogModel) => (isLoaded(m) ? 1e9 : 0) + (locals(m).length ? 1e8 : 0) + (setupOf(m)?.fit === "no" ? -1e8 : 0) + (speedOf(m) ?? 0);
    const shown = data.catalog.models.filter((m) => !q || `${m.name} ${m.id} ${m.input.join(" ")}`.toLowerCase().includes(q)).sort((a, b) => speed(b) - speed(a));
    // packs added from a file that no catalog model claims, by the name in their header
    const added = data.local.filter((l) => !l.model && l.name && (!q || `${l.name} ${l.file}`.toLowerCase().includes(q))).map((l) => {
      const on = !!loadedModel() && entryAlias.get(l.path)?.toLowerCase() === loadedModel().toLowerCase();
      return `<div class="mrow${on ? " cur" : ""}" data-pack="${esc(l.path)}"><div><b>${esc(l.name)}</b><span>${esc([l.file, size(l.size)].join(" · "))}</span></div><div class="spd"></div><span class="macts">${on ? `<span class="tag">Loaded</span>` : ""}</span></div>`;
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
    const p = t.closest<HTMLElement>("[data-pause]");
    if (p) { void act(() => req("DELETE", `/m/v1/models/download/${encodeURIComponent(p.dataset.pause as string)}`)).then(load); return; }
    const ms = t.closest<HTMLElement>("[data-msettings]");
    if (ms) { const m = data?.catalog.models.find((x) => x.id === ms.dataset.msettings); if (m) void modelSettings(m); return; }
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
  /** A model's own settings, its entry in the config, in the dialog; saving restarts a running engine to use them. */
  async function modelSettings(m: CatalogModel): Promise<void> {
    const l = locals(m)[0];
    if (!l) return;
    const cfg = await act(() => req<{ text: string }>("GET", "/m/v1/config"));
    if (!cfg) return;
    const e = entryFor(cfg.text, l.path) ?? { alias: alias(m.id), model: l.path };
    const running = S.server.state === "running";
    const v = await formDialog({
      title: `${m.name} settings`,
      text: `Its entry in basalt_config.json on ${S.machine?.name ?? "the server"}. Empty fields leave the engine's default.${running ? " The engine restarts to use them." : ""}`,
      fields: [
        { name: "ctx", label: "Context length, in tokens", type: "number", value: e["max-context"] == null ? "" : String(e["max-context"]), placeholder: String(m.maxContext) },
        { name: "kv", label: "KV cache type, such as int8 or nvfp4", value: e.kv == null ? "" : String(e.kv), placeholder: "Engine default", mono: true },
        { name: "gpu", label: "Cards, by number: 0, 0,1 or all", value: e.gpu == null ? "" : String(e.gpu), placeholder: "Engine default", mono: true },
      ],
      yes: running ? "Save and restart" : "Save",
      check: (x) => (x.ctx && !(Number(x.ctx) >= 1024) ? "The context length is at least 1024 tokens." : x.kv && !/^[a-z0-9_]+$/.test(x.kv) ? "A KV cache type is one word, such as int8." : x.gpu && !/^(all|\d+(,\d+)*)$/.test(x.gpu) ? "Cards are numbers, such as 0 or 0,1, or all." : ""),
    });
    if (!v) return;
    await act(async () => {
      const text = applyEntry(cfg.text, { alias: e.alias, model: l.path, "max-context": v.ctx ? Math.round(Number(v.ctx)) : null, kv: v.kv || null, gpu: v.gpu || null });
      await req("PUT", "/m/v1/config", { text });
      if (running) { await req("POST", "/m/v1/server/stop"); await req("POST", "/m/v1/server/start"); await shell.refreshServer(); }
      shell.toast(`Saved ${m.name}'s settings${running ? "; the engine is starting again" : ""}.`, true);
    });
  }

  input.addEventListener("input", () => { q = input.value.trim().toLowerCase(); draw(); });
  void act(load);

  return {
    el,
    update(why) {
      if (why === "download") {
        const ended = [...S.downloads.values()].filter((x) => (x.state === "done" || x.state === "paused") && !seen.has(x.id));
        ended.forEach((x) => seen.add(x.id));
        if (ended.length) void load(); else draw();
      }
      // a frame comes several times a second; the rows change only when the loaded model does
      if (why === "server" || (why === "state" && loadedModel() !== shownLoaded)) { shownLoaded = loadedModel(); draw(); }
    },
  };
}
