// Settings, for the current server: the models folder, the context length and the engine version first; then the
// engine's basalt_config.json (edited with a diff before every save, its checks, the earlier saves to roll back to),
// the conversation cache, the model files, the drives and cards, the servers this app knows, the devices that may
// reach this one, and the versions kept. Everything comes from the server's Manager, so it reads the same remotely.
import type { MachineInfo } from "../../shared/api";
import { ago, diffRows, errText, esc, gb, hs, html, ic, midCut, size, type Status } from "../dom";
import { addPack, aliases, applyEngine, applyEntry, engineSetting, entryValue, type Entry } from "../entry";
import { api, loadedModel, req, S } from "../store";
import type { Machine } from "./first";
import { act, page, shell, type View } from "./view";

interface Problem { at: string; message: string }
interface Check { valid: boolean; problems: Problem[]; diff: string }
interface Saved { id: string; time: number; size: number }
interface Settings { name: string; port: number; lan: boolean; engine_port: number; engine_keep: number; engine_wrapper: string[]; model_dirs: { path: string; writable: boolean }[] }
interface Drive { mount: string; total_mib: number; free_mib: number; holds: string[] }
interface ConvDir { path: string; bytes: number; files: number }
interface Gpu { index: number; name: string; vram_mib: number; used_mib: number; util_pct: number | null; temp_c: number | null }
interface Storage { drives: Drive[]; conversations: ConvDir[]; hardware: { gpus: Gpu[]; ram_mib: number; ram_free_mib: number; cpu: string; cores: number; cpu_pct: number } }
interface Pack { file: string; path: string; dir: string; size: number; writable: boolean }
interface Device { id: string; name: string; created: number; last_seen: number }

export const RAM_KEY = "conversation-cache-mib";
export const DISK_KEY = "conversation-cache-disk-mib";
const CTX_KEY = "max-context";

/** A MiB limit as words: 0 or unset is off. */
export function limitWords(v: unknown): string {
  const n = typeof v === "number" ? v : Number(v ?? 0);
  return !n ? "off" : `${n} MiB (${gb(n)})`;
}

/** What the engine's state frame says about the conversation cache, in one line each for RAM and disk. */
export function cacheUse(conv: Record<string, number | undefined> | undefined): { ram: string; disk: string } {
  if (!conv || conv.parked == null) return { ram: "", disk: "" };
  const ram = `${size(conv.bytes ?? 0)} in use, ${conv.parked} conversation${conv.parked === 1 ? "" : "s"} parked`
    + (conv.evictions ? `, ${conv.evictions} evicted` : "") + (conv.refused ? `, ${conv.refused} refused for want of RAM` : "");
  const disk = conv.disk_files != null ? `${size(conv.disk_bytes ?? 0)} for this model, ${conv.disk_files} conversation${conv.disk_files === 1 ? "" : "s"}` : "";
  return { ram, disk };
}

/** Conversation folders grouped by the cache folder that holds them: each model's `<cache>/<model>/conversations`
 * shows once as `<cache>`, with how many models it holds. */
export function folders(dirs: ConvDir[]): [string, number, string[]][] {
  const out = new Map<string, string[]>();
  for (const d of dirs) {
    const m = /^(.*)[\\/][^\\/]+[\\/]conversations$/.exec(d.path);
    const key = m ? m[1] : d.path;
    out.set(key, [...(out.get(key) ?? []), d.path]);
  }
  return [...out].map(([k, v]) => [k, v.length, v]);
}

const ctxWords = (n: number): string => (n >= 1024 ? `${Math.round(n / 1024)}K` : String(n));

