// Adding a server: the PCs announcing Basalt on the network (paired by the code they show), one by address, or a PC
// without Basalt yet, set up over SSH (which pairs inside the session). The first screen on a computer without a GPU,
// and "Add a server" in the server menu.
import type { FoundManager, InstallProgress, MachineInfo } from "../../shared/api";
import { FIRST_STEPS } from "../../shared/steps";
import { steps, type Steps } from "../steps";
import { errText, esc, hexLoad, html } from "../dom";
import { api, S } from "../store";
import { parseCode, wholeCode } from "../code";
import { page, shell, type View } from "./view";

export function machinesView(): View {
  const el = page("machines onb", `<div class="obin"></div>`);
  const lan = { host: "", port: "7443", name: "", fromAddr: false, code: ["", "", ""], busy: false, error: "", done: null as MachineInfo | null };
  const ssh = { target: "", host: "", user: "", args: "", busy: false, error: "", reports: [] as InstallProgress[], editing: false, done: null as MachineInfo | null, going: false, list: null as Steps | null };
  let found: FoundManager[] = [], searching = false, searchErr = "";
  // from the server menu, Back returns to the app; from the welcome, to the welcome
  let from: "add" | "first" | "" = "";
  let obStep: "list" | "addr" | "pair" | "paired" | "ssh" = "list";

  async function search(): Promise<void> {
    searching = true; draw();
    try { found = await api.machines.discover(); searchErr = ""; } catch (e) { searchErr = errText(e); }
    searching = false; draw();
  }

  
  const gpuLine = (f: FoundManager): string => [f.gpus.length ? f.gpus.join(" and ") : "", f.host].filter(Boolean).join(" · ");
  const row = (attrs: string, nm: string, fx: string, mono = false): string =>
    `<button type="button" class="row" ${attrs}><div><b>${esc(nm)}</b><span${mono ? ' class="mono"' : ""}>${esc(fx)}</span></div><div class="go">→</div></button>`;
  const err = (): string => (lan.error ? `<p class="err">${esc(lan.error)}</p>` : "");

  /** The remote path as onboarding: the PC with the GPU on the network, its code, an address, or an SSH install. */
  function drawOb(): void {
    const mac = api.window.platform === "darwin";
    const back = from ? `<button type="button" class="quiet" data-obback="${from}">Back</button>` : "";
    let h = "";
    if (obStep === "list") {
      const paired = S.machines.filter((m) => m.kind !== "local");
      const fresh = found.filter((f) => !paired.some((m) => m.fingerprint === f.fingerprint));
      const status = searching ? "Looking for PCs on your network." : searchErr ? `Could not look: ${searchErr}` : fresh.length ? "" : "No PC with Basalt found on your network yet.";
      h = `<section class="screen"><h1>Connect to the PC with your NVIDIA GPU.</h1>`
        + `<p class="lede">Basalt runs on NVIDIA GPUs, so this ${mac ? "Mac" : "PC"} drives one on your network. Pick it below.</p>`
        + `<p class="label">On your network</p><div class="rows">`
        + paired.map((m) => row(`data-use="${esc(m.id)}"`, m.name, `Paired · ${m.kind === "ssh" ? `ssh ${m.sshTarget}` : `${m.host}`}`)).join("")
        + fresh.map((f) => row(`data-found="${esc(f.fingerprint)}"`, f.name, gpuLine(f))).join("")
        + row("data-obssh", "A PC without Basalt yet", "Set it up over SSH with your keys")
        + `</div>${status ? `<p class="note">${esc(status)}</p>` : ""}`
        + `<div class="links"><button type="button" class="quiet" data-addr>Connect by address</button>${searching ? "" : `<button type="button" class="quiet" data-search>Look again</button>`}${back}</div></section>`;
    } else if (obStep === "addr") {
      h = `<section class="screen"><h1>Connect by address.</h1><p class="lede">For a PC that isn't on this network, or doesn't show up.</p>`
        + `<div class="field"><label for="o-host">Address</label><input id="o-host" class="mono" data-host placeholder="192.168.1.40 or server.local" value="${esc(lan.host)}" spellcheck="false" autocomplete="off"></div>`
        + `${err()}<div class="actions"><button type="button" class="btn primary" data-addrgo>Continue</button><button type="button" class="quiet" data-obback="list">Back</button></div></section>`;
    } else if (obStep === "pair") {
      const who = lan.name || lan.host;
      h = `<section class="screen"><h1>Enter the code from ${esc(who)}.</h1>`
        + `<p class="lede">On that PC, run <code>basalt-manager pair</code> and type the code it prints. Or pair over SSH, which needs no code.</p>`
        + `<div class="paircode">${[0, 1, 2].map((i) => `<input data-code="${i}" maxlength="3" value="${esc(lan.code[i])}" autocapitalize="characters" autocomplete="off" spellcheck="false" aria-label="Code, part ${i + 1} of 3">`).join("<i>–</i>")}</div>`
        + `${err()}<div class="actions"><button type="button" class="btn primary" data-pair ${lan.busy ? "disabled" : ""}>${lan.busy ? `${hexLoad(13)}Connecting` : "Connect"}</button><button type="button" class="quiet" data-obback="${lan.fromAddr ? "addr" : "list"}">Back</button></div></section>`;
    } else if (obStep === "paired" && lan.done) {
      // pairing is over: it stays on screen until Continue, so nothing moves on by itself
      h = `<section class="screen"><h1>Paired with ${esc(`\u201c${lan.done.name}\u201d`)}.</h1>`
        + `<p class="lede">This ${mac ? "Mac" : "PC"} and ${esc(`\u201c${lan.done.name}\u201d`)} trust each other now. Next, Basalt checks what that PC can run.</p>`
        + `${err()}<div class="actions"><button type="button" class="btn primary" data-pairgo ${lan.busy ? "disabled" : ""}>${lan.busy ? `${hexLoad(13)}Opening` : "Continue"}</button></div></section>`;
    } else {
      // the SSH screen is drawn once; the install then updates its own rows, button and message in place (syncSsh)
      if (el.querySelector("[data-sshscreen]")) { syncSsh(); return; }
      h = `<section class="screen" data-sshscreen><h1 data-sshh1>Set up Basalt on a PC over SSH.</h1>`
        + `<p class="lede" data-sshlede>Basalt signs in with your SSH keys, installs itself on the PC and pairs with this ${mac ? "Mac" : "PC"}. No code needed.</p>`
        + `<div data-sshfields><div class="field"><label for="o-user">User</label><input id="o-user" class="mono" data-sshuser placeholder="admin" value="${esc(ssh.user)}" spellcheck="false" autocomplete="off"></div>`
        + `<div class="field"><label for="o-ssh">Host</label><input id="o-ssh" class="mono" data-sshhost placeholder="server.local" value="${esc(ssh.host)}" spellcheck="false" autocomplete="off"></div>`
        + `<div class="field"><label for="o-opts">SSH options, if you need any</label><input id="o-opts" class="mono" data-sshargs placeholder="-p 2222 -i ~/.ssh/server" value="${esc(ssh.args)}" spellcheck="false" autocomplete="off"></div></div>`
        + `<ol class="steps" data-steps aria-live="polite" hidden></ol><p class="err" data-ssherr hidden></p>`
        + `<div class="actions"><button type="button" class="btn primary" data-install></button><button type="button" class="btn primary" data-sshgo hidden></button><button type="button" class="quiet" data-sshedit hidden>Change the address</button><button type="button" class="quiet" data-obback="list" data-sshback>Back</button></div></section>`;
    }
    html(el.querySelector(".obin") as HTMLElement, h);
    const first: HTMLElement | null | undefined = obStep === "paired" ? el.querySelector<HTMLElement>("[data-pairgo]") : obStep === "pair" ? [...el.querySelectorAll<HTMLInputElement>("[data-code]")].find((b) => b.value.length < 3) : el.querySelector<HTMLInputElement>(obStep === "ssh" ? "[data-sshuser]" : "[data-host]");
    if (obStep === "ssh") {
      ssh.list = steps(el.querySelector<HTMLElement>("[data-steps]")!, FIRST_STEPS);
      ssh.reports.forEach((p) => ssh.list!.report(p));
      if (!ssh.busy && ssh.error) ssh.list.fail();
      syncSsh();
    }
    if (first && !lan.busy && !ssh.busy) first.focus();
  }

  /** Bring the SSH screen's busy state, steps and error up to date without redrawing it. */
  function syncSsh(): void {
    const q = <T extends HTMLElement>(sel: string): T => el.querySelector<T>(sel)!;
    const btn = q<HTMLButtonElement>("[data-install]");
    // a run in view (going or stopped) takes the room of the fields, so the steps fit the window without scrolling
    const ran = ssh.reports.length > 0 && !ssh.editing;
    const done = !!ssh.done;
    const stopped = ran && !ssh.busy && !!ssh.error && !done;
    const label = ssh.busy ? `${hexLoad(13)}Installing` : stopped ? "Try again" : "Install and connect";
    if (btn.dataset.label !== label) { btn.innerHTML = label; btn.dataset.label = label; }
    btn.disabled = ssh.busy;
    btn.hidden = done;
    q("[data-sshfields]").hidden = ran || ssh.busy || done;
    q("[data-steps]").hidden = !ran && !ssh.busy && !done;
    q("[data-sshedit]").hidden = !stopped;
    q("[data-sshback]").hidden = done;
    // the run is over and well: the list keeps every check and output, and Continue is the only way on
    const go = q<HTMLButtonElement>("[data-sshgo]");
    const was = go.hidden;
    go.hidden = !done;
    const golabel = ssh.going ? `${hexLoad(13)}Opening` : "Continue";
    if (go.dataset.label !== golabel) { go.innerHTML = golabel; go.dataset.label = golabel; }
    go.disabled = ssh.going;
    const where = ssh.done ? `\u201c${ssh.done.name}\u201d` : "";
    const h1 = done ? "Basalt is installed." : "Set up Basalt on a PC over SSH.";
    const lede = done ? `Basalt is installed on ${where} and paired with this ${api.window.platform === "darwin" ? "Mac" : "PC"}.`
      : `Basalt signs in with your SSH keys, installs itself on the PC and pairs with this ${api.window.platform === "darwin" ? "Mac" : "PC"}. No code needed.`;
    if (q("[data-sshh1]").textContent !== h1) q("[data-sshh1]").textContent = h1;
    if (q("[data-sshlede]").textContent !== lede) q("[data-sshlede]").textContent = lede;
    if (done && was) go.focus();
    const e = q("[data-ssherr]");
    e.hidden = !ssh.error;
    if (e.textContent !== ssh.error) e.textContent = ssh.error;
  }

  function draw(): void { drawOb(); }

  async function paired(m: MachineInfo): Promise<void> {
    await shell.loadMachines();
    await shell.selectMachine(m.id);
  }

  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    if (t.closest("[data-search]")) { void search(); return; }
    const fd = found.find((f) => f.fingerprint === t.closest<HTMLElement>("[data-found]")?.dataset.found);
    if (fd) { obStep = "pair"; lan.host = fd.host; lan.port = String(fd.port); lan.name = fd.name; lan.fromAddr = false; lan.code = ["", "", ""]; lan.error = ""; draw(); return; }
    if (t.closest("[data-obssh]")) { obStep = "ssh"; ssh.error = ""; ssh.done = null; draw(); return; }
    if (t.closest("[data-addr]")) { obStep = "addr"; lan.host = ""; lan.port = "7443"; lan.name = ""; lan.error = ""; draw(); return; }
    if (t.closest("[data-addrgo]")) {
      const at = /^(.+):(\d{1,5})$/.exec(lan.host.trim());
      if (!lan.host.trim()) { lan.error = "Type the PC's address."; draw(); return; }
      if (at) { lan.host = at[1]; lan.port = at[2]; }
      obStep = "pair"; lan.name = ""; lan.fromAddr = true; lan.code = ["", "", ""]; lan.error = ""; draw(); return;
    }
    const bk = t.closest<HTMLElement>("[data-obback]");
    if (bk) {
      const to = bk.dataset.obback as string;
      if (to === "first") shell.go("first"); else if (to === "add") shell.go("chat"); else { obStep = to as typeof obStep; lan.error = ""; draw(); }
      return;
    }
    const use = t.closest<HTMLElement>("[data-use]");
    if (use) { void shell.selectMachine(use.dataset.use as string).catch((x) => shell.toast(errText(x))); return; }
    if (t.closest("[data-pair]")) {
      const whole = wholeCode(lan.code);
      if (!whole) { lan.error = "The code has nine letters and digits, in three groups."; draw(); return; }
      lan.busy = true; lan.error = ""; draw();
      void api.pair.lan(lan.host.trim(), Number(lan.port) || 7443, whole)
        .then((m) => { lan.done = m; obStep = "paired"; }, (x) => { lan.error = errText(x); }).finally(() => { lan.busy = false; draw(); });
      return;
    }
    if (t.closest("[data-pairgo]") && lan.done) {
      lan.busy = true; lan.error = ""; draw();
      void paired(lan.done).catch((x) => { lan.error = errText(x); }).finally(() => { lan.busy = false; draw(); });
      return;
    }
    if (t.closest("[data-sshgo]") && ssh.done) {
      ssh.going = true; ssh.error = ""; syncSsh();
      void paired(ssh.done).catch((x) => { ssh.error = errText(x); }).finally(() => { ssh.going = false; if (obStep === "ssh") syncSsh(); });
      return;
    }
    if (t.closest("[data-sshedit]")) { ssh.editing = true; syncSsh(); el.querySelector<HTMLInputElement>("[data-sshhost]")?.focus(); return; }
    if (t.closest("[data-install]")) {
      ssh.target = ssh.user.trim() ? `${ssh.user.trim()}@${ssh.host.trim()}` : ssh.host.trim();
      if (!ssh.host.trim()) { ssh.error = "Type the PC's host, such as server.local."; syncSsh(); return; }
      ssh.busy = true; ssh.editing = false; ssh.error = ""; ssh.done = null; ssh.reports = []; ssh.list?.clear(); syncSsh();
      const args = ssh.args.trim() ? ssh.args.trim().split(/\s+/) : [];
      // each step reports when it starts and again when it ends: the list moves that step's row, nothing is redrawn
      void api.pair.ssh(ssh.target.trim(), args, (p) => { ssh.reports.push(p); ssh.list?.report(p); })
        .then((m) => { ssh.list?.finish(); ssh.done = m; }, (x) => { ssh.error = errText(x); ssh.list?.fail(); }).finally(() => { ssh.busy = false; if (obStep === "ssh") syncSsh(); });
    }
  });
  el.addEventListener("input", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.dataset.sshhost !== undefined) {
      // "admin@server.local" in the host field fills the user too, as ssh reads it
      const at = t.value.lastIndexOf("@");
      if (at > 0) {
        ssh.user = t.value.slice(0, at);
        ssh.host = t.value.slice(at + 1);
        t.value = ssh.host;
        const u = el.querySelector<HTMLInputElement>("[data-sshuser]");
        if (u) u.value = ssh.user;
      } else ssh.host = t.value;
    }
    if (t.dataset.sshuser !== undefined) ssh.user = t.value;
    if (t.dataset.sshargs !== undefined) ssh.args = t.value;
    if (t.dataset.host !== undefined) lan.host = t.value;
    if (t.dataset.port !== undefined) lan.port = t.value;
    if (t.dataset.code !== undefined) {
      const i = Number(t.dataset.code);
      const v = t.value.replace(/[^a-zA-Z0-9]/g, "").toUpperCase();
      // more than a box holds arrives by autofill or a drop: it is a whole code
      if (v.length > 3) { fillCode(v); return; }
      t.value = v; lan.code[i] = v;
      if (v.length === 3) (t.nextElementSibling?.nextElementSibling as HTMLInputElement | null)?.focus() ?? el.querySelector<HTMLElement>("[data-pair]")?.focus();
    }
  });
  /** Put a code into the three boxes, then focus Connect when it is whole, else the first box that is not full. */
  function fillCode(text: string): void {
    const parts = parseCode(text);
    const boxes = [...el.querySelectorAll<HTMLInputElement>("[data-code]")];
    parts.forEach((p, k) => { lan.code[k] = p; if (boxes[k]) boxes[k].value = p; });
    if (wholeCode(lan.code)) el.querySelector<HTMLElement>("[data-pair]")?.focus();
    else (boxes.find((b) => b.value.length < 3) ?? boxes[2])?.focus();
  }
  // a paste anywhere in the code fills all three boxes, whatever the separators; maxlength never sees it
  el.addEventListener("paste", (e) => {
    if (!(e.target as HTMLElement).matches("[data-code]")) return;
    e.preventDefault();
    fillCode(e.clipboardData?.getData("text") ?? "");
  });
  el.addEventListener("keydown", (e) => {
    const t = e.target as HTMLInputElement;
    if (!t.matches("input")) return;
    if (e.key === "Backspace" && t.dataset.code !== undefined && !t.value) ((t.previousElementSibling?.previousElementSibling) as HTMLInputElement | null)?.focus();
    if (e.key !== "Enter") return;
    if (t.dataset.code !== undefined) el.querySelector<HTMLElement>("[data-pair]:not([disabled])")?.click();
    else el.querySelector<HTMLElement>("[data-addrgo], [data-install]:not([disabled])")?.click();
  });
  draw();
  void search();
  return {
    el,
    mount: (arg) => {
      // "add" from the server menu, "remote" from the welcome's "Use a GPU on another machine"
      from = arg === "add" ? "add" : S.machine ? "first" : "";
      obStep = "list"; lan.done = null; ssh.done = null;
      document.body.classList.add("onboarding");
      draw();
    },
    unmount: () => { document.body.classList.remove("onboarding"); },
    update: () => {} };
}
