// Settings, for the current server: the models folder, the context length and the engine version first; then the
// engine's basalt_config.json (edited with a diff before every save, its checks, the earlier saves to roll back to),
// the conversation cache, the model files, the drives and cards, the servers this app knows, the devices that may
// reach this one, and the versions kept; a support section at the foot. Everything comes from the server's Manager, so it reads the same remotely.
import type { MachineInfo } from "../../shared/api";
import { ago, diffRows, errText, esc, gb, hs, html, ic, midCut, size } from "../dom";
import { checkJson, highlight, pointerLine, type SyntaxProblem } from "../jsoncode";
import { addPack, applyEngine, applyEntry, engineSetting, type Entry } from "../entry";
import { api, req, S } from "../store";
import type { Machine } from "./first";
import { confirmDialog, formDialog, type Ask } from "../dialog";
import { pick } from "../picker";
import { mask, maskedSnippet, portProblem, snippets, urls, type Share } from "../share";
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


/** A problem's message, short enough for the checks line. */
const short = (m: string): string => (m.length > 60 ? `${m.slice(0, 58)}…` : m);

/** The support section at the foot: where Basalt's development is paid for, and a way to help without money. */
const SUPPORT: [string, string, string, string][] = [
  ["GitHub Sponsors", "monthly or one-time", "https://github.com/sponsors/jesdga95", "M17.625 1.499c-2.32 0-4.354 1.203-5.625 3.03-1.271-1.827-3.305-3.03-5.625-3.03C3.129 1.499 0 4.253 0 8.249c0 4.275 3.068 7.847 5.828 10.227a33.14 33.14 0 0 0 5.616 3.876l.028.017.008.003-.001.003c.163.085.342.126.521.125.179.001.358-.041.521-.125l-.001-.003.008-.003.028-.017a33.14 33.14 0 0 0 5.616-3.876C20.932 16.096 24 12.524 24 8.249c0-3.996-3.129-6.75-6.375-6.75zm-.919 15.275a30.766 30.766 0 0 1-4.703 3.316l-.004-.002-.004.002a30.955 30.955 0 0 1-4.703-3.316c-2.677-2.307-5.047-5.298-5.047-8.523 0-2.754 2.121-4.5 4.125-4.5 2.06 0 3.914 1.479 4.544 3.684.143.495.596.797 1.086.796.49.001.943-.302 1.085-.796.63-2.205 2.484-3.684 4.544-3.684 2.004 0 4.125 1.746 4.125 4.5 0 3.225-2.37 6.216-5.048 8.523z"],
  ["Ko-fi", "monthly or one-time", "https://ko-fi.com/jesdga", "M11.351 2.715c-2.7 0-4.986.025-6.83.26C2.078 3.285 0 5.154 0 8.61c0 3.506.182 6.13 1.585 8.493 1.584 2.701 4.233 4.182 7.662 4.182h.83c4.209 0 6.494-2.234 7.637-4a9.5 9.5 0 0 0 1.091-2.338C21.792 14.688 24 12.22 24 9.208v-.415c0-3.247-2.13-5.507-5.792-5.87-1.558-.156-2.65-.208-6.857-.208m0 1.947c4.208 0 5.09.052 6.571.182 2.624.311 4.13 1.584 4.13 4v.39c0 2.156-1.792 3.844-3.87 3.844h-.935l-.156.649c-.208 1.013-.597 1.818-1.039 2.546-.909 1.428-2.545 3.064-5.922 3.064h-.805c-2.571 0-4.831-.883-6.078-3.195-1.09-2-1.298-4.155-1.298-7.506 0-2.181.857-3.402 3.012-3.714 1.533-.233 3.559-.26 6.39-.26m6.547 2.287c-.416 0-.65.234-.65.546v2.935c0 .311.234.545.65.545 1.324 0 2.051-.754 2.051-2s-.727-2.026-2.052-2.026m-10.39.182c-1.818 0-3.013 1.48-3.013 3.142 0 1.533.858 2.857 1.949 3.897.727.701 1.87 1.429 2.649 1.896a1.47 1.47 0 0 0 1.507 0c.78-.467 1.922-1.195 2.623-1.896 1.117-1.039 1.974-2.364 1.974-3.897 0-1.662-1.247-3.142-3.039-3.142-1.065 0-1.792.545-2.338 1.298-.493-.753-1.246-1.298-2.312-1.298"],
  ["PayPal", "one-time", "https://paypal.me/jesdga", "M7.016 19.198h-4.2a.562.562 0 0 1-.555-.65L5.093.584A.692.692 0 0 1 5.776 0h7.222c3.417 0 5.904 2.488 5.846 5.5-.006.25-.027.5-.066.747A6.794 6.794 0 0 1 12.071 12H8.743a.69.69 0 0 0-.682.583l-.325 2.056-.013.083-.692 4.39-.015.087zM19.79 6.142c-.01.087-.01.175-.023.261a7.76 7.76 0 0 1-7.695 6.598H9.007l-.283 1.795-.013.083-.692 4.39-.134.843-.014.088H6.86l-.497 3.15a.562.562 0 0 0 .555.65h3.612c.34 0 .63-.249.683-.585l.952-6.031a.692.692 0 0 1 .683-.584h2.126a6.793 6.793 0 0 0 6.707-5.752c.306-1.95-.466-3.744-1.89-4.906z"],
];
const supportHtml = (): string => `<p class="h2 gap">Support Basalt</p><div class="supportcard"><p>Basalt is free. Sponsorship pays for the tokens behind its development and for time on more hardware to test on.</p>`
  + `<div class="support-links">${SUPPORT.map(([n, note, href, d]) => `<a class="support-link" href="${href}" target="_blank" rel="noopener noreferrer"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="${d}"/></svg><b>${n}</b><span>${note}</span></a>`).join("")}</div>`
  + `<p class="support-alt">No money needed to help: a <a href="https://github.com/jesdga95/basalt/blob/main/docs/community.md" target="_blank" rel="noopener noreferrer">community benchmark run</a> from your hardware helps too.</p></div>`;

