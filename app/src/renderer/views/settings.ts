// Settings: the engine's basalt_config.json with a diff before every save, the checks, and the earlier saves to roll
// back to; plus the machine's folders, service and paired devices.
import { ago, diffLines, errText, esc, html, midCut, size } from "../dom";
import { addPack, applyEngine, applyEntry, type Entry } from "../entry";
import { req, S } from "../store";
import { storagePane } from "./storage";
import { act, page, shell, type View } from "./view";

type Section = "config" | "storage" | "folders" | "service" | "devices" | "versions";
interface Problem { at: string; message: string }
interface Check { valid: boolean; problems: Problem[]; diff: string }
interface Saved { id: string; time: number; size: number }
interface Settings { name: string; port: number; lan: boolean; engine_port: number; engine_keep: number; engine_wrapper: string[]; model_dirs: { path: string; writable: boolean }[] }

export function settingsView(): View {
  const el = page("settings", `<nav class="snav"></nav><section class="editor"></section><aside class="side"></aside>`);
  let section: Section = "config";
  let path = "", saved = "", draft = "", schema = false, check: Check | null = null, history: Saved[] = [];
  let mode: "edit" | "diff" = "edit", viewing: { id: string; diff: string } | null = null, busy = false;
  let settings: Settings | null = null, devices: { id: string; name: string; created: number; last_seen: number }[] = [];
  let checkTimer = 0;
  /** Edits asked for on the way here (a pack to add, Salty's entry), applied to the draft once the file is loaded. */
  const pending: ((text: string) => string)[] = [];
  const storage = storagePane((keys) => { pending.push((t) => applyEngine(t, keys)); go("config"); void act(load); }, () => draw());

  /** Show a section; the storage figures refresh only while theirs shows. */
  function go(s: Section): void {
    section = s;
    storage.stop();
    if (s === "storage") void act(storage.load);
    else if (s !== "config") void act(loadOther);
    draw();
  }

  async function load(): Promise<void> {
    const [c, h] = await Promise.all([
      req<{ path: string; text: string; schema: boolean; problems: Problem[]; valid: boolean }>("GET", "/m/v1/config"),
      req<Saved[]>("GET", "/m/v1/config/history"),
    ]);
    path = c.path; saved = c.text; schema = c.schema; history = h.slice().reverse();
    if (!draft || draft === saved) draft = saved;
    for (const f of pending.splice(0)) {
      try { draft = f(draft); } catch (e) { shell.toast(errText(e)); }
    }
    if (draft !== saved) mode = "diff";
    await runCheck();
    draw();
  }

  async function runCheck(): Promise<void> {
    check = await req<Check>("POST", "/m/v1/config/check", { text: draft }).catch((e: Error) => ({ valid: false, problems: [{ at: "", message: e.message }], diff: "" }));
  }

  function nav(): string {
    const a = (s: Section, label: string) => `<a data-sec="${s}" class="${section === s ? "on" : ""}">${label}</a>`;
    return `<div class="lbl">${esc(S.machine?.name ?? "")}</div>${a("config", "Engine config")}${a("storage", "Storage and caches")}${a("folders", "Models folders")}${a("service", "Service")}`
      + `<div class="lbl">App</div>${a("devices", "Machines and devices")}${a("versions", "Versions")}`;
  }

  function draw(): void {
    html(el.querySelector(".snav") as HTMLElement, nav());
    const ed = el.querySelector(".editor") as HTMLElement;
    if (section === "storage") { storage.draw(ed, el.querySelector(".side") as HTMLElement); return; }
    if (section !== "config") { drawOther(ed, el.querySelector(".side") as HTMLElement); return; }
    const changes = check?.diff ? check.diff.split("\n").filter((l) => /^[+-][^+-]/.test(l) || l === "+" || l === "-").length : 0;
    const dirty = draft !== saved;
    const body = viewing
      ? `<div class="cc"><div class="cch"><span>save ${esc(viewing.id)} against the running file</span><span class="r">unified</span></div><pre>${diffLines(viewing.diff) || "same as the running file"}</pre></div>`
        + `<div class="ctl" style="margin-top:0"><button type="button" class="btn" data-rollback="${esc(viewing.id)}" ${busy ? "disabled" : ""}>Roll back to this save</button><button type="button" class="btn q" data-unview>Back to the editor</button><span class="note">The running file is kept in the history too</span></div>`
      : (mode === "diff" && dirty
        ? `<div class="cc"><div class="cch"><span>diff against the running file</span><span class="r">unified</span></div><pre>${diffLines(check?.diff || "")}</pre></div>`
        : `<div class="cc"><div class="cch"><span>${dirty ? "editing" : "the running file"}</span><span class="r">JSON with // comments</span></div><textarea spellcheck="false">${esc(draft)}</textarea></div>`)
        + `<div class="ctl" style="margin-top:0"><button type="button" class="btn" data-save ${!dirty || busy || !check?.valid ? "disabled" : ""}>${S.server.state === "running" ? "Save and reload" : "Save"}</button>`
        + `<button type="button" class="btn q" data-discard ${dirty ? "" : "disabled"}>Discard</button>`
        + (dirty ? `<button type="button" class="btn q" data-mode>${mode === "diff" ? "Edit" : "Show the diff"}</button>` : "")
        + `<span class="note">The running file is kept in the history before every save</span></div>`;
    html(ed, `<div class="eh"><b>basalt_config.json</b><span title="${esc(path)}">${esc(midCut(path, 56))}${dirty ? ` · ${changes} change${changes === 1 ? "" : "s"}` : ""}</span></div>${body}`
      + `<div style="margin-top:22px"><div class="lbl" style="margin-bottom:6px">Earlier saves<span>kept in config-history</span></div><div class="hist">`
      + (history.length ? history.slice(0, 12).map((h) => `<div data-ver="${esc(h.id)}" class="${viewing?.id === h.id ? "on" : ""}"><span>save ${esc(h.id)}</span><span class="dim">${esc(size(h.size))}</span><span class="r">${esc(ago(h.time))}</span></div>`).join("") : `<div style="cursor:default" class="dim">No earlier saves yet.</div>`)
      + `</div></div>`);
    const ta = ed.querySelector("textarea");
    if (ta) ta.addEventListener("input", () => {
      draft = ta.value;
      clearTimeout(checkTimer);
      checkTimer = window.setTimeout(() => void runCheck().then(drawSide), 350);
      drawSide();
      const save = ed.querySelector("[data-save]") as HTMLButtonElement | null;
      if (save) save.disabled = draft === saved || !check?.valid;
    });
    drawSide();
  }

  function drawSide(): void {
    const side = el.querySelector(".side") as HTMLElement;
    if (section !== "config") return;
    const probs = check?.problems || [];
    const syntax = probs.filter((p) => !p.at || p.at === "/"), files = probs.filter((p) => /does not exist/.test(p.message)), rest = probs.filter((p) => !syntax.includes(p) && !files.includes(p));
    const row = (nm: string, fx: string, r: string, cls: string) => `<div class="check"><div><div class="nm">${esc(nm)}</div>${fx ? `<div class="fx">${esc(fx)}</div>` : ""}</div><span class="r ${cls}">${esc(r)}</span></div>`;
    html(side, `<div class="lbl" style="margin-bottom:6px">Checks</div>`
      + row("Syntax", syntax.map((p) => p.message).join("; "), syntax.length ? "error" : "ok", syntax.length ? "err" : "ok")
      + row("Schema", schema ? rest.map((p) => `${p.at}: ${p.message}`).join("; ") : "this engine version ships no schema; Basalt checks the file when it starts", schema ? (rest.length ? `${rest.length} problem${rest.length === 1 ? "" : "s"}` : "ok") : "not shipped", schema ? (rest.length ? "err" : "ok") : "dim")
      + row("Model files", files.map((p) => p.message).join("; "), files.length ? "missing" : "ok", files.length ? "err" : "ok")
      + row("Applies", S.server.state === "running" ? "the engine restarts with the new file" : "the next time the engine starts", "on save", "dim")
      + `<div class="note" style="margin-top:14px">Ask Salty about any key; he reads the configuration reference before he answers.</div><div><button type="button" class="btn q" data-ask>Ask Salty about this file</button></div>`);
  }

  function drawOther(ed: HTMLElement, side: HTMLElement): void {
    html(side, "");
    const s = settings;
    if (section === "folders") {
      html(ed, `<div class="eh"><b>Models folders</b><span>manager.json on ${esc(S.machine?.name ?? "")}</span></div><div class="files">`
        + (s?.model_dirs || []).map((d) => `<div><span>${esc(d.path)}</span><span class="r">${d.writable ? "downloads go here" : "read-only"}</span></div>`).join("")
        + `</div><p class="note">The Manager lists packs in every folder and downloads only into the writable one. Change the list in the Manager's manager.json; the Manager reads it when it starts.</p>`);
    } else if (section === "service") {
      html(ed, `<div class="eh"><b>Service</b><span>manager.json</span></div><div class="facts"><span class="k">Manager</span><span>port ${esc(s?.port ?? "")} on ${s?.lan ? "localhost and the private network" : "localhost only"}</span>`
        + `<span class="k">Engine</span><span>127.0.0.1:${esc(s?.engine_port ?? "")}, reached only through the Manager</span><span class="k">Wrapper</span><span>${esc((s?.engine_wrapper || []).join(" ") || "none")}</span>`
        + `<span class="k">Engine status</span><span>${esc(S.server.state)}</span></div>`);
    } else if (section === "devices") {
      html(ed, `<div class="eh"><b>Paired devices</b><span>who can reach ${esc(S.machine?.name ?? "")}</span></div><div class="files">`
        + devices.map((d) => `<div><span>${esc(d.name)}</span><span class="dim">paired ${esc(ago(d.created))} · seen ${esc(ago(d.last_seen))}</span><span class="r"></span><button type="button" class="btn q" data-revoke="${esc(d.id)}">Revoke</button></div>`).join("")
        + `</div><p class="note">A revoked device needs a new pairing code to come back.</p><div><button type="button" class="btn q" data-machines>Open Machines</button></div>`);
    } else {
      html(ed, `<div class="eh"><b>Versions</b></div><div class="facts"><span class="k">Basalt Desktop</span><span>0.1.0</span><span class="k">Manager</span><span id="v-mgr">${esc(S.machine?.name ?? "")}</span><span class="k">Engine</span><span>${esc(S.frame?.engine?.version ?? "see the Engine page")}</span></div>`
        + `<div class="eh" style="margin-top:28px"><b>Engine versions kept</b><span>manager.json</span></div>`
        + `<div class="keep"><input type="number" min="0" max="50" data-keep value="${esc(s?.engine_keep ?? 3)}"><button type="button" class="btn q" data-keep-save>Save</button></div>`
        + `<p class="note">Besides the current version, the Manager keeps this many of the most recent ones, so switching back needs no download. The previous version and the running one are always kept.</p>`);
    }
  }

  async function loadOther(): Promise<void> {
    [settings, devices] = await Promise.all([req<Settings>("GET", "/m/v1/settings"), req<typeof devices>("GET", "/m/v1/devices").catch(() => [])]);
    draw();
  }

  async function save(): Promise<void> {
    busy = true; draw();
    await act(async () => {
      await req("PUT", "/m/v1/config", { text: draft });
      if (S.server.state === "running") {
        await req("POST", "/m/v1/server/stop");
        await req("POST", "/m/v1/server/start");
        await shell.refreshServer();
      }
      saved = draft; mode = "edit";
      await load();
    });
    busy = false; draw();
  }

  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const sec = t.closest<HTMLElement>("[data-sec]");
    if (sec) { go(sec.dataset.sec as Section); return; }
    if (section === "storage" && storage.click(t)) return;
    if (t.closest("[data-save]")) { void save(); return; }
    if (t.closest("[data-keep-save]")) {
      const n = Number((el.querySelector("[data-keep]") as HTMLInputElement).value);
      void act(async () => { settings = await req<Settings>("PATCH", "/m/v1/settings", { engine_keep: Math.max(0, Math.round(n)) }); shell.toast(`Keeping ${settings.engine_keep} engine versions besides the current one.`); draw(); });
      return;
    }
    if (t.closest("[data-discard]")) { draft = saved; mode = "edit"; void runCheck().then(draw); return; }
    if (t.closest("[data-mode]")) { mode = mode === "diff" ? "edit" : "diff"; void runCheck().then(draw); return; }
    if (t.closest("[data-unview]")) { viewing = null; draw(); return; }
    if (t.closest("[data-machines]")) { shell.go("machines"); return; }
    if (t.closest("[data-ask]")) { void shell.salty().send("Explain the keys in my basalt_config.json and whether they suit this machine."); return; }
    const v = t.closest<HTMLElement>("[data-ver]");
    if (v) { void act(() => req<{ id: string; diff: string }>("GET", `/m/v1/config/history/${v.dataset.ver}`)).then((r) => { if (r) { viewing = r; draw(); } }); return; }
    const rb = t.closest<HTMLElement>("[data-rollback]");
    if (rb) {
      if (!rb.dataset.armed) { rb.dataset.armed = "1"; rb.textContent = "Roll back now?"; return; }
      busy = true;
      void act(() => req("POST", "/m/v1/config/rollback", { id: rb.dataset.rollback })).then(async () => { busy = false; viewing = null; draft = ""; await load(); });
      return;
    }
    const rv = t.closest<HTMLElement>("[data-revoke]");
    if (rv) {
      if (!rv.dataset.armed) { rv.dataset.armed = "1"; rv.textContent = "Revoke?"; return; }
      void act(() => req("DELETE", `/m/v1/devices/${rv.dataset.revoke}`)).then(loadOther);
    }
  });

  return {
    el,
    mount(arg) {
      const { add, entry, open } = (arg ?? {}) as { add?: { model: string; alias: string }; entry?: Entry; open?: Section };
      if (add) pending.push((t) => addPack(t, add));
      if (entry) pending.push((t) => applyEntry(t, entry));
      if (add || entry) section = "config";
      void act(load);
      if (open) go(open);
      else if (section === "storage") void act(storage.load);
    },
    unmount() { storage.stop(); },
    update(why) {
      if (why === "config") void act(load);
      if (why === "server") { if (section === "storage") draw(); else drawSide(); }
    },
    foot: () => `<span>${esc(S.machine?.name ?? "")}</span><span>config v2</span><span>schema <b>${schema ? "basalt_config.schema.json" : "not shipped with this engine"}</b></span><span class="r">${esc(S.frame?.engine?.version ? `Engine ${S.frame.engine.version}` : `engine ${S.server.state}`)}</span>`,
  };
}
