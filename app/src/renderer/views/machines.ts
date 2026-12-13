// Machines: this PC, the paired machines, pairing a Manager on the network with its code, and installing a Manager
// over SSH, which pairs inside the session.
import type { FoundManager, InstallProgress, MachineInfo } from "../../shared/api";
import { errText, esc, html, ICON } from "../dom";
import { api, req, S } from "../store";
import { machineHeroes, type Machine } from "./first";
import { page, shell, type View } from "./view";

const keyGroups = (fp: string): string => (fp.match(/.{4}/g) || []).slice(0, 4).join(" ");

export function machinesView(): View {
  const el = page("machines", `<div class="contour"></div><div class="left"></div><div class="right"></div><div class="obin"></div>`);
  let sel: string | null = S.machine?.id ?? null;
  let detail: Machine | null = null, detailErr = "";
  const lan = { host: "", port: "7443", code: ["", "", ""], busy: false, error: "" };
  const ssh = { target: "", args: "", busy: false, error: "", steps: [] as InstallProgress[] };
  let localBusy = false, localErr = "";
  let pairing = false;
  let found: FoundManager[] = [], searching = false, searchErr = "";
  // onboarding mode: the first thing a PC without an NVIDIA GPU, or a Mac, shows. One column, three ways to a GPU.
  let ob = false;
  let obStep: "list" | "code" | "ssh" = "list";

  const local = (): MachineInfo | undefined => S.machines.find((m) => m.kind === "local");

  function drawLeft(): void {
    if (ob) return;
    const l = local();
    const row = (m: MachineInfo, fx: string) => `<div class="mrow${sel === m.id ? " on" : ""}" data-sel="${esc(m.id)}"><span class="ico">${m.kind === "local" ? ICON.laptop : ICON.server}</span><div><div class="nm">${esc(m.name)}</div><div class="fx">${esc(fx)}</div></div><span class="r">${m.id === S.machine?.id ? '<span class="acc">current</span>' : ""}</span></div>`;
    const paired = S.machines.filter((m) => m.kind !== "local");
    html(el.querySelector(".left") as HTMLElement,
      `<div class="lbl">This PC</div>`
      + (l ? row(l, `Manager on 127.0.0.1:${l.port} · key ${keyGroups(l.fingerprint).slice(0, 9)}`)
        : `<div class="mrow" style="cursor:default"><span class="ico">${ICON.laptop}</span><div><div class="nm">This PC</div><div class="fx">${localErr ? esc(localErr) : "runs a Manager here, for a GPU in this computer"}</div></div><span class="r"><button type="button" class="btn" data-local ${localBusy ? "disabled" : ""}>${localBusy ? "Starting..." : "Use this PC"}</button></span></div>`)
      + `<div class="lbl">Paired</div>`
      + (paired.length ? paired.map((m) => row(m, m.kind === "ssh" ? `over ssh ${m.sshTarget}${m.lan ? " · direct" : " · tunnel"}` : `${m.host}:${m.port} · key ${keyGroups(m.fingerprint).slice(0, 9)}`)).join("") : `<div class="note">No other machine yet.</div>`)
      + `<div class="lbl">On the network</div>`
      + network(paired)
      + `<div class="lbl">Over SSH</div>`
      + `<div style="display:flex;gap:8px"><div class="fld" style="flex:1"><input data-ssh placeholder="you@gpu-box" value="${esc(ssh.target)}" spellcheck="false"></div><button type="button" class="btn" data-install ${ssh.busy ? "disabled" : ""}>${ssh.busy ? "Installing..." : "Install Manager"}</button></div>`
      + `<div class="fld"><input data-sshargs placeholder="ssh options, e.g. -p 2222 -i ~/.ssh/box" value="${esc(ssh.args)}" spellcheck="false"></div>`
      + `<p class="note">Uses your ssh and keys; nothing is stored. Installs into your home on the box and starts a user service.</p>`
      + (ssh.steps.length ? `<div class="steps">${ssh.steps.slice(-8).map((s) => `<div>${esc(s.step)}</div>${s.output ? `<div class="o">${esc(s.output.trim().split("\n").slice(-3).join("\n"))}</div>` : ""}`).join("")}</div>` : "")
      + (ssh.error ? `<div class="err-line">${esc(ssh.error)}</div>` : ""));
  }

  /** Managers announcing themselves (not yet paired), then any address by hand. */
  function network(paired: MachineInfo[]): string {
    const fresh = found.filter((f) => !paired.some((m) => m.fingerprint === f.fingerprint));
    const rows = fresh.map((f) => `<div class="mrow${pairing && lan.host === f.host ? " on" : ""}" data-found="${esc(f.fingerprint)}"><span class="ico">${ICON.server}</span><div><div class="nm">${esc(f.name)}</div><div class="fx">${esc(`${f.host}:${f.port} · key ${keyGroups(f.fingerprint).slice(0, 9)}`)}</div></div><span class="r"><button type="button" class="btn">Pair</button></span></div>`).join("");
    const status = searching ? "Looking for Managers with LAN on..." : searchErr ? `Could not look: ${searchErr}` : fresh.length ? "" : "None found. A box shows here once its manager.json has \"lan\": true; or pair by address below.";
    return rows + (status ? `<div class="note">${esc(status)} <a data-search>${searching ? "" : "Look again"}</a></div>` : "")
      + `<div class="mrow${pairing && !fresh.some((f) => f.host === lan.host) ? " on" : ""}" data-pairlan><span class="ico">${ICON.server}</span><div><div class="nm">Another address</div><div class="fx">its address and the code it shows</div></div><span class="r"><button type="button" class="btn">Pair</button></span></div>`;
  }

  async function search(): Promise<void> {
    searching = true; draw();
    try { found = await api.machines.discover(); searchErr = ""; } catch (e) { searchErr = errText(e); }
    searching = false; draw();
  }

  const boxName = (): string => found.find((f) => f.host === lan.host)?.name || lan.host || "the box";

  /** The remote path as onboarding: machines found on the network, a code, or an SSH install, then the same setup. */
  function drawOb(): void {
    const mac = api.window.platform === "darwin";
    const eyebrow = `This ${mac ? "Mac" : "PC"} · no NVIDIA GPU to run Basalt on`;
    const back = S.machine ? `<a data-obback="first">Back</a>` : "";
    let h = "";
    if (obStep === "list") {
      const paired = S.machines.filter((m) => m.kind !== "local");
      const fresh = found.filter((f) => !paired.some((m) => m.fingerprint === f.fingerprint));
      const row = (attrs: string, nm: string, fx: string, btn: string, primary = false) =>
        `<div class="obrow" ${attrs}><div><div class="nm">${esc(nm)}</div><div class="fx">${esc(fx)}</div></div><button type="button" class="btn${primary ? "" : " q"}">${esc(btn)}</button></div>`;
      const status = searching ? "Looking for boxes on your network..." : searchErr ? `Could not look: ${searchErr}` : fresh.length ? "" : "No box found yet. A box shows here once its Manager has LAN on.";
      h = `<div class="eyebrow">${esc(eyebrow)}</div><h1>Basalt runs on NVIDIA cards.<br>Drive one <em>from here.</em></h1>`
        + `<p class="lede">Point Basalt Desktop at a PC or server that has one. It looks for them on your network, and can install itself on one over SSH.</p>`
        + `<div class="obrows">`
        + paired.map((m) => row(`data-use="${esc(m.id)}"`, m.name, `${m.kind === "ssh" ? `ssh ${m.sshTarget}` : `${m.host}:${m.port}`} · paired`, m.id === S.machine?.id ? "In use" : "Use", true)).join("")
        + fresh.map((f, i) => row(`data-found="${esc(f.fingerprint)}"`, f.name, `${f.host}:${f.port} · on your network`, "Connect", !paired.length && i === 0)).join("")
        + row("data-pairlan", "Another address", "its address and the code it shows", "Pair")
        + row("data-obssh", "A box with no Basalt yet", "install the Manager over SSH with your keys", "Install over SSH")
        + `</div>${status ? `<p class="why">${esc(status)} <a data-search>${searching ? "" : "Look again"}</a></p>` : ""}`
        + `<div class="go"><span class="quiet">${back}${local() ? "" : `<a data-local>Use this PC anyway</a>`}</span></div>`;
    } else if (obStep === "code") {
      const named = found.some((f) => f.host === lan.host);
      h = `<div class="eyebrow">${esc(named ? `Connecting to ${boxName()} · ${lan.host}` : "Another address")}</div><h1>${named ? `Type the code ${esc(boxName())} <em>shows.</em>` : `Type its address and <em>code.</em>`}</h1>`
        + `<p class="lede">Run <code>basalt-manager pair</code> on the box for a code, or read it in Basalt Desktop there under Machines. It works once, for ten minutes.</p>`
        + (named ? "" : `<div class="obhost"><div class="fld"><input data-host placeholder="192.168.1.40" value="${esc(lan.host)}" spellcheck="false"></div><div class="fld"><input data-port value="${esc(lan.port)}"></div></div>`)
        + `<div class="code3 obcode">${[0, 1, 2].map((i) => `<input data-code="${i}" maxlength="3" value="${esc(lan.code[i])}" spellcheck="false" autocomplete="off">`).join("")}</div>`
        + `<div class="go"><button type="button" class="btn xl" data-pair ${lan.busy ? "disabled" : ""}>${lan.busy ? "Connecting..." : "Connect"}<kbd>Enter</kbd></button><span class="quiet">Then the same one-click setup runs on ${esc(named ? boxName() : "that machine")}.</span><span class="quiet"><a data-obback="list">Back</a></span></div>`
        + (lan.error ? `<div class="err-line">${esc(lan.error)}</div>` : "");
    } else {
      h = `<div class="eyebrow">Over SSH</div><h1>Install Basalt on a box <em>for you.</em></h1>`
        + `<p class="lede">Uses your ssh and keys, nothing is stored. It installs the Manager into your home on the box, starts a user service and pairs by itself: no code.</p>`
        + `<div class="obhost"><div class="fld"><input data-ssh placeholder="you@gpu-box" value="${esc(ssh.target)}" spellcheck="false"></div><div class="fld"><input data-sshargs placeholder="ssh options, e.g. -p 2222" value="${esc(ssh.args)}" spellcheck="false"></div></div>`
        + `<div class="go"><button type="button" class="btn xl" data-install ${ssh.busy ? "disabled" : ""}>${ssh.busy ? "Installing..." : "Install over SSH"}<kbd>Enter</kbd></button><span class="quiet"><a data-obback="list">Back</a></span></div>`
        + (ssh.steps.length ? `<div class="steps">${ssh.steps.slice(-8).map((x) => `<div>${esc(x.step)}</div>${x.output ? `<div class="o">${esc(x.output.trim().split("\n").slice(-3).join("\n"))}</div>` : ""}`).join("")}</div>` : "")
        + (ssh.error ? `<div class="err-line">${esc(ssh.error)}</div>` : "");
    }
    html(el.querySelector(".obin") as HTMLElement, h);
  }

  function drawRight(): void {
    if (ob) return;
    const r = el.querySelector(".right") as HTMLElement;
    const m = S.machines.find((x) => x.id === sel);
    let h = "";
    if (pairing) {
      h += `<h1 class="dim">Pair a machine</h1><div class="sub mono" style="margin:8px 0 26px">LAN pairing: a one-time code and the box key, never a public address</div>`
        + `<div class="card"><div class="lbl">Pair with a Manager</div><p class="note">Type the code the box shows. Run <code>basalt-manager pair</code> there for a new one; it works once, for ten minutes.</p>`
        + `<div style="display:flex;gap:8px"><div class="fld" style="flex:1"><input data-host placeholder="192.168.1.40" value="${esc(lan.host)}" spellcheck="false"></div><div class="fld" style="width:90px"><input data-port value="${esc(lan.port)}"></div></div>`
        + `<div class="code3">${[0, 1, 2].map((i) => `<input data-code="${i}" maxlength="3" value="${esc(lan.code[i])}" spellcheck="false">`).join("")}</div>`
        + `<p class="note">The box key appears on both screens after pairing; compare the four groups.</p>`
        + `<div style="display:flex;gap:12px;align-items:center"><button type="button" class="btn" data-pair ${lan.busy ? "disabled" : ""}>${lan.busy ? "Pairing..." : "Pair"}</button><span class="note">The box will know this computer by its name</span></div>`
        + (lan.error ? `<div class="err-line">${esc(lan.error)}</div>` : "") + `</div>`;
    } else if (m) {
      h += `<h1>${esc(m.name)}</h1><div class="sub mono" style="margin:8px 0 26px">${esc(m.kind === "local" ? "this PC" : m.kind === "ssh" ? `ssh ${m.sshTarget}` : `${m.host}:${m.port}`)} · box key ${esc(keyGroups(m.fingerprint))}</div>`;
      if (m.id === S.machine?.id) {
        h += detail ? `<div style="display:grid;grid-template-columns:repeat(3,1fr);gap:30px">${machineHeroes(detail)}</div>`
          + `<div class="facts" style="margin-top:28px"><span class="k">CPU</span><span>${esc(detail.cpu)} · ${detail.cores} threads</span><span class="k">System</span><span>${esc(detail.os_name || detail.os)} · glibc ${esc((detail as Machine & { glibc?: string }).glibc || "-")}</span><span class="k">Driver</span><span>${esc(detail.driver || "missing")} · CUDA ${esc(detail.cuda || "-")}</span><span class="k">Engine</span><span>${esc(S.server.state)}</span></div>`
          + (detail.problems.length ? `<div class="err-line" style="margin-top:16px">${detail.problems.map(esc).join("\n")}</div>` : "")
          : `<div class="note">${esc(detailErr || "Reading the machine...")}</div>`;
        h += `<div class="ctl" style="margin-top:30px"><button type="button" class="btn q" data-forget="${esc(m.id)}">Forget this machine</button></div>`;
      } else {
        h += `<div class="ctl"><button type="button" class="btn" data-use="${esc(m.id)}">Switch to ${esc(m.name)}</button><button type="button" class="btn q" data-forget="${esc(m.id)}">Forget</button></div>`;
      }
    } else {
      h += `<div class="empty" style="margin-top:80px"><h2>Add a machine</h2>Use this PC if its GPU runs the engine, pair a Manager on your network with its code, or install one on a GPU box over SSH.</div>`;
    }
    html(r, h);
  }

  function draw(): void {
    el.classList.toggle("ob", ob);
    if (ob) { drawOb(); return; }
    drawLeft(); drawRight();
  }

  async function loadDetail(): Promise<void> {
    if (!S.machine) return;
    try { detail = await req<Machine>("GET", "/m/v1/machine"); detailErr = ""; } catch (e) { detailErr = errText(e); }
    drawRight();
  }

  async function paired(m: MachineInfo): Promise<void> {
    await shell.loadMachines();
    await shell.selectMachine(m.id);
  }

  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    if (t.closest("[data-local]")) {
      localBusy = true; localErr = ""; draw();
      void api.pair.local().then(paired, (x) => { localErr = errText(x); }).finally(() => { localBusy = false; draw(); });
      return;
    }
    if (t.closest("[data-search]")) { void search(); return; }
    const fd = found.find((f) => f.fingerprint === t.closest<HTMLElement>("[data-found]")?.dataset.found);
    if (fd) { obStep = "code"; pairing = true; sel = null; lan.host = fd.host; lan.port = String(fd.port); draw(); return; }
    if (t.closest("[data-obssh]")) { obStep = "ssh"; draw(); return; }
    const bk = t.closest<HTMLElement>("[data-obback]");
    if (bk) { if (bk.dataset.obback === "first") shell.go("first"); else { obStep = "list"; lan.error = ""; draw(); } return; }
    if (t.closest("[data-pairlan]")) { obStep = "code"; pairing = true; sel = null; lan.host = ""; lan.port = "7443"; draw(); return; }
    const s = t.closest<HTMLElement>("[data-sel]");
    if (s) { sel = s.dataset.sel as string; pairing = false; draw(); if (sel === S.machine?.id) void loadDetail(); return; }
    const use = t.closest<HTMLElement>("[data-use]");
    if (use) { void shell.selectMachine(use.dataset.use as string).catch((x) => shell.toast(errText(x))); return; }
    const f = t.closest<HTMLElement>("[data-forget]");
    if (f) {
      if (!f.dataset.armed) { f.dataset.armed = "1"; f.textContent = "Forget it?"; return; }
      void api.machines.remove(f.dataset.forget as string).then(async () => { await shell.loadMachines(); sel = S.machine?.id ?? null; if (S.machine) await shell.selectMachine(S.machine.id); else shell.go("machines"); }, (x) => shell.toast(errText(x)));
      return;
    }
    if (t.closest("[data-pair]")) {
      lan.busy = true; lan.error = ""; if (ob) draw(); else drawRight();
      void api.pair.lan(lan.host.trim(), Number(lan.port) || 7443, lan.code.join("").toUpperCase())
        .then(paired, (x) => { lan.error = errText(x); }).finally(() => { lan.busy = false; draw(); });
      return;
    }
    if (t.closest("[data-install]")) {
      if (!ssh.target.trim()) { ssh.error = "Type the box as user@host, or a Host from your ssh config."; draw(); return; }
      ssh.busy = true; ssh.error = ""; ssh.steps = []; draw();
      const args = ssh.args.trim() ? ssh.args.trim().split(/\s+/) : [];
      // each step reports when it starts and again with its output when it ends: keep one row per step
      void api.pair.ssh(ssh.target.trim(), args, (p) => { if (ssh.steps.at(-1)?.step === p.step) ssh.steps[ssh.steps.length - 1] = p; else ssh.steps.push(p); draw(); })
        .then(paired, (x) => { ssh.error = errText(x); }).finally(() => { ssh.busy = false; draw(); });
    }
  });
  el.addEventListener("input", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.dataset.ssh !== undefined) ssh.target = t.value;
    if (t.dataset.sshargs !== undefined) ssh.args = t.value;
    if (t.dataset.host !== undefined) lan.host = t.value;
    if (t.dataset.port !== undefined) lan.port = t.value;
    if (t.dataset.code !== undefined) {
      const i = Number(t.dataset.code);
      const v = t.value.toUpperCase().replace(/[\s.-]/g, "");
      if (v.length > 3) {
        // a pasted code fills every box
        const boxes = [...el.querySelectorAll<HTMLInputElement>("[data-code]")];
        v.slice(0, 9 - i * 3).match(/.{1,3}/g)?.forEach((part, k) => { lan.code[i + k] = part; if (boxes[i + k]) boxes[i + k].value = part; });
        boxes[Math.min(2, i + Math.floor((v.length - 1) / 3))]?.focus();
        return;
      }
      lan.code[i] = v;
      if (v.length === 3) (t.nextElementSibling as HTMLInputElement | null)?.focus();
    }
  });
  // Enter in the code or SSH box does what the button does
  el.addEventListener("keydown", (e) => {
    const t = e.target as HTMLElement;
    if (e.key === "Enter" && ob && t.matches("input")) el.querySelector<HTMLElement>("[data-pair]:not([disabled]), [data-install]:not([disabled])")?.click();
  });
  if (sel === S.machine?.id) void loadDetail();
  draw();
  void search();
  return {
    el,
    mount: (arg) => {
      // from the welcome's "Use a GPU on another machine", or when no machine is paired yet
      ob = arg === "remote" || !S.machines.length;
      obStep = "list";
      draw();
    },
    update: (why) => { if (why === "server") drawRight(); } };
}
