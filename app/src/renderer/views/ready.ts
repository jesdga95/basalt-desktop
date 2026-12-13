// The first launch's first screen, before the welcome: "Getting everything ready" while Salty's model downloads
// (checked and resumable). It moves on by itself when the files are in; a failure says so in a sentence, with Try
// again, which keeps the finished bytes. On later launches the files are found checked and this never shows.
import type { SaltyStatus } from "../../shared/api";
import { esc } from "../dom";
import { api } from "../store";
import { timeLeft } from "./first";
import { page, type View } from "./view";

/** "0.60 of 1.10 GB". */
export const gbOf = (done: number, total: number): string => `${(done / 1e9).toFixed(2)} of ${(total / 1e9).toFixed(2)} GB`;

export function readyView(done: () => void): View {
  const el = page("onb", `<section class="screen"></section>`);
  let st: SaltyStatus = { state: "checking", done: 0, total: 0, error: "" };
  let timer = 0;

  function draw(): void {
    const s = el.querySelector(".screen") as HTMLElement;
    if (st.state === "offline") {
      s.innerHTML = `<h1>Connect to the internet to finish setting up.</h1><p class="lede">Basalt needs to download one more piece before it starts. What is already downloaded is kept.</p><div class="actions"><button type="button" class="btn primary" data-retry>Try again</button></div>`;
      return;
    }
    if (st.state === "failed") {
      s.innerHTML = `<h1>Getting everything ready.</h1><p class="lede">The download stopped before it finished. What is already downloaded is kept.</p><p class="err">${esc(st.error)}</p><div class="actions"><button type="button" class="btn primary" data-retry>Try again</button></div>`;
      return;
    }
    const pct = st.total ? (st.done / st.total) * 100 : 0;
    const left = st.rate ? timeLeft((st.total - st.done) / st.rate).replace(/ s left$/, " seconds left") : "";
    s.innerHTML = `<h1>Getting everything ready.</h1><p class="lede">Basalt is downloading Salty, who answers your questions about it. This happens once.</p>`
      + `<div class="parts"><div class="part"><span>Salty</span><em>${st.total ? esc(gbOf(st.done, st.total)) : "Checking"}</em><div class="track${st.total ? "" : " busy"}"><i style="width:${pct}%"></i></div></div></div>`
      + `<p class="note">${esc(left) || "&nbsp;"}</p>`;
  }

  async function poll(): Promise<void> {
    st = await api.salty.status();
    if (st.state === "ready") { done(); return; }
    draw();
    if (st.state === "checking" || st.state === "fetching") timer = window.setTimeout(() => void poll(), 500);
  }

  function retry(): void {
    st = { ...st, state: "checking" };
    draw();
    void api.salty.fetch();
    clearTimeout(timer);
    timer = window.setTimeout(() => void poll(), 300);
  }

  el.addEventListener("click", (e) => { if ((e.target as HTMLElement).closest("[data-retry]")) retry(); });
  return {
    el,
    mount: () => { document.body.classList.add("onboarding"); draw(); void poll(); },
    unmount: () => { clearTimeout(timer); document.body.classList.remove("onboarding"); },
    update: () => {},
  };
}
