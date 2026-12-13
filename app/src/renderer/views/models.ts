// Models: every Basalt pack in the catalog against this machine, with resumable, hash-checked downloads.
import { loadedModel } from "../convo";
import { esc, gb, hero, html, ICON, short, size } from "../dom";
import { req, S, type Transfer } from "../store";
import { alias, type CatalogModel, type ModelsAnswer, type RemoteFile, type Setup } from "./first";
import { act, page, shell, type View } from "./view";

type Filter = "downloaded" | "all";
const ctxWord = (n: number): string => (n >= 1048576 ? `${Math.round(n / 1048576)}M` : `${Math.round(n / 1024)}K`);

export function modelsView(): View {
  const el = page("models", `<div class="list"><div class="fld">${ICON.search}<input placeholder="Search packs" spellcheck="false"></div><div class="words" style="margin:16px 0 6px"></div><div class="rows"></div></div><div class="detail"></div>`);
  let data: ModelsAnswer | null = null, setups: Setup[] = [], filter: Filter = "all", sel = "", q = "";
  const files = new Map<string, RemoteFile[]>();
  const seen = new Set<string>();
  const input = el.querySelector("input") as HTMLInputElement;

  async function load(): Promise<void> {
    [data, setups] = await Promise.all([req<ModelsAnswer>("GET", "/m/v1/models"), req<{ setups: Setup[] }>("GET", "/m/v1/recommend").then((r) => r.setups)]);
    if (!sel) sel = (data.catalog.models.find((m) => locals(m).length) || data.catalog.models[0])?.id || "";
    draw();
    void fetchFiles();
  }
  async function fetchFiles(): Promise<void> {
    const m = cur();
    if (!m?.repo || files.has(m.id)) return;
    files.set(m.id, []);
    files.set(m.id, await req<RemoteFile[]>("GET", `/m/v1/models/files?repo=${encodeURIComponent(m.repo)}`).catch(() => []));
    draw();
  }

  const cur = (): CatalogModel | undefined => data?.catalog.models.find((m) => m.id === sel);
  const locals = (m: CatalogModel) => data?.local.filter((l) => l.model === m.id) || [];
  const transfers = (m: CatalogModel): Transfer[] => [...S.downloads.values()].filter((d) => (d as Transfer & { repo?: string }).repo === m.repo);
  // the engine names a loaded model by its config alias, which this page writes as alias(id)
  const isLoaded = (m: CatalogModel): boolean => locals(m).length > 0 && loadedModel().toLowerCase() === alias(m.id);
  const facts = (m: CatalogModel) => [m.type === "moe" ? "MoE" : m.type, ctxWord(m.maxContext), ...m.input].join(" · ");

  function status(m: CatalogModel): [string, string] {
    const t = transfers(m).find((x) => x.state === "running" || x.state === "verifying");
    if (t) return [`${t.state === "verifying" ? "checking" : "downloading"} ${Math.floor((t.done / t.total) * 100)}%`, "acc"];
    const l = locals(m);
    if (isLoaded(m)) return ["loaded", "fg2"];
    if (l.length) return ["downloaded", "fg2"];
    if (data?.paused.some((p) => files.get(m.id)?.some((f) => f.file === p.file))) return ["paused", "warn"];
    const s = setups.find((x) => x.model === m.id);
    return s ? [s.measured ? "fits · measured" : "fits · unmeasured", "warn"] : ["", ""];
  }

  function draw(): void {
    if (!data) return;
    const all = data.catalog.models;
    const shown = all.filter((m) => (filter === "all" || locals(m).length) && (!q || `${m.name} ${m.id} ${m.input.join(" ")}`.toLowerCase().includes(q)));
    const n = all.filter((m) => locals(m).length).length;
    html(el.querySelector(".words") as HTMLElement, `<a data-f="all" class="${filter === "all" ? "on" : ""}">All<em>${all.length}</em></a><span>·</span><a data-f="downloaded" class="${filter === "downloaded" ? "on" : ""}">Downloaded<em>${n}</em></a>`);
    html(el.querySelector(".rows") as HTMLElement, shown.map((m) => {
      const [st, cls] = status(m), l = locals(m)[0];
      return `<div class="mrow${m.id === sel ? " on" : ""}" data-m="${esc(m.id)}"><div><div class="nm">${esc(m.name)}</div><div class="fx">${esc(facts(m))}</div></div>`
        + `<div class="r"><div class="${cls}">${esc(st)}</div><div>${l ? esc(size(l.size)) : m.maxGpus === 1 ? "one card" : m.expertsInRam ? "experts in RAM" : ""}</div></div></div>`;
    }).join("") || `<div class="note" style="padding:20px 0">No pack matches.</div>`);
    drawDetail();
  }

  function drawDetail(): void {
    const d = el.querySelector(".detail") as HTMLElement, m = cur();
    if (!m || !data) { html(d, ""); return; }
    const l = locals(m), fs = files.get(m.id), s = setups.find((x) => x.model === m.id);
    const running = transfers(m).filter((t) => t.state === "running" || t.state === "verifying");
    const best = S.frame?.best || {};
    let h = `<div><h1>${esc(m.name)}</h1><div class="sub mono" style="margin-top:8px">${esc(m.repo || "")}${l[0] ? ` · ${esc(l[0].file)}` : ""}</div></div>`;
    if (isLoaded(m) && (best.decode?.tok_s || best.prefill?.tok_s)) {
      h += `<div style="display:grid;grid-template-columns:1fr 1fr;gap:30px"><div class="hero md"><div class="lbl">Decode</div><div class="v">${hero(short(best.decode?.tok_s || 0))}<small>tok/s</small></div><div class="sub">best since start · ${esc(S.machine?.name ?? "")}</div></div>`
        + `<div class="hero md"><div class="lbl">Prompt read</div><div class="v">${hero(short(best.prefill?.tok_s || 0))}<small>tok/s</small></div><div class="sub">best since start</div></div></div>`;
    }
    for (const t of running) {
      h += `<div><div style="display:flex;font:400 12px var(--mono);color:var(--fg-2);margin-bottom:8px"><span>${esc(gb(t.done / 1048576))} of ${esc(gb(t.total / 1048576))}</span><span style="margin-left:auto" class="dim">${t.rate ? `${Math.round(t.rate / 1e6)} MB/s · ${Math.round((t.total - t.done) / t.rate)} s left` : ""}</span></div><div class="bar4 e"><i style="width:${(t.done / t.total) * 100}%"></i></div></div>`;
    }
    if (s) {
      h += `<div><div class="lbl" style="margin-bottom:12px">Setup for ${esc(S.machine?.name ?? "")}<span>${esc(s.title)}${s.measured ? " · measured" : ""}</span></div>`
        + `<div class="cc"><div class="cch"><span>model entry</span></div><pre>${esc(JSON.stringify({ model: l[0]?.path || `models/${fs?.[0]?.file || m.id}`, alias: alias(m.id), ...s.entry }, null, 1).replace(/\n\s*/g, " "))}</pre></div></div>`;
    }
    h += `<div class="facts"><span class="k">Context</span><span>up to ${esc(m.maxContext.toLocaleString("en-US"))}</span><span class="k">Input</span><span>${esc(m.input.join(" · "))}</span>`
      + `<span class="k">Kind</span><span>${m.type === "moe" ? "mixture of experts" : "dense"}${m.expertsInRam ? "; experts in RAM when the context needs room" : ""}</span>`
      + `<span class="k">Cards</span><span>up to ${m.maxGpus ?? 1}</span>${m.guide ? `<span class="k">Guide</span><span>docs/models/${esc(m.guide)}</span>` : ""}</div>`;
    h += `<div><div class="lbl" style="margin-bottom:6px">Files</div><div class="files">`;
    for (const x of l) h += `<div><span>${esc(x.file)}</span><span class="dim">${esc(x.dir)}</span><span class="r">${esc(size(x.size))}</span>${x.writable ? `<button type="button" class="btn q" data-del="${esc(x.path)}">Delete</button>` : ""}<button type="button" class="btn" data-use="${esc(x.path)}">Add to config</button></div>`;
    if (fs === undefined || (fs.length === 0 && files.has(m.id) && !l.length)) h += `<div class="dim">${fs === undefined ? "" : "Asking Hugging Face for the pack's files..."}</div>`;
    for (const f of fs || []) {
      if (l.some((x) => x.file === f.file)) continue;
      const t = transfers(m).find((x) => x.file === f.file && (x.state === "running" || x.state === "verifying"));
      const paused = data.paused.find((p) => p.file === f.file);
      h += `<div><span>${esc(f.file)}</span><span class="r">${esc(size(f.size))}</span>`
        + (t ? `<button type="button" class="btn q" data-pause="${esc(t.id)}">Pause</button>` : `<button type="button" class="btn" data-dl="${esc(f.file)}">${paused ? `Resume at ${Math.floor((paused.done / f.size) * 100)}%` : "Download"}</button>`) + `</div>`;
    }
    h += `</div></div>`;
    html(d, h);
  }

  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const row = t.closest<HTMLElement>("[data-m]");
    if (row) { sel = row.dataset.m as string; draw(); void fetchFiles(); return; }
    const f = t.closest<HTMLElement>("[data-f]");
    if (f) { filter = f.dataset.f as Filter; draw(); return; }
    const dl = t.closest<HTMLElement>("[data-dl]");
    if (dl) { const m = cur(); if (m?.repo) void act(() => req("POST", "/m/v1/models/download", { repo: m.repo, file: dl.dataset.dl })); return; }
    const p = t.closest<HTMLElement>("[data-pause]");
    if (p) { void act(() => req("DELETE", `/m/v1/models/download/${encodeURIComponent(p.dataset.pause as string)}`)).then(load); return; }
    const del = t.closest<HTMLElement>("[data-del]");
    if (del) {
      if (del.dataset.armed) void act(() => req("DELETE", "/m/v1/models/file", { file: del.dataset.del })).then(load);
      else { del.dataset.armed = "1"; del.textContent = "Delete the file?"; }
      return;
    }
    const use = t.closest<HTMLElement>("[data-use]");
    if (use) { const m = cur(); if (m) shell.go("settings", { add: { model: use.dataset.use, alias: alias(m.id) } }); }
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
      if (why === "server") draw();
    },
    foot: () => {
      if (!data) return null;
      const w = data.dirs.find((x) => x.writable);
      const n = data.catalog.models.filter((m) => locals(m).length).length;
      const busy = [...S.downloads.values()].filter((x) => x.state === "running" || x.state === "verifying").length;
      return `<span>${esc(S.machine?.name ?? "")}</span><span>models in ${esc(data.dirs.map((x) => `${x.path}${x.writable ? "" : " (read-only)"}`).join(", "))}</span>${w ? `<span>downloads to <b>${esc(w.path)}</b></span>` : ""}<span class="r">${n} downloaded${busy ? ` · ${busy} downloading` : ""}</span>`;
    },
  };
}
