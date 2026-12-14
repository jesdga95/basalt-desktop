// Agent settings: how the agent works in a chat's folder, in the standard dialog shell. The values are the agent's own (it
// keeps them for the whole app, not per server) and are edited in their rows (inline.ts); each change is saved at once.
// Approval mode stays in the composer. The commands allowed always in each folder are listed here to take back.
import type { ChatFolder } from "../shared/api";
import { esc, ic } from "./dom";
import { formOver, panelDialog } from "./dialog";
import { choiceRow, numberRow, switchRow, type InlineRow } from "./inline";
import { api } from "./store";
import { shell } from "./views/view";

/** The settings as the agent serves them (agent/src/settings.rs). */
export interface AgentSettings {
  tool_rounds: number; command_timeout_s: number; command_output_kb: number;
  subagents: boolean; subagents_edit: boolean; subagent_rounds: number;
  system_prompt: string; read_agents_md: boolean;
}

export const TIMEOUTS = [
  { value: "60", label: "1 min" }, { value: "300", label: "5 min" }, { value: "600", label: "10 min" },
  { value: "1800", label: "30 min" }, { value: "3600", label: "1 hour" }, { value: "0", label: "No limit" },
];
export const OUTPUTS = ["4", "16", "64", "256"].map((v) => ({ value: v, label: `${v} KB` }));
const ROUNDS = { min: 0, max: 10_000 };

const PROMPT_HINT = "Added to the agent's prompt in every chat";
/** The system prompt row's hint: what it holds, in its first line. */
export const promptHint = (text: string): string => {
  const line = text.trim().split("\n")[0] ?? "";
  return line ? `${PROMPT_HINT}: ${line.length > 48 ? `${line.slice(0, 47)}...` : line}` : PROMPT_HINT;
};

type Folder = ChatFolder & { allow?: string[] };

const patch = (change: Partial<AgentSettings>): Promise<AgentSettings> => api.agent.request("PATCH", "/a/v1/settings", change) as Promise<AgentSettings>;

