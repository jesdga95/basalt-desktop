// Machines: this PC, the paired machines, pairing a Manager on the network with its code, and installing a Manager
// over SSH, which pairs inside the session.
import type { FoundManager, InstallProgress, MachineInfo } from "../../shared/api";
import { errText, esc, html, ICON } from "../dom";
import { api, req, S } from "../store";
import { machineHeroes, type Machine } from "./first";
import { page, shell, type View } from "./view";

const keyGroups = (fp: string): string => (fp.match(/.{4}/g) || []).slice(0, 4).join(" ");

export function machinesView(): View {
  const el = page("machines", `<div class="left"></div><div class="right"></div>`);
  let sel: string | null = S.machine?.id ?? null;
  let detail: Machine | null = null, detailErr = "";
  const lan = { host: "", port: "7443", code: ["", "", ""], busy: false, error: "" };
  const ssh = { target: "", args: "", busy: false, error: "", steps: [] as InstallProgress[] };
  let localBusy = false, localErr = "";
  let pairing = false;
  let found: FoundManager[] = [], searching = false, searchErr = "";

  const local = (): MachineInfo | undefined => S.machines.find((m) => m.kind === "local");

  function drawLeft(): void {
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
    searching = true; drawLeft();
    try { found = await api.machines.discover(); searchErr = ""; } catch (e) { searchErr = errText(e); }
    searching = false; drawLeft();
  }

  function drawRight(): void {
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

  function draw(): void { drawLeft(); drawRight(); }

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
    if (fd) { pairing = true; sel = null; lan.host = fd.host; lan.port = String(fd.port); draw(); return; }
    if (t.closest("[data-pairlan]")) { pairing = true; sel = null; lan.host = ""; lan.port = "7443"; draw(); return; }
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
      lan.busy = true; lan.error = ""; drawRight();
      void api.pair.lan(lan.host.trim(), Number(lan.port) || 7443, lan.code.join("").toUpperCase())
        .then(paired, (x) => { lan.error = errText(x); }).finally(() => { lan.busy = false; draw(); });
      return;
    }
    if (t.closest("[data-install]")) {
      if (!ssh.target.trim()) { ssh.error = "Type the box as user@host, or a Host from your ssh config."; drawLeft(); return; }
      ssh.busy = true; ssh.error = ""; ssh.steps = []; drawLeft();
      const args = ssh.args.trim() ? ssh.args.trim().split(/\s+/) : [];
      // each step reports when it starts and again with its output when it ends: keep one row per step
      void api.pair.ssh(ssh.target.trim(), args, (p) => { if (ssh.steps.at(-1)?.step === p.step) ssh.steps[ssh.steps.length - 1] = p; else ssh.steps.push(p); drawLeft(); })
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
      lan.code[Number(t.dataset.code)] = t.value.toUpperCase();
      if (t.value.length === 3) (t.nextElementSibling as HTMLInputElement | null)?.focus();
    }
  });
  if (sel === S.machine?.id) void loadDetail();
  draw();
  void search();
  return { el, update: (why) => { if (why === "server") drawRight(); } };
}
