// Models: every Basalt pack in the catalog against this server, fastest first, with resumable, hash-checked downloads.
// A row says what the model reads, its context and its size, the speed to expect, and one action: Get, Pause or
// Resume while it downloads, Use once it is here (a config entry to review and save), or Loaded.
import { esc, ic, size } from "../dom";
import { loadedModel, req, S, type Transfer } from "../store";
import { alias, inputs, pickFile, type CatalogModel, type ModelsAnswer, type RemoteFile, type Setup } from "./first";
import { act, page, shell, type View } from "./view";

const ctxWord = (n: number): string => (n >= 1048576 ? `${Math.round(n / 1048576)}M` : `${Math.round(n / 1024)}K`);

export function modelsView(): View {
  const el = page("scroll", `<div class="page"><h1>Models</h1><p class="sub"></p><div class="fld" style="margin-bottom:12px">${ic("search")}<input placeholder="Search models" spellcheck="false" aria-label="Search models"></div><div class="list"></div></div>`);
  let data: ModelsAnswer | null = null, setups: Setup[] = [], q = "", shownLoaded = loadedModel();
  const files = new Map<string, RemoteFile[]>();
  const seen = new Set<string>();
  const input = el.querySelector("input") as HTMLInputElement;

  async function load(): Promise<void> {
    [data, setups] = await Promise.all([req<ModelsAnswer>("GET", "/m/v1/models"), req<{ setups: Setup[] }>("GET", "/m/v1/recommend").then((r) => r.setups)]);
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
    else if (s?.speed_tps) spd = `up to <b>${Math.round(s.speed_tps)}</b> tok/s`;
    else spd = "No runs yet";
    const paused = pausedOf(m);
    const action = loaded ? `<span class="tag">Loaded</span>`
      : t ? `<button type="button" class="btn" data-pause="${esc(t.id)}">Pause</button>`
        : l ? `<button type="button" class="btn" data-use="${esc(m.id)}">Use</button>`
          : m.repo ? `<button type="button" class="btn" data-get="${esc(m.id)}">${paused ? "Resume" : "Get"}</button>` : `<span class="tag dim">Not published</span>`;
    return `<div class="mrow${loaded ? " cur" : ""}"><div><b>${esc(m.name)}</b><span>${esc(what)}</span></div><div class="spd">${spd}</div>${action}</div>`;
  }

  function draw(): void {
    if (!data) return;
    (el.querySelector(".sub") as HTMLElement).textContent = `What runs on ${S.machine?.name ?? "this server"}, fastest first.`;
    const speed = (m: CatalogModel) => (isLoaded(m) ? 1e9 : 0) + (locals(m).length ? 1e8 : 0) + (setupOf(m)?.fit === "no" ? -1e8 : 0) + (setupOf(m)?.speed_tps ?? 0);
    const shown = data.catalog.models.filter((m) => !q || `${m.name} ${m.id} ${m.input.join(" ")}`.toLowerCase().includes(q)).sort((a, b) => speed(b) - speed(a));
    (el.querySelector(".list") as HTMLElement).innerHTML = shown.map(row).join("") || `<p class="pnull">No model matches.</p>`;
  }

  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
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
    const use = t.closest<HTMLElement>("[data-use]");
    if (use) {
      const m = data?.catalog.models.find((x) => x.id === use.dataset.use);
      const l = m && locals(m)[0];
      if (m && l) shell.go("settings", { add: { model: l.path, alias: alias(m.id), ...(setupOf(m)?.entry ?? {}) } });
    }
  });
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