/** Open the dialog. */
export async function openAgentSettings(): Promise<void> {
  let st: AgentSettings, folders: Folder[];
  try {
    [st, folders] = await Promise.all([
      api.agent.request("GET", "/a/v1/settings") as Promise<AgentSettings>,
      (api.agent.request("GET", "/a/v1/folders") as Promise<{ folders: Folder[] }>).then((r) => r.folders),
    ]);
  } catch (e) {
    shell.toast((e as Error).message);
    return;
  }
  await panelDialog<null>({
    label: "Agent settings", cls: "dlg wide", key: "agentsettings",
    // Escape closes an open dropdown first, then the dialog
    escape: () => {
      const open = document.querySelector<HTMLElement>(".dlg.wide .dd .ms-menu:not([hidden])");
      if (!open) return false;
      open.closest(".dd")?.querySelector<HTMLElement>(".ms-fld")?.click();
      return true;
    },
    build(card, done) {
      card.innerHTML = `<div class="dlg-h"><b id="as-t">Agent settings</b><button type="button" class="icon" data-x aria-label="Close">${ic("x")}</button></div>`
        + `<p>How the agent works in your folders. Stop always ends a turn and anything it is running.</p><div class="dlg-body"></div>`;
      card.setAttribute("aria-labelledby", "as-t");
      const body = card.querySelector(".dlg-body") as HTMLElement;
      const section = (title: string, rows: HTMLElement[]): HTMLElement => {
        const list = document.createElement("div");
        list.className = "list";
        list.append(...rows);
        body.insertAdjacentHTML("beforeend", `<p class="h2">${esc(title)}</p>`);
        body.append(list);
        return list;
      };
      const num = (title: string, hint: string, key: "tool_rounds" | "subagent_rounds"): InlineRow<number> =>
        numberRow({ title, hint, value: st[key], spec: ROUNDS, attr: `data-as="${key}"`, save: async (v) => { st = await patch({ [key]: v }); } });
      const on = (title: string, hint: string, key: "subagents" | "subagents_edit" | "read_agents_md"): InlineRow<boolean> =>
        switchRow({ title, hint, on: st[key], attr: `data-as="${key}"`, save: async (v) => { st = await patch({ [key]: v }); } });

      section("Limits", [
        num("Tool rounds", "Per message. 0 is no limit.", "tool_rounds").el,
        choiceRow({ title: "Command timeout", hint: "A command running longer is ended, with everything it started", options: TIMEOUTS, value: String(st.command_timeout_s), attr: 'data-as="command_timeout_s"',
          save: async (v) => { st = await patch({ command_timeout_s: Number(v) }); } }).el,
        choiceRow({ title: "Command output", hint: "How much of each command's output the model reads", options: OUTPUTS, value: String(st.command_output_kb), attr: 'data-as="command_output_kb"',
          save: async (v) => { st = await patch({ command_output_kb: Number(v) }); } }).el,
      ]);
      section("Subagents", [
        on("Use subagents", "The agent can hand a task to a subagent and waits for its result", "subagents").el,
        on("Subagents can edit", "Write files and run commands, with the same approvals as the chat", "subagents_edit").el,
        num("Subagent rounds", "Per task. 0 is no limit.", "subagent_rounds").el,
      ]);

      // the system prompt is several lines: its row opens the text dialog
      const prompt = document.createElement("div");
      prompt.className = "mrow two";
      prompt.innerHTML = `<div><b>System prompt</b><span class="inl-hint"></span></div><div class="inl-side"><button type="button" class="btn" data-as="system_prompt">Edit</button></div>`;
      const phint = prompt.querySelector(".inl-hint") as HTMLElement;
      phint.textContent = promptHint(st.system_prompt);
      prompt.querySelector("button")?.addEventListener("click", () => {
        void formOver({ title: "System prompt", text: "Added to the agent's prompt in every chat, and to its subagents'.", yes: "Save",
          fields: [{ name: "prompt", label: "Prompt", value: st.system_prompt, multiline: true }] }).then(async (v) => {
          if (!v || v.prompt === st.system_prompt.trim()) return;
          try { st = await patch({ system_prompt: v.prompt }); phint.textContent = promptHint(st.system_prompt); } catch (e) { shell.toast((e as Error).message); }
        });
      });
      section("Instructions", [
        prompt,
        on("Read AGENTS.md", "Loads the folder's AGENTS.md into the chat's context at the start, if present", "read_agents_md").el,
      ]);

      // commands allowed always, per folder, to take back
      const allowed = document.createElement("div");
      allowed.className = "list";
      const drawAllowed = (): void => {
        const rows = folders.flatMap((f) => (f.allow ?? []).map((p) => ({ f, p })));
        allowed.innerHTML = rows.length
          ? rows.map((r, i) => `<div class="mrow two"><div><b class="mono">${esc(r.p)}</b><span title="${esc(r.f.path)}">${esc(r.f.name)}</span></div><div class="inl-side"><button type="button" class="btn bare" data-unallow="${i}">Remove</button></div></div>`).join("")
          : `<div class="mrow two"><div><span>None yet. "Allow always" on a command's card adds it here.</span></div></div>`;
        allowed.dataset.rows = JSON.stringify(rows.map((r) => [r.f.id, r.p]));
      };
      drawAllowed();
      body.insertAdjacentHTML("beforeend", `<p class="h2">Allowed commands</p>`);
      body.append(allowed);
      allowed.addEventListener("click", (e) => {
        const b = (e.target as HTMLElement).closest<HTMLButtonElement>("[data-unallow]");
        if (!b) return;
        const [id, prefix] = (JSON.parse(allowed.dataset.rows as string) as [string, string][])[Number(b.dataset.unallow)];
        b.disabled = true;
        void api.agent.request("DELETE", `/a/v1/folders/${id}/allow`, { prefix }).then(() => {
          const f = folders.find((x) => x.id === id);
          if (f) f.allow = (f.allow ?? []).filter((p) => p !== prefix);
          drawAllowed();
        }, (x: Error) => { b.disabled = false; shell.toast(x.message); });
      });
      card.querySelector("[data-x]")?.addEventListener("click", () => done(null));
    },
  });
}