export function settingsView(): View {
  const el = page("scroll", `<div class="page"><h1>Settings</h1><p class="sub"></p>`
    + `<div class="s-top"></div><div class="s-config"></div><div class="s-cache"></div><div class="s-files"></div><div class="s-hw"></div><div class="s-servers"></div><div class="s-devices"></div><div class="s-api"></div><div class="s-versions"></div><div class="s-support"></div></div>`);
  const box = (k: string) => el.querySelector(`.s-${k}`) as HTMLElement;
  html(box("support"), supportHtml());
  let path = "", saved = "", draft = "", schema = false, check: Check | null = null, history: Saved[] = [];
  let syn: SyntaxProblem | null = null, checking = false, synTimer = 0;
  let viewing: { id: string; diff: string } | null = null, busy = "";
  let settings: Settings | null = null, devices: Device[] = [], st: Storage | null = null, packs: Pack[] = [], machine: Machine | null = null, engineTag = "";
  // the row being changed in place ("dir", "ctx"), and the one action waiting for its check on the same row
  /** What each confirming button asks in the dialog, by its key. */
  const asks = new Map<string, Ask>();
  let checkTimer = 0, hwTimer = 0;
  // the API section: what the Manager says, whether the key shows, the port's error, the disclosures, and the texts the copy buttons hold
  let share: Share | null = null, keyShown = false, portError = "", shareBusy = false, othersOpen = false, snipOpen = false;
  let copies: string[] = [];
  /** Edits asked for on the way here (a pack to add, Salty's entry), applied to the draft once the file is loaded. */
  const pending: ((text: string) => string)[] = [];

  /** A row's action that asks first, in the confirmation dialog. */
  const askBtn = (key: string, label: string, ask: Ask, cls = "btn"): string => {
    asks.set(key, ask);
    return `<button type="button" class="${cls}" data-confirm="${esc(key)}">${esc(label)}</button>`;
  };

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
    await runCheck();
    drawTop(); drawConfig(); drawCache(); drawFiles();
    if (asked) box("config").scrollIntoView({ block: "start" });
  }

  async function loadRest(): Promise<void> {
    const [s, d, sto, m, e, md, sh] = await Promise.all([
      req<Settings>("GET", "/m/v1/settings"), req<Device[]>("GET", "/m/v1/devices").catch(() => []),
      req<Storage>("GET", "/m/v1/storage").catch(() => null), req<{ local: Pack[] }>("GET", "/m/v1/models").catch(() => ({ local: [] as Pack[] })),
      req<{ active: string | null }>("GET", "/m/v1/engine").catch(() => ({ active: null })), req<Machine>("GET", "/m/v1/machine").catch(() => null),
      req<Share>("GET", "/m/v1/share").catch(() => null),
    ]);
    share = sh;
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

  function drawTop(): void {
    (el.querySelector(".sub") as HTMLElement).textContent = `For ${S.machine?.name ?? "this server"}.`;
    const dirs = settings?.model_dirs || [];
    const dir = dirs.find((d) => d.writable);
    const dirRow = `<div class="mrow"><div><b>Models folder</b><span>Where ${esc(S.machine?.name ?? "the server")} keeps and downloads its models</span></div><code title="${esc(dir?.path ?? "")}">${esc(midCut(dir?.path ?? "", 48))}</code><button type="button" class="btn" data-dir>Change</button></div>`;
    html(box("top"), `<div class="list">${dirRow}`
      + `<div class="mrow"><div><b>Engine version</b><span>Updates install when nothing is running</span></div><div class="spd"><b>${esc(engineTag || "None")}</b></div><button type="button" class="btn" data-checkver>Check</button></div></div>`);
  }

  /** Paint the editor from the draft: line numbers (the error's in red), the highlighted text under the textarea. */
  function paint(): void {
    const ed = box("config").querySelector(".code");
    if (!ed) return;
    const n = draft.split("\n").length;
    (ed.querySelector(".gut") as HTMLElement).innerHTML = Array.from({ length: n }, (_, i) => `<i${syn?.line === i + 1 ? ' class="synerr"' : ""}>${i + 1}</i>`).join("");
    (ed.querySelector("pre") as HTMLElement).innerHTML = highlight(draft, syn?.pos ?? -1);
  }

  /** Check the draft's syntax here, at once; the Manager's checks (model files, schema) after a longer pause. */
  function edited(): void {
    clearTimeout(synTimer); clearTimeout(checkTimer);
    synTimer = window.setTimeout(() => {
      syn = checkJson(draft).error;
      paint(); drawChecks();
      if (syn) return;
      checking = true; drawChecks();
      checkTimer = window.setTimeout(() => void runCheck().then(() => { checking = false; drawChecks(); }), 650);
    }, 150);
    const save = box("config").querySelector<HTMLButtonElement>("[data-save]");
    if (save) save.disabled = true;
  }

  function drawConfig(): void {
    const dirty = draft !== saved;
    const running = S.server.state === "running";
    const line = `<div class="cfgline"><b>basalt_config.json</b><code title="${esc(path)}">${esc(midCut(path, 72))}</code><button type="button" class="icon" data-copypath aria-label="Copy the path" title="Copy the path">${ic("copy")}</button>`
      + (viewing ? "" : `<button type="button" class="icon" data-askcfg aria-label="Ask Salty about this file" title="Ask Salty about this file">${ic("hex")}</button>`) + `</div>`;
    if (viewing) {
      html(box("config"), `<p class="h2 gap">Config file</p>${line}<div class="code"><div class="diff">${diffRows(viewing.diff) || "<div>Same as the running file</div>"}</div></div>`
        + `<div class="cfgbar"><span class="cfgnote">Save ${esc(viewing.id)} against the running file</span><button type="button" class="btn bare" data-unview>Back to the editor</button>`
        + askBtn(`rollback:${viewing.id}`, "Roll back to this save", { title: "Roll back the config?", text: "The running config goes back to this save, and the engine restarts on it if it runs.", yes: "Roll back" }, "btn primary") + `</div>` + historyHtml());
      return;
    }
    html(box("config"), `<p class="h2 gap">Config file</p>${line}`
      + `<div class="code"><div class="gut" aria-hidden="true"></div><div class="stack"><pre aria-hidden="true"></pre><textarea spellcheck="false" wrap="off" autocapitalize="off" aria-label="basalt_config.json">${esc(draft)}</textarea></div></div>`
      + `<div class="cfgbar"><div class="checks"></div>${dirty ? `<button type="button" class="btn bare" data-discard>Discard</button>` : ""}`
      + `<button type="button" class="btn primary" data-save disabled>${busy === "save" ? "Saving" : running ? "Save and restart" : "Save"}</button></div>` + historyHtml());
    const ta = box("config").querySelector("textarea") as HTMLTextAreaElement;
    ta.addEventListener("input", () => {
      const was = draft !== saved;
      draft = ta.value; paint(); edited();
      if (was !== (draft !== saved)) {
        const bar = box("config").querySelector(".cfgbar") as HTMLElement, dis = bar.querySelector("[data-discard]");
        if (draft !== saved && !dis) bar.querySelector("[data-save]")?.insertAdjacentHTML("beforebegin", `<button type="button" class="btn bare" data-discard>Discard</button>`);
        else if (draft === saved) dis?.remove();
      }
    });
    ta.addEventListener("keydown", (e) => {
      if (e.key !== "Tab" || e.shiftKey) return;
      e.preventDefault();
      ta.setRangeText("  ", ta.selectionStart, ta.selectionEnd, "end");
      ta.dispatchEvent(new Event("input"));
    });
    syn = checkJson(draft).error;
    paint(); drawChecks();
  }

  function historyHtml(): string {
    return `<p class="h2 gap">Earlier saves</p><div class="list">${history.length ? history.slice(0, 12).map((h) => `<div class="mrow two${viewing?.id === h.id ? " cur" : ""}"><div><b>Save ${esc(h.id)}</b><span>${esc(ago(h.time))} · ${esc(size(h.size))}</span></div><button type="button" class="btn" data-ver="${esc(h.id)}">View</button></div>`).join("") : `<p class="pnull">No earlier saves yet. The running file is kept here before every save.</p>`}</div>`;
  }

  /** One line of checks under the editor: syntax (here, live), model files and schema (the Manager's); a problem jumps to its line. */
  function drawChecks(): void {
    const el2 = box("config").querySelector(".checks");
    if (!el2) return;
    const probs = (check?.problems || []).filter((p) => p.at && p.at !== "/");
    const files = probs.filter((p) => /does not exist/.test(p.message)), rest = probs.filter((p) => !files.includes(p));
    const parsed = syn ? null : checkJson(draft);
    const lineOf = (p: Problem): number => (parsed ? pointerLine(draft, parsed.at, p.at) : 0);
    const item = (ok: boolean, okWord: string, bad: Problem | null, n: number) => {
      if (checking && !syn) return `<span class="chk">${hs("starting", "Checking")}${esc(okWord.replace(/ OK$/, ""))}</span>`;
      if (ok || !bad) return `<span class="chk">${hs("ready")}${esc(okWord)}</span>`;
      const ln = lineOf(bad);
      return `<button type="button" class="chk bad" data-line="${ln}" title="${esc(bad.message)}">${hs("offline", "Problem")}${esc(short(bad.message))}${n > 1 ? ` and ${n - 1} more` : ""}${ln ? `, line ${ln}` : ""}</button>`;
    };
    el2.innerHTML = (syn
      ? `<button type="button" class="chk bad" data-line="${syn.line}">${hs("offline", "Syntax error")}${esc(syn.message)}, line ${syn.line}</button>`
      : `<span class="chk">${hs("ready")}Syntax OK</span>`)
      + (syn ? "" : item(!files.length, "Model files OK", files[0] ?? null, files.length))
      + (syn || !schema ? "" : item(!rest.length, "Schema OK", rest[0] ?? null, rest.length));
    // a failing check can go to Salty, with the file as it stands in the editor
    const why = syn ? `${syn.message}, line ${syn.line}` : checking ? "" : files[0]?.message ?? (schema ? rest[0]?.message : "") ?? "";
    if (why) el2.insertAdjacentHTML("beforeend", `<button type="button" class="askq" data-askchk="${esc(why)}">Ask Salty</button>`);
    const save = box("config").querySelector<HTMLButtonElement>("[data-save]");
    if (save) save.disabled = draft === saved || !!busy || !!syn || checking || (check ? !check.valid : true);
  }

  /** Jump the editor to a line: the caret at its start, scrolled into view. */
  function goLine(n: number): void {
    const ta = box("config").querySelector("textarea"), ed = box("config").querySelector<HTMLElement>(".code");
    if (!ta || !ed || !n) return;
    const at = draft.split("\n").slice(0, n - 1).reduce((a, l) => a + l.length + 1, 0);
    ta.focus({ preventScroll: true });
    ta.setSelectionRange(at, at);
    const lh = parseFloat(getComputedStyle(ta).lineHeight) || 20;
    ed.scrollTop = Math.max(0, (n - 4) * lh);
  }

  function drawCache(): void {
    const use = cacheUse(S.frame?.conversation);
    const running = S.server.state === "running";
    const onDisk = (st?.conversations || []).reduce((a, d) => ({ bytes: a.bytes + d.bytes, files: a.files + d.files }), { bytes: 0, files: 0 });
    const lim = (key: string, label: string, says: string) => {
      const s = engineSetting(saved, key);
      const own = s.own.map((o) => `${o.alias} sets ${limitWords(o.value)}, which wins for it`).join("; ");
      const v = Number(s.value ?? 0);
      return `<div class="mrow"><div><b>${label}</b><span>${esc(own || says)}</span></div><div class="spd">${v ? `<b>${esc(v.toLocaleString("en-US"))}</b> MiB` : "Off"}</div><button type="button" class="btn" data-lim="${key}" data-limv="${v}" data-limn="${esc(label)}">Change</button></div>`;
    };
    const dirs = st?.conversations.length ? folders(st.conversations).map(([dir, n]) => `${midCut(dir, 50)}${n > 1 ? ` (one folder for each of ${n} models)` : ""}`).join("; ") : "";
    html(box("cache"), `<p class="h2 gap">Conversation cache</p><div class="list">`
      + lim(RAM_KEY, "RAM limit", "Recent conversations stay in RAM, so a chat you come back to is not read again; 0 turns it off")
      + lim(DISK_KEY, "Disk limit", "Kept on disk too, if you allow it; 0 turns it off")
      + `<div class="mrow two"><div><b>In use</b><span>${esc(running ? use.ram || "Nothing parked yet" : "Shows while the engine runs; it empties when the engine stops")}</span></div><span class="tag dim">${onDisk.files ? `${esc(size(onDisk.bytes))} on disk` : "Nothing on disk"}</span></div>`
      + (dirs ? `<div class="mrow two"><div><b>Folders</b><span title="${esc((st?.conversations || []).map((d) => d.path).join("\n"))}">${esc(dirs)}</span></div></div>` : "")
      + `</div>` + (onDisk.files || running ? `<div class="pact">` + askBtn("clear", "Clear the conversation cache", { title: "Clear the conversation cache?", text: `This removes ${size(onDisk.bytes)} of saved conversations${running ? " and restarts the engine" : ""}. Chats are kept; their next answer starts cold.`, yes: "Clear", danger: true }, "btn bare") + `</div>` : ""));
  }

  function drawFiles(): void {
    html(box("files"), `<p class="h2 gap">Model files</p><div class="list">` + (packs.length ? packs.map((p) => {
      const used = saved.includes(p.file);
      return `<div class="mrow two"><div><b title="${esc(p.path)}">${esc(p.file)}</b><span>${esc(size(p.size))} · ${esc(midCut(p.dir, 60))}${used ? " · in the config" : ""}</span></div>`
        + (p.writable ? askBtn(`del:${p.file}`, "Delete", { title: `Delete ${p.file}?`, text: `${size(p.size)} goes from ${p.dir}.${used ? " The config uses it, so that entry will not load." : ""}`, yes: "Delete", danger: true }) : `<span class="tag dim">Read-only</span>`) + `</div>`;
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
      + askBtn(`forget:${m.id}`, "Forget", { title: `Forget ${m.name}?`, text: "This app stops reaching it. Pairing again needs a new code.", yes: "Forget", danger: true }, "btn bare") + `</div>`).join("");
    const s = settings, mc = machine;
    const facts: [string, string][] = [
      ["Manager", s ? `Port ${s.port}, ${s.lan ? "on this machine and the private network" : "on this machine only"}` : ""],
      ["Engine", s ? `127.0.0.1:${s.engine_port}, reached only through the Manager${s.engine_wrapper.length ? `, wrapped in ${s.engine_wrapper.join(" ")}` : ""}` : ""],
      ["CPU", mc ? `${mc.cpu} · ${mc.cores} threads` : ""],
      ["System", mc ? `${mc.os_name || mc.os} · ${mc.arch}` : ""],
      ["Driver", mc ? `${mc.driver || "Missing"} · CUDA ${mc.cuda || "missing"}` : ""],
    ];
    html(box("servers"), `<p class="h2 gap">Servers</p><div class="list">${rows}</div><div class="pact"><button type="button" class="btn" data-add>Add a server</button></div>`
      + `<p class="h2 gap">This server</p><table class="req facts"><tbody>${facts.filter(([, v]) => v).map(([k, v]) => `<tr><td>${esc(k)}</td><td title="${esc(v)}">${esc(v)}</td></tr>`).join("")}</tbody></table>`
      + (mc?.problems.length ? `<p class="err">${mc.problems.map(esc).join("<br>")}</p>` : ""));
  }

  function drawDevices(): void {
    html(box("devices"), `<p class="h2 gap">Paired devices</p><div class="list">` + (devices.length ? devices.map((d) => `<div class="mrow two"><div><b>${esc(d.name)}</b><span>Paired ${esc(ago(d.created))} · seen ${esc(ago(d.last_seen))}</span></div>${askBtn(`revoke:${d.id}`, "Revoke", { title: `Revoke ${d.name}?`, text: "It can no longer reach this server. It needs a new pairing code to come back.", yes: "Revoke", danger: true })}</div>`).join("")
      : `<p class="pnull">No other device can reach ${esc(S.machine?.name ?? "this server")}.</p>`) + `</div><p class="pnull">A revoked device needs a new pairing code to come back.</p>`);
  }

  /** The API section: one switch, and everything needed to use the shared API once it is on. */
  function drawApi(): void {
    copies = [];
    const copy = (text: string, label = "Copy"): string => {
      copies.push(text);
      return `<button type="button" class="icon" data-cp="${copies.length - 1}" title="${esc(label)}" aria-label="${esc(label)}">${ic("copy")}</button>`;
    };
    const onOff = (name: string, on: boolean): string => `<div class="seg" role="group">`
      + `<button type="button" data-${name}="1" aria-pressed="${on}"${shareBusy ? " disabled" : ""}>On</button>`
      + `<button type="button" data-${name}="0" aria-pressed="${!on}"${shareBusy ? " disabled" : ""}>Off</button></div>`;
    if (!share) { html(box("api"), ""); return; }
    const sh = share;
    const head = `<p class="h2 gap">API</p><div class="list">`
      + `<div class="mrow two wrap"><div><b>Share the API on my network</b><span>Apps on other computers can use this server's models through the OpenAI and Anthropic APIs.</span></div>${onOff("shareapi", sh.share_api)}</div>`;
    if (!sh.share_api) {
      html(box("api"), `${head}</div><p class="pnull">Only this computer's Basalt app can reach the engine.</p>`);
      return;
    }
    const [first, ...others] = sh.addresses;
    const needKey = sh.share_key;
    const key = needKey ? sh.key : undefined;
    const label = (a: { kind: string; interface: string }): string => (a.kind === "tailscale" ? "Tailscale" : a.interface);
    const rows: string[] = [];
    rows.push(`<div class="mrow two"><div><b>Port</b><span>From 1024 to 65535</span></div><label class="fld"><input type="text" inputmode="numeric" data-sport value="${esc(sh.share_port)}" aria-label="Port"${shareBusy ? " disabled" : ""}></label></div>`);
    if (first) {
      const u = urls(first.address, sh.share_port);
      rows.push(`<div class="mrow"><div><b>OpenAI</b><span>Base URL</span></div><code>${esc(u.openai)}</code>${copy(u.openai)}</div>`);
      rows.push(`<div class="mrow"><div><b>Anthropic</b><span>Base URL</span></div><code>${esc(u.anthropic)}</code>${copy(u.anthropic)}</div>`);
    } else {
      rows.push(`<p class="pnull">This computer has no private network address to share on.</p>`);
    }
    if (sh.models.length) {
      rows.push(`<div class="mrow two wrap"><div><b>Model names</b><span>Put one in the client's model field.</span></div><div class="chips">${sh.models.map((m) => { copies.push(m); return `<button type="button" class="chip mono" data-cp="${copies.length - 1}" title="Copy">${esc(m)}</button>`; }).join("")}</div></div>`);
    }
    if (needKey) {
      rows.push(`<div class="mrow wrap"><div><b>API key</b><span>${key ? "Clients send it as their API key." : "Only the owner of this server can see the key."}</span></div>`
        + (key ? `<code class="keyv">${esc(keyShown ? key : mask(key))}</code>` : "<span></span>")
        + `<div class="acts2">`
        + (key ? `<button type="button" class="btn" data-keyshow>${keyShown ? "Hide" : "Show"}</button><button type="button" class="btn" data-cp="${(copies.push(key), copies.length - 1)}">Copy</button>` : "")
        + askBtn("regen", "Regenerate", { title: "Regenerate the key?", text: "Apps using the old key stop working until you paste the new one.", yes: "Regenerate", danger: true })
        + `</div></div>`);
    }
    rows.push(`<div class="mrow two wrap"><div><b>Require a key</b><span>${needKey ? "Apps send the key above." : "Apps connect without a key."}</span></div>${onOff("sharekey", needKey)}</div>`);
    const sn = first ? snippets(first.address, sh.share_port, needKey ? (key ?? "<your key>") : undefined, sh.models[0] ?? "model").map((s) => `<div class="snip"><div><b>${esc(s.name)}</b>${copy(s.text)}</div><pre class="mono">${esc(maskedSnippet(s.text, key))}</pre></div>`).join("") : "";
    const more = others.length
      ? `<details class="more" data-more${othersOpen ? " open" : ""}><summary>Other addresses</summary><div class="list">${others.map((a) => {
        const u = urls(a.address, sh.share_port).openai;
        return `<div class="mrow"><div><b>${esc(label(a))}</b><span>OpenAI base URL</span></div><code>${esc(u)}</code>${copy(u)}</div>`;
      }).join("")}</div></details>` : "";
    const use = first ? `<details class="more" data-snips${snipOpen ? " open" : ""}><summary>Use it from…</summary><div class="snips">${sn}</div></details>` : "";
    html(box("api"), `${head}${rows.join("")}${more}${use}</div>`
      + (portError ? `<p class="err">${esc(portError)}</p>` : "")
      + (!needKey ? `<p class="warnline">Anyone on your network can use this server's models.</p>` : "")
      + (machine?.os === "windows" ? `<p class="pnull">Windows may ask to allow Basalt through the firewall.</p>` : ""));
  }

  /** Change the sharing settings; the engine restarts when it is running. */
  async function setShare(patch: Record<string, unknown>): Promise<void> {
    shareBusy = true; drawApi();
    const r = await act(() => req<Share>("PATCH", "/m/v1/share", patch));
    shareBusy = false;
    if (r) { share = r; portError = ""; void shell.refreshServer(); }
    drawApi();
  }

  async function regenerateKey(): Promise<void> {
    shareBusy = true; drawApi();
    const r = await act(() => req<Share>("POST", "/m/v1/share/key"));
    shareBusy = false;
    if (r) { share = r; keyShown = false; shell.toast("Made a new key. Paste it into the apps that use this server.", true); void shell.refreshServer(); }
    drawApi();
  }

  function drawVersions(): void {
    html(box("versions"), `<p class="h2 gap">Versions</p><div class="list">`
      + `<div class="mrow two"><div><b>App</b><span>Basalt for this computer</span></div><div class="spd"><b>0.1.0</b></div></div>`
      + `<div class="mrow"><div><b>Engine versions kept</b><span>Besides the current one, so switching back needs no download</span></div><div class="spd"><b>${esc(settings?.engine_keep ?? 3)}</b></div><button type="button" class="btn" data-keep>Change</button></div></div>`);
  }

  function draw(): void { drawTop(); drawConfig(); drawCache(); drawFiles(); drawHw(); drawServers(); drawDevices(); drawApi(); drawVersions(); }

  async function save(): Promise<void> {
    busy = "save"; drawConfig();
    await act(async () => {
      await req("PUT", "/m/v1/config", { text: draft });
      if (S.server.state === "running") {
        await req("POST", "/m/v1/server/stop");
        await req("POST", "/m/v1/server/start");
        await shell.refreshServer();
      }
      saved = draft;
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
    await act(async () => { settings = await req<Settings>("PATCH", "/m/v1/settings", { model_dir: p.trim() }); shell.toast(`Models in ${p.trim()} now show in Models.`, true); });
    drawTop();
  }

  /** The asked action, once the dialog's primary is chosen. */
  function confirmed(key: string): void {
    const [what, id] = [key.split(":")[0], key.slice(key.indexOf(":") + 1)];
    if (what === "rollback") { void act(() => req("POST", "/m/v1/config/rollback", { id })).then(async () => { viewing = null; draft = ""; await act(loadConfig); }); return; }
    if (what === "regen") { void regenerateKey(); return; }
    if (what === "clear") { void clearCache(); return; }
    if (what === "del") { void act(() => req("DELETE", "/m/v1/models/file", { file: id })).then(() => loadRest()); return; }
    if (what === "revoke") { void act(() => req("DELETE", `/m/v1/devices/${id}`)).then(() => loadRest()); return; }
    if (what === "forget") {
      void api.machines.remove(id).then(async () => { await shell.loadMachines(); if (S.machine) await shell.selectMachine(S.machine.id); else shell.go("machines"); }, (x) => shell.toast(errText(x)));
    }
  }

  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const ask = t.closest<HTMLElement>("[data-confirm]");
    if (ask) {
      const key = ask.dataset.confirm as string, a = asks.get(key);
      if (a) void confirmDialog(a).then((yes) => { if (yes) { confirmed(key); draw(); } });
      return;
    }
    const cp = t.closest<HTMLElement>("[data-cp]");
    if (cp) { void navigator.clipboard.writeText(copies[Number(cp.dataset.cp)]).then(() => shell.toast("Copied.", true)); return; }
    const sa = t.closest<HTMLElement>("[data-shareapi]");
    if (sa) { void setShare({ share_api: sa.dataset.shareapi === "1" }); return; }
    const sk = t.closest<HTMLElement>("[data-sharekey]");
    if (sk) { void setShare({ share_key: sk.dataset.sharekey === "1" }); return; }
    if (t.closest("[data-keyshow]")) { keyShown = !keyShown; drawApi(); return; }
    const dir = t.closest<HTMLElement>("[data-dir]");
    if (dir) {
      const now = settings?.model_dirs.find((d) => !d.writable) ?? settings?.model_dirs.find((d) => d.writable);
      void pick({ mode: "folder", side: "server", title: "Models folder", yes: "Use this folder", start: now?.path }).then((p) => { if (p) void setDir(p.path); });
      return;
    }
    if (t.closest("[data-checkver]")) { shell.go("engine", { versions: true }); return; }
    if (t.closest("[data-save]")) { void save(); return; }
    if (t.closest("[data-discard]")) { draft = saved; void runCheck().then(drawConfig); return; }
    const jl = t.closest<HTMLElement>("[data-line]");
    if (jl) { goLine(Number(jl.dataset.line)); return; }
    if (t.closest("[data-askcfg]")) { askSalty("Look over my config file"); return; }
    const chk = t.closest<HTMLElement>("[data-askchk]");
    if (chk) { askSalty(`Why does my config fail this check: ${chk.dataset.askchk}`); return; }
    if (t.closest("[data-copypath]")) { void navigator.clipboard.writeText(path).then(() => shell.toast("Copied the path.", true)); return; }
    if (t.closest("[data-unview]")) { viewing = null; drawConfig(); return; }
    const v = t.closest<HTMLElement>("[data-ver]");
    if (v) { void act(() => req<{ id: string; diff: string }>("GET", `/m/v1/config/history/${v.dataset.ver}`)).then((r) => { if (r) { viewing = r; drawConfig(); box("config").scrollIntoView({ block: "start" }); } }); return; }
    const lim = t.closest<HTMLElement>("[data-lim]");
    if (lim) {
      const key = lim.dataset.lim as string;
      void formDialog({ title: lim.dataset.limn as string, text: "In MiB; 0 turns it off. The change opens as a diff of the config to review.",
        fields: [{ name: "n", label: "Limit", type: "number", value: lim.dataset.limv, suffix: "MiB" }], yes: "Review",
        check: (v) => (Number(v.n) >= 0 && v.n !== "" ? "" : "A number of MiB, or 0.") }).then((v) => {
        if (v) { const n = Math.max(0, Math.round(Number(v.n))); pending.push((text) => applyEngine(text, { [key]: n || null })); void act(loadConfig); }
      });
      return;
    }
    if (t.closest("[data-keep]")) {
      void formDialog({ title: "Engine versions kept", text: "Besides the current one, so switching back needs no download.",
        fields: [{ name: "n", label: "Versions", type: "number", value: String(settings?.engine_keep ?? 3) }], yes: "Save",
        check: (v) => (Number(v.n) >= 0 && Number(v.n) <= 50 && v.n !== "" ? "" : "From 0 to 50.") }).then((v) => {
        if (v) void act(async () => { settings = await req<Settings>("PATCH", "/m/v1/settings", { engine_keep: Math.round(Number(v.n)) }); shell.toast(`Keeping ${settings.engine_keep} engine versions besides the current one.`, true); drawVersions(); });
      });
      return;
    }
    const use = t.closest<HTMLElement>("[data-use]");
    if (use) { void shell.selectMachine(use.dataset.use as string).catch((x) => shell.toast(errText(x))); return; }
    if (t.closest("[data-add]")) shell.go("machines", "add");
  });
  // the port is saved when its field is left or Enter is pressed
  el.addEventListener("change", (e) => {
    const f = e.target as HTMLInputElement;
    if (!f.matches("[data-sport]")) return;
    portError = portProblem(f.value);
    if (portError) { drawApi(); return; }
    if (Number(f.value) !== share?.share_port) void setShare({ share_port: Number(f.value) }); else drawApi();
  });
  el.addEventListener("toggle", (e) => {
    const d = e.target as HTMLElement;
    if (d.matches("[data-more]")) othersOpen = (d as HTMLDetailsElement).open;
    if (d.matches("[data-snips]")) snipOpen = (d as HTMLDetailsElement).open;
  }, true);
  /** Ask Salty about the config, the editor's text attached; a config he answers with comes back to the editor. */
  function askSalty(q: string): void {
    void shell.salty().send(q, [{ name: "basalt_config.json", size: draft.length, text: draft }]);
  }

  return {
    el,
    mount(arg) {
      const { add, entry, config } = (arg ?? {}) as { add?: { model: string; alias: string }; entry?: Entry; config?: string };
      if (config) pending.push(() => config);
      if (add) pending.push((t) => addPack(t, add));
      if (entry) pending.push((t) => applyEntry(t, entry));
      draw();
      void act(loadConfig);
      void act(loadRest);
    },
    unmount() { clearTimeout(hwTimer); clearTimeout(checkTimer); clearTimeout(synTimer); },
    update(why) {
      if (why === "config") void act(loadConfig);
      if (why === "server") { drawChecks(); drawCache(); drawTop(); }
    },
  };
}
