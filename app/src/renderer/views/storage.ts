// Storage and caches, a Settings section: the engine's conversation cache (its use, its limits written through the
// config's diff, and a clear), the model files with their sizes, the drives and their free space, and the hardware's
// live figures. Everything comes from the current machine's Manager, so it reads the same on a remote machine.
import { errText, esc, gb, html, midCut, size } from "../dom";
import { engineSetting } from "../entry";
import { req, S } from "../store";
import { shell } from "./view";

interface Drive { mount: string; total_mib: number; free_mib: number; holds: string[] }
interface ConvDir { path: string; bytes: number; files: number }
interface Gpu { index: number; name: string; vram_mib: number; used_mib: number; util_pct: number | null; temp_c: number | null }
interface Storage { drives: Drive[]; conversations: ConvDir[]; hardware: { gpus: Gpu[]; ram_mib: number; ram_free_mib: number; cpu: string; cores: number; cpu_pct: number } }
interface Pack { file: string; path: string; dir: string; size: number; writable: boolean }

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

export interface StoragePane { draw(ed: HTMLElement, side: HTMLElement): void; load(): Promise<void>; stop(): void; click(t: HTMLElement): boolean }

/** `review` opens the config's diff with the given `engine` keys applied. */
export function storagePane(review: (keys: Record<string, number | null>) => void, redraw: () => void): StoragePane {
  let st: Storage | null = null, packs: Pack[] = [], config = "", timer = 0, busy = "", confirm = "";

  async function load(): Promise<void> {
    const [s, m, c] = await Promise.all([
      req<Storage>("GET", "/m/v1/storage"),
      req<{ local: Pack[] }>("GET", "/m/v1/models"),
      req<{ text: string }>("GET", "/m/v1/config").catch(() => ({ text: "" })),
    ]);
    st = s; packs = m.local.slice().sort((a, b) => b.size - a.size); config = c.text;
    redraw();
    clearTimeout(timer);
    // the hardware figures stay live while the section shows
    timer = window.setTimeout(() => void refresh(), 2000);
  }

  async function refresh(): Promise<void> {
    st = await req<Storage>("GET", "/m/v1/storage").catch(() => st);
    redraw();
    timer = window.setTimeout(() => void refresh(), 2000);
  }

  function limitRow(key: string, label: string): string {
    const s = engineSetting(config, key);
    const own = s.own.map((o) => `${o.alias} sets ${limitWords(o.value)}`).join("; ");
    return `<span class="k">${label} limit</span><span>${esc(limitWords(s.value))}${own ? ` <span class="dim">(${esc(own)}, which wins for it)</span>` : ""}</span>`;
  }

  function draw(ed: HTMLElement, side: HTMLElement): void {
    const use = cacheUse(S.frame?.conversation);
    const running = S.server.state === "running";
    const onDisk = (st?.conversations || []).reduce((a, d) => ({ bytes: a.bytes + d.bytes, files: a.files + d.files }), { bytes: 0, files: 0 });
    const ram = engineSetting(config, RAM_KEY).value, disk = engineSetting(config, DISK_KEY).value;
    let h = `<div class="eh"><b>Storage and caches</b><span>${esc(S.machine?.name ?? "")}</span></div>`;
    h += `<div class="lbl stl">Conversation cache</div><p class="note">Basalt keeps recent conversations in RAM, and on disk if you allow it, so a chat you come back to does not have its prompt read again.</p>`;
    h += `<div class="facts">${limitRow(RAM_KEY, "RAM")}<span class="k">RAM in use</span><span>${esc(running ? use.ram || "nothing parked yet" : "shows while the engine runs; it empties when the engine stops")}</span>`
      + `${limitRow(DISK_KEY, "Disk")}<span class="k">On disk</span><span>${onDisk.files ? `${esc(size(onDisk.bytes))} in ${onDisk.files} file${onDisk.files === 1 ? "" : "s"}` : "no conversation files"}${use.disk ? ` <span class="dim">(${esc(use.disk)})</span>` : onDisk.files && !Number(disk ?? 0) ? ` <span class="dim">kept from runs with a disk limit; read again only while one is set</span>` : ""}</span>`
      + (st?.conversations.length ? `<span class="k">Folders</span><span>${folders(st.conversations).map(([dir, n, paths]) => `<span class="mono" title="${esc(paths.join("\n"))}">${esc(midCut(dir, 60))}</span>${n > 1 ? ` <span class="dim">one folder for each of ${n} models</span>` : ""}`).join("<br>")}</span>` : "")
      + `</div>`;
    h += `<div class="lims"><label>RAM, MiB<input type="number" min="0" step="1024" data-lim="${RAM_KEY}" value="${esc(Number(ram ?? 0))}"></label>`
      + `<label>Disk, MiB<input type="number" min="0" step="1024" data-lim="${DISK_KEY}" value="${esc(Number(disk ?? 0))}"></label>`
      + `<button type="button" class="btn q" data-review>Review the change</button><span class="note">0 turns a tier off. The change opens as a diff of basalt_config.json before anything is saved.</span></div>`;
    h += confirm === "clear"
      ? `<div class="ctl"><span>Clear ${esc(size(onDisk.bytes))} on disk${running ? " and restart the engine" : ""}? Chats keep their text.</span><button type="button" class="btn" data-clear-yes ${busy ? "disabled" : ""}>${busy === "clear" ? "Clearing" : "Clear"}</button><button type="button" class="btn q" data-no>Keep</button></div>`
      : `<div class="ctl"><button type="button" class="btn q" data-clear ${!onDisk.files && !running ? "disabled" : ""}>Clear the conversation cache</button></div>`;
    h += `<div class="lbl stl">Model files</div><div class="files">`
      + (packs.length ? packs.map((p) => {
        const used = config.includes(p.file);
        const asking = confirm === `del:${p.file}`;
        return `<div><span title="${esc(p.path)}">${esc(p.file)}</span><span class="dim">${esc(midCut(p.dir, 34))}</span><span class="r">${esc(size(p.size))}</span>`
          + (asking ? `<span class="ask">${used ? "The config uses this file. " : ""}Delete it?</span><button type="button" class="btn" data-del-yes="${esc(p.file)}" ${busy ? "disabled" : ""}>Delete</button><button type="button" class="btn q" data-no>Keep</button>`
            : p.writable ? `<button type="button" class="btn q" data-del="${esc(p.file)}">Delete</button>` : `<span class="dim">read-only</span>`) + `</div>`;
      }).join("") : `<div class="dim">No model files in the models folders.</div>`) + `</div>`;
    h += `<div class="lbl stl">Drives</div><div class="files">`
      + (st?.drives || []).map((d) => `<div><span class="mono">${esc(d.mount)}</span><span class="dim">${esc(d.holds.join(", "))}</span><span class="r">${esc(gb(d.free_mib))} free of ${esc(gb(d.total_mib))}</span></div>`).join("") + `</div>`;
    html(ed, h);
    const hw = st?.hardware;
    let s = `<div class="lbl" style="margin-bottom:6px">Hardware</div>`;
    for (const g of hw?.gpus || []) {
      s += `<div class="check"><div><div class="nm">GPU ${g.index} · ${esc(g.name)}</div><div class="fx">${esc(gb(g.used_mib))} of ${esc(gb(g.vram_mib))}${g.util_pct != null ? ` · ${g.util_pct}% busy` : ""}</div></div><span class="r dim">${g.temp_c != null ? `${g.temp_c} °C` : ""}</span></div>`;
    }
    if (hw) {
      s += `<div class="check"><div><div class="nm">RAM</div><div class="fx">${esc(gb(hw.ram_mib - hw.ram_free_mib))} used of ${esc(gb(hw.ram_mib))}</div></div></div>`
        + `<div class="check"><div><div class="nm">CPU</div><div class="fx">${esc(hw.cpu)} · ${hw.cores} threads</div></div><span class="r dim">${hw.cpu_pct}%</span></div>`;
    }
    html(side, s + `<p class="note" style="margin-top:12px">Updated every 2 seconds.</p>`);
  }

  async function clear(): Promise<void> {
    busy = "clear"; redraw();
    const wasRunning = S.server.state === "running";
    try {
      if (wasRunning) await req("POST", "/m/v1/server/stop");
      const r = await req<{ freed_bytes: number }>("POST", "/m/v1/storage/clear");
      if (wasRunning) { await req("POST", "/m/v1/server/start"); await shell.refreshServer(); }
      shell.toast(`Cleared ${size(r.freed_bytes)} of conversation files${wasRunning ? "; the engine is starting again" : ""}.`);
    } catch (e) { shell.toast(errText(e)); }
    busy = ""; confirm = "";
    await load();
  }

  function click(t: HTMLElement): boolean {
    if (t.closest("[data-review]")) {
      const keys: Record<string, number | null> = {};
      document.querySelectorAll<HTMLInputElement>("[data-lim]").forEach((i) => { const n = Math.max(0, Math.round(Number(i.value))); keys[i.dataset.lim as string] = n || null; });
      review(keys);
      return true;
    }
    if (t.closest("[data-clear]")) { confirm = "clear"; redraw(); return true; }
    if (t.closest("[data-clear-yes]")) { void clear(); return true; }
    if (t.closest("[data-no]")) { confirm = ""; redraw(); return true; }
    const del = t.closest<HTMLElement>("[data-del]");
    if (del) { confirm = `del:${del.dataset.del}`; redraw(); return true; }
    const yes = t.closest<HTMLElement>("[data-del-yes]");
    if (yes) {
      busy = "del"; redraw();
      void req("DELETE", "/m/v1/models/file", { file: yes.dataset.delYes }).then(() => shell.toast(`Deleted ${yes.dataset.delYes}.`), (e) => shell.toast(errText(e)))
        .then(() => { busy = ""; confirm = ""; return load(); });
      return true;
    }
    return false;
  }

  return { draw, load, stop: () => clearTimeout(timer), click };
}