export function settingsView(): View {
  const el = page("scroll", `<div class="page"><h1>Settings</h1><p class="sub"></p>`
    + `<div class="s-top"></div><div class="s-config"></div><div class="s-cache"></div><div class="s-files"></div><div class="s-hw"></div><div class="s-servers"></div><div class="s-devices"></div><div class="s-versions"></div></div>`);
  const box = (k: string) => el.querySelector(`.s-${k}`) as HTMLElement;
  let path = "", saved = "", draft = "", schema = false, check: Check | null = null, history: Saved[] = [];
  let mode: "edit" | "diff" = "edit", viewing: { id: string; diff: string } | null = null, busy = "";
  let settings: Settings | null = null, devices: Device[] = [], st: Storage | null = null, packs: Pack[] = [], machine: Machine | null = null, engineTag = "";
  // the row being changed in place ("dir", "ctx"), and the one action waiting for its check on the same row
  let changing = "", armed = "";
  let checkTimer = 0, hwTimer = 0;
  /** Edits asked for on the way here (a pack to add, Salty's entry), applied to the draft once the file is loaded. */
  const pending: ((text: string) => string)[] = [];

  /** A row's action that asks once: the first click arms it, the check on the same button does it. */
  const armedBtn = (key: string, label: string, ask: string, cls = "btn"): string => (armed === key
    ? `<button type="button" class="${cls}" data-yes="${esc(key)}">${esc(ask)}${ic("check")}</button>`
    : `<button type="button" class="${cls}" data-arm="${esc(key)}">${esc(label)}</button>`);

  async function loadConfig(): Promise<void> {
    const [c, h] = await Promise.all([
      req<{ path: string; text: string; schema: boolean; problems: Problem[]; valid: boolean }>("GET", "/m/v1/config"),
      req<Saved[]>("GET", "/m/v1/config/history"),
    ]);
    path = c.path; saved = c.text; schema = c.schema; history = h.slice().reverse();
    if (!draft || draft === saved) draft = saved;
    const asked = pending.length > 0;
    for (const f of pending.splice(0)) {
      try { draft = f(draft); } catch (e) { shell.toast(errText(e)); }
    }
    if (draft !== saved) mode = "diff";
    await runCheck();
    drawTop(); drawConfig(); drawCache(); drawFiles();
    if (asked) box("config").scrollIntoView({ block: "start" });
  }

  async function loadRest(): Promise<void> {
    const [s, d, sto, m, e, md] = await Promise.all([
      req<Settings>("GET", "/m/v1/settings"), req<Device[]>("GET", "/m/v1/devices").catch(() => []),
      req<Storage>("GET", "/m/v1/storage").catch(() => null), req<{ local: Pack[] }>("GET", "/m/v1/models").catch(() => ({ local: [] as Pack[] })),
      req<{ active: string | null }>("GET", "/m/v1/engine").catch(() => ({ active: null })), req<Machine>("GET", "/m/v1/machine").catch(() => null),
    ]);
    settings = s; devices = d; st = sto; packs = m.local.slice().sort((a, b) => b.size - a.size); engineTag = e.active ?? ""; machine = md;
    draw();
    clearTimeout(hwTimer);
    hwTimer = window.setTimeout(() => void refreshHw(), 2000);
  }

  /** The cards' figures stay live while Settings shows. */
  async function refreshHw(): Promise<void> {
    st = await req<Storage>("GET", "/m/v1/storage").catch(() => st);
    drawHw();
    hwTimer = window.setTimeout(() => void refreshHw(), 2000);
  }

  async function runCheck(): Promise<void> {
    check = await req<Check>("POST", "/m/v1/config/check", { text: draft }).catch((e: Error) => ({ valid: false, problems: [{ at: "", message: e.message }], diff: "" }));
  }

  /** The model entry the context length belongs to: the loaded model's, else the first. */
  function ctxAlias(): string {
    const all = aliases(saved), m = loadedModel().toLowerCase();
    return all.find((a) => a.toLowerCase() === m) ?? all[0] ?? "";
  }

  function drawTop(): void {
    (el.querySelector(".sub") as HTMLElement).textContent = `For ${S.machine?.name ?? "this server"}.`;
    const dirs = settings?.model_dirs || [];
    const home = dirs.find((d) => d.writable), picked = dirs.find((d) => !d.writable);
    const local = S.machine?.kind === "local";
    const dirRow = changing === "dir"
      ? `<div class="mrow"><div><b>Models folder</b><span>A folder on ${esc(S.machine?.name ?? "the server")} that already holds models</span></div><div class="fld wide"><input class="mono" data-dirpath placeholder="/path/on/the/server" spellcheck="false" aria-label="Folder path"></div><button type="button" class="btn" data-dirgo>Use</button></div>`
      : `<div class="mrow"><div><b>Models folder</b><span>${picked ? `Loads models from here too; downloads go to ${esc(home?.path ?? "the data folder")}` : `Where ${esc(S.machine?.name ?? "the server")} keeps its models`}</span></div><code title="${esc((picked ?? home)?.path ?? "")}">${esc(midCut((picked ?? home)?.path ?? "", 48))}</code><button type="button" class="btn" data-dir="${local ? "pick" : "type"}">Change</button></div>`;
    const alias = ctxAlias();
    const set = Number(entryValue(saved, alias, CTX_KEY) || 0), live = Number(S.frame?.engine?.max_context || 0);
    const ctx = set || live;
    const ctxRow = changing === "ctx"
      ? `<div class="mrow"><div><b>Context length</b><span>For ${esc(alias)}, in tokens; the change opens as a diff of the config</span></div><div class="fld"><input type="number" min="1024" step="1024" data-ctx value="${ctx || 131072}" aria-label="Context length in tokens"></div><button type="button" class="btn" data-ctxgo>Review</button></div>`
      : `<div class="mrow"><div><b>Context length</b><span>Longer uses more memory</span></div><div class="spd">${ctx ? `<b>${ctxWords(ctx)}</b> tokens` : "Set by the engine"}</div><button type="button" class="btn" data-change="ctx" ${alias ? "" : "disabled"}>Change</button></div>`;
    html(box("top"), `<div class="list">${dirRow}${ctxRow}`
      + `<div class="mrow"><div><b>Engine version</b><span>Updates install when nothing is running</span></div><div class="spd"><b>${esc(engineTag || "None")}</b></div><button type="button" class="btn" data-checkver>Check</button></div></div>`);
  }

  function drawConfig(): void {
    const changes = check?.diff ? check.diff.split("\n").filter((l) => /^[+-][^+-]/.test(l) || l === "+" || l === "-").length : 0;
    const dirty = draft !== saved;
    const running = S.server.state === "running";
    let body: string, acts: string;
    if (viewing) {
      body = `<div class="diff">${diffRows(viewing.diff) || "<div>Same as the running file</div>"}</div>`;
      acts = armedBtn(`rollback:${viewing.id}`, "Roll back to this save", "Roll back now?") + `<button type="button" class="btn bare" data-unview>Back to the editor</button>`;
    } else {
      body = mode === "diff" && dirty ? `<div class="diff">${diffRows(check?.diff || "")}</div>` : `<textarea spellcheck="false" aria-label="basalt_config.json">${esc(draft)}</textarea>`;
      acts = `<button type="button" class="btn primary" data-save ${!dirty || busy || !check?.valid ? "disabled" : ""}>${busy === "save" ? "Saving" : running ? "Save and reload" : "Save"}</button>`
        + `<button type="button" class="btn bare" data-discard ${dirty ? "" : "disabled"}>Discard</button>`
        + (dirty ? `<button type="button" class="btn bare" data-mode>${mode === "diff" ? "Edit" : "Show the diff"}</button>` : "")
        + `<button type="button" class="btn bare" data-ask>Ask Salty about this file</button>`;
    }
    html(box("config"), `<p class="h2 gap">Config file</p><div class="editor"><div class="head"><b>basalt_config.json</b><span title="${esc(path)}">${esc(midCut(path, 64))}${viewing ? ` · save ${esc(viewing.id)} against the running file` : dirty ? ` · ${changes} change${changes === 1 ? "" : "s"}` : ""}</span></div>${body}</div>`
      + `<div class="checks"></div><div class="pact">${acts}</div>`
      + `<p class="h2 gap">Earlier saves</p><div class="list">${history.length ? history.slice(0, 12).map((h) => `<div class="mrow two${viewing?.id === h.id ? " cur" : ""}"><div><b>Save ${esc(h.id)}</b><span>${esc(ago(h.time))} · ${esc(size(h.size))}</span></div><button type="button" class="btn" data-ver="${esc(h.id)}">View</button></div>`).join("") : `<p class="pnull">No earlier saves yet. The running file is kept here before every save.</p>`}</div>`);
    const ta = box("config").querySelector("textarea");
    if (ta) ta.addEventListener("input", () => {
      draft = ta.value;
      clearTimeout(checkTimer);
      checkTimer = window.setTimeout(() => void runCheck().then(drawChecks), 350);
      const save = box("config").querySelector<HTMLButtonElement>("[data-save]");
      if (save) save.disabled = draft === saved || !check?.valid;
      const dis = box("config").querySelector<HTMLButtonElement>("[data-discard]");
      if (dis) dis.disabled = draft === saved;
    });
    drawChecks();
  }

  function drawChecks(): void {
    const el2 = box("config").querySelector(".checks");
    if (!el2) return;
    const probs = check?.problems || [];
    const syntax = probs.filter((p) => !p.at || p.at === "/"), files = probs.filter((p) => /does not exist/.test(p.message)), rest = probs.filter((p) => !syntax.includes(p) && !files.includes(p));
    const card = (name: string, ok: Status, word: string, fx: string) => `<div class="check">${hs(ok, word)}<div><b>${esc(name)}</b><span>${esc(fx || word)}</span></div></div>`;
    el2.innerHTML = card("Syntax", syntax.length ? "offline" : "ready", syntax.length ? "Error" : "OK", syntax.map((p) => p.message).join("; "))
      + card("Schema", !schema ? "idle" : rest.length ? "offline" : "ready", !schema ? "Not shipped" : rest.length ? `${rest.length} problem${rest.length === 1 ? "" : "s"}` : "OK", schema ? rest.map((p) => `${p.at}: ${p.message}`).join("; ") : "This engine version ships no schema; Basalt checks the file when it starts")
      + card("Model files", files.length ? "offline" : "ready", files.length ? "Missing" : "OK", files.map((p) => p.message).join("; "));
    const save = box("config").querySelector<HTMLButtonElement>("[data-save]");
    if (save) save.disabled = draft === saved || !!busy || !check?.valid;
  }

  function drawCache(): void {
    const use = cacheUse(S.frame?.conversation);
    const running = S.server.state === "running";
    const onDisk = (st?.conversations || []).reduce((a, d) => ({ bytes: a.bytes + d.bytes, files: a.files + d.files }), { bytes: 0, files: 0 });
    const lim = (key: string, label: string, says: string) => {
      const s = engineSetting(saved, key);
      const own = s.own.map((o) => `${o.alias} sets ${limitWords(o.value)}, which wins for it`).join("; ");
      return `<div class="mrow two"><div><b>${label}</b><span>${esc(own || says)}</span></div><div class="fld"><input type="number" min="0" step="1024" data-lim="${key}" value="${esc(Number(s.value ?? 0))}" aria-label="${label} in MiB"><span class="tag dim">MiB</span></div></div>`;
    };
    const dirs = st?.conversations.length ? folders(st.conversations).map(([dir, n]) => `${midCut(dir, 50)}${n > 1 ? ` (one folder for each of ${n} models)` : ""}`).join("; ") : "";
    html(box("cache"), `<p class="h2 gap">Conversation cache</p><div class="list">`
      + lim(RAM_KEY, "RAM limit", "Recent conversations stay in RAM, so a chat you come back to is not read again; 0 turns it off")
      + lim(DISK_KEY, "Disk limit", "Kept on disk too, if you allow it; 0 turns it off")
      + `<div class="mrow two"><div><b>In use</b><span>${esc(running ? use.ram || "Nothing parked yet" : "Shows while the engine runs; it empties when the engine stops")}</span></div><span class="tag dim">${onDisk.files ? `${esc(size(onDisk.bytes))} on disk` : "Nothing on disk"}</span></div>`
      + (dirs ? `<div class="mrow two"><div><b>Folders</b><span title="${esc((st?.conversations || []).map((d) => d.path).join("\n"))}">${esc(dirs)}</span></div></div>` : "")
      + `</div><div class="pact"><button type="button" class="btn" data-review>Review the change</button>`
      + (onDisk.files || running ? armedBtn("clear", "Clear the conversation cache", `Clear ${size(onDisk.bytes)}${running ? " and restart" : ""}?`, "btn bare") : "") + `</div>`);
  }

  function drawFiles(): void {
    html(box("files"), `<p class="h2 gap">Model files</p><div class="list">` + (packs.length ? packs.map((p) => {
      const used = saved.includes(p.file);
      return `<div class="mrow two"><div><b title="${esc(p.path)}">${esc(p.file)}</b><span>${esc(size(p.size))} · ${esc(midCut(p.dir, 60))}${used ? " · in the config" : ""}</span></div>`
        + (p.writable ? armedBtn(`del:${p.file}`, "Delete", used ? "The config uses it. Delete?" : "Delete it?") : `<span class="tag dim">Read-only</span>`) + `</div>`;
    }).join("") : `<p class="pnull">No model files in the models folders.</p>`) + `</div>`);
  }

  function drawHw(): void {
    const hw = st?.hardware;
    const rows = (hw?.gpus || []).map((g) => `<div class="mrow two"><div><b>GPU ${g.index} · ${esc(g.name.replace(/^NVIDIA\s+(GeForce\s+)?/i, ""))}</b><span>${esc(gb(g.used_mib))} of ${esc(gb(g.vram_mib))} GB${g.util_pct != null ? ` · ${g.util_pct}% busy` : ""}${g.temp_c != null ? ` · ${g.temp_c} °C` : ""}</span></div></div>`);
    if (hw) {
      rows.push(`<div class="mrow two"><div><b>RAM</b><span>${esc(gb(hw.ram_mib - hw.ram_free_mib))} used of ${esc(gb(hw.ram_mib))} GB</span></div></div>`,
        `<div class="mrow two"><div><b>CPU</b><span>${esc(hw.cpu)} · ${hw.cores} threads · ${hw.cpu_pct}% busy</span></div></div>`);
    }
    for (const d of st?.drives || []) rows.push(`<div class="mrow two"><div><b class="mono">${esc(d.mount)}</b><span>${esc(gb(d.free_mib))} GB free of ${esc(gb(d.total_mib))}${d.holds.length ? ` · holds ${esc(d.holds.join(", "))}` : ""}</span></div></div>`);
    html(box("hw"), rows.length ? `<p class="h2 gap">Drives and hardware</p><div class="list">${rows.join("")}</div>` : "");
  }

  function drawServers(): void {
    const where = (m: MachineInfo) => (m.kind === "local" ? "This PC" : m.kind === "ssh" ? `Over SSH, ${m.sshTarget}` : `${m.host}:${m.port}`);
    const rows = S.machines.map((m) => `<div class="mrow${m.id === S.machine?.id ? " cur" : ""}"><div><b>${esc(m.name)}</b><span class="mono">${esc(where(m))} · key ${esc((m.fingerprint.match(/.{4}/g) || []).slice(0, 4).join(" "))}</span></div>`
      + (m.id === S.machine?.id ? `<span class="tag">Current</span>` : `<button type="button" class="btn" data-use="${esc(m.id)}">Switch</button>`)
      + armedBtn(`forget:${m.id}`, "Forget", "Forget it?", "btn bare") + `</div>`).join("");
    const s = settings, mc = machine;
    const facts: [string, string][] = [
      ["Manager", s ? `Port ${s.port}, ${s.lan ? "on this machine and the private network" : "on this machine only"}` : ""],
      ["Engine", s ? `127.0.0.1:${s.engine_port}, reached only through the Manager${s.engine_wrapper.length ? `, wrapped in ${s.engine_wrapper.join(" ")}` : ""}` : ""],
      ["CPU", mc ? `${mc.cpu} · ${mc.cores} threads` : ""],
      ["System", mc ? `${mc.os_name || mc.os} · ${mc.arch}` : ""],
      ["Driver", mc ? `${mc.driver || "Missing"} · CUDA ${mc.cuda || "missing"}` : ""],
    ];
    html(box("servers"), `<p class="h2 gap">Servers</p><div class="list">${rows}</div><div class="pact"><button type="button" class="btn" data-add>Add a server</button></div>`
      + `<p class="h2 gap">This server</p><table class="req"><tbody>${facts.filter(([, v]) => v).map(([k, v]) => `<tr><td>${esc(k)}</td><td title="${esc(v)}">${esc(v)}</td></tr>`).join("")}</tbody></table>`
      + (mc?.problems.length ? `<p class="err">${mc.problems.map(esc).join("<br>")}</p>` : ""));
  }

  function drawDevices(): void {
    html(box("devices"), `<p class="h2 gap">Paired devices</p><div class="list">` + (devices.length ? devices.map((d) => `<div class="mrow two"><div><b>${esc(d.name)}</b><span>Paired ${esc(ago(d.created))} · seen ${esc(ago(d.last_seen))}</span></div>${armedBtn(`revoke:${d.id}`, "Revoke", "Revoke it?")}</div>`).join("")
      : `<p class="pnull">No other device can reach ${esc(S.machine?.name ?? "this server")}.</p>`) + `</div><p class="pnull">A revoked device needs a new pairing code to come back.</p>`);
  }

  function drawVersions(): void {
    html(box("versions"), `<p class="h2 gap">Versions</p><div class="list">`
      + `<div class="mrow two"><div><b>App</b><span>Basalt for this computer</span></div><div class="spd"><b>0.1.0</b></div></div>`
      + `<div class="mrow"><div><b>Engine versions kept</b><span>Besides the current one, so switching back needs no download</span></div><div class="fld"><input type="number" min="0" max="50" data-keep value="${esc(settings?.engine_keep ?? 3)}" aria-label="Engine versions kept"></div><button type="button" class="btn" data-keep-save>Save</button></div></div>`);
  }

  function draw(): void { drawTop(); drawConfig(); drawCache(); drawFiles(); drawHw(); drawServers(); drawDevices(); drawVersions(); }

  async function save(): Promise<void> {
    busy = "save"; drawConfig();
    await act(async () => {
      await req("PUT", "/m/v1/config", { text: draft });
      if (S.server.state === "running") {
        await req("POST", "/m/v1/server/stop");
        await req("POST", "/m/v1/server/start");
        await shell.refreshServer();
      }
      saved = draft; mode = "edit";
    });
    busy = "";
    await act(loadConfig);
  }

  async function clearCache(): Promise<void> {
    const wasRunning = S.server.state === "running";
    try {
      if (wasRunning) await req("POST", "/m/v1/server/stop");
      const r = await req<{ freed_bytes: number }>("POST", "/m/v1/storage/clear");
      if (wasRunning) { await req("POST", "/m/v1/server/start"); await shell.refreshServer(); }
      shell.toast(`Cleared ${size(r.freed_bytes)} of conversation files${wasRunning ? "; the engine is starting again" : ""}.`, true);
    } catch (e) { shell.toast(errText(e)); }
    await loadRest();
  }

  async function setDir(p: string): Promise<void> {
    changing = "";
    await act(async () => { settings = await req<Settings>("PATCH", "/m/v1/settings", { model_dir: p.trim() }); shell.toast(`Models in ${p.trim()} now show in Models.`, true); });
    drawTop();
  }

  /** The armed action, once its check is clicked. */
  function confirmed(key: string): void {
    armed = "";
    const [what, id] = [key.split(":")[0], key.slice(key.indexOf(":") + 1)];
    if (what === "rollback") { void act(() => req("POST", "/m/v1/config/rollback", { id })).then(async () => { viewing = null; draft = ""; await act(loadConfig); }); return; }
    if (what === "clear") { void clearCache(); return; }
    if (what === "del") { void act(() => req("DELETE", "/m/v1/models/file", { file: id })).then(() => loadRest()); return; }
    if (what === "revoke") { void act(() => req("DELETE", `/m/v1/devices/${id}`)).then(() => loadRest()); return; }
    if (what === "forget") {
      void api.machines.remove(id).then(async () => { await shell.loadMachines(); if (S.machine) await shell.selectMachine(S.machine.id); else shell.go("machines"); }, (x) => shell.toast(errText(x)));
    }
  }

  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const arm = t.closest<HTMLElement>("[data-arm]");
    if (arm) { armed = arm.dataset.arm as string; draw(); return; }
    const yes = t.closest<HTMLElement>("[data-yes]");
    if (yes) { confirmed(yes.dataset.yes as string); draw(); return; }
    if (armed) { armed = ""; draw(); }
    const dir = t.closest<HTMLElement>("[data-dir]");
    if (dir) {
      if (dir.dataset.dir === "pick") void api.pickFolder().then((p) => { if (p) void setDir(p); });
      else { changing = "dir"; drawTop(); box("top").querySelector<HTMLInputElement>("[data-dirpath]")?.focus(); }
      return;
    }
    if (t.closest("[data-dirgo]")) { const v = box("top").querySelector<HTMLInputElement>("[data-dirpath]")?.value ?? ""; if (v.trim()) void setDir(v); else { changing = ""; drawTop(); } return; }
    if (t.closest("[data-change]")) { changing = "ctx"; drawTop(); box("top").querySelector<HTMLInputElement>("[data-ctx]")?.focus(); return; }
    if (t.closest("[data-ctxgo]")) {
      const n = Math.round(Number(box("top").querySelector<HTMLInputElement>("[data-ctx]")?.value));
      changing = ""; drawTop();
      if (n > 0) { pending.push((text) => applyEntry(text, { alias: ctxAlias(), [CTX_KEY]: n })); void act(loadConfig); }
      return;
    }
    if (t.closest("[data-checkver]")) { shell.go("engine", { versions: true }); return; }
    if (t.closest("[data-save]")) { void save(); return; }
    if (t.closest("[data-discard]")) { draft = saved; mode = "edit"; void runCheck().then(drawConfig); return; }
    if (t.closest("[data-mode]")) { mode = mode === "diff" ? "edit" : "diff"; void runCheck().then(drawConfig); return; }
    if (t.closest("[data-unview]")) { viewing = null; drawConfig(); return; }
    if (t.closest("[data-ask]")) { void shell.salty().send("Explain the keys in my basalt_config.json and whether they suit this machine."); return; }
    const v = t.closest<HTMLElement>("[data-ver]");
    if (v) { void act(() => req<{ id: string; diff: string }>("GET", `/m/v1/config/history/${v.dataset.ver}`)).then((r) => { if (r) { viewing = r; drawConfig(); box("config").scrollIntoView({ block: "start" }); } }); return; }
    if (t.closest("[data-review]")) {
      const keys: Record<string, number | null> = {};
      box("cache").querySelectorAll<HTMLInputElement>("[data-lim]").forEach((i) => { const n = Math.max(0, Math.round(Number(i.value))); keys[i.dataset.lim as string] = n || null; });
      pending.push((text) => applyEngine(text, keys));
      void act(loadConfig);
      return;
    }
    if (t.closest("[data-keep-save]")) {
      const n = Number(box("versions").querySelector<HTMLInputElement>("[data-keep]")?.value);
      void act(async () => { settings = await req<Settings>("PATCH", "/m/v1/settings", { engine_keep: Math.max(0, Math.round(n)) }); shell.toast(`Keeping ${settings.engine_keep} engine versions besides the current one.`, true); drawVersions(); });
      return;
    }
    const use = t.closest<HTMLElement>("[data-use]");
    if (use) { void shell.selectMachine(use.dataset.use as string).catch((x) => shell.toast(errText(x))); return; }
    if (t.closest("[data-add]")) shell.go("machines", "add");
  });
  el.addEventListener("keydown", (e) => {
    const t = e.target as HTMLElement;
    if (e.key === "Enter" && t.matches("[data-dirpath]")) (box("top").querySelector("[data-dirgo]") as HTMLElement).click();
    if (e.key === "Enter" && t.matches("[data-ctx]")) (box("top").querySelector("[data-ctxgo]") as HTMLElement).click();
    if (e.key === "Escape" && changing) { changing = ""; drawTop(); }
  });

  return {
    el,
    mount(arg) {
      const { add, entry } = (arg ?? {}) as { add?: { model: string; alias: string }; entry?: Entry };
      if (add) pending.push((t) => addPack(t, add));
      if (entry) pending.push((t) => applyEntry(t, entry));
      draw();
      void act(loadConfig);
      void act(loadRest);
    },
    unmount() { clearTimeout(hwTimer); clearTimeout(checkTimer); },
    update(why) {
      if (why === "config") void act(loadConfig);
      if (why === "server") { drawChecks(); drawCache(); drawTop(); }
    },
  };
}
