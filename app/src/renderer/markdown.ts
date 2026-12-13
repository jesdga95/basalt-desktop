// Model text to markup: marked with raw HTML shown as text, links only http(s), images as their alt text, headings as one
// bold line, code blocks in a frame with Copy (a model entry also saves to the config, through its diff).
import { Marked, type Tokens } from "marked";
import { esc } from "./dom";
import { modelEntry } from "./entry";

const md = new Marked({ gfm: true, breaks: true, async: false });
md.use({
  renderer: {
    html: (tok: Tokens.HTML | Tokens.Tag) => esc(tok.text),
    image: (tok: Tokens.Image) => esc(tok.text || ""),
    heading(tok: Tokens.Heading) { return `<p><strong>${this.parser.parseInline(tok.tokens)}</strong></p>`; },
    link(tok: Tokens.Link) {
      const text = this.parser.parseInline(tok.tokens);
      return /^https?:\/\//i.test(tok.href) ? `<a href="${esc(tok.href)}" data-ext>${text}</a>` : text;
    },
    code(tok: Tokens.Code) {
      const lang = (tok.lang || "").split(/\s/)[0];
      // a model entry saves to the config through its diff; a whole config goes into the editor, for the user to save
      const entry = wholeConfig(tok.text) ? `<button type="button" class="btn primary" data-cfgall>Use in the editor</button>`
        : modelEntry(tok.text) ? `<button type="button" class="btn primary" data-entry>Save to config</button>` : "";
      // a diff or patch draws its added and removed lines in colour; Copy still takes the plain text
      const diff = lang === "diff" || lang === "patch";
      const body = diff ? tok.text.split("\n").map((l) => `<span${l.startsWith("+") ? ' class="a"' : l.startsWith("-") ? ' class="d"' : l.startsWith("@@") ? ' class="h"' : ""}>${esc(l)}</span>`).join("\n") : esc(tok.text);
      return `<div class="cfg"><pre data-raw="${esc(tok.text)}"><code>${body}</code></pre><div><span>${esc(lang)}</span><button type="button" class="btn" data-copy>Copy</button>${entry}</div></div>`;
    },
  },
});

/** A code block that is a whole basalt_config.json: an object with a models list. */
export function wholeConfig(code: string): boolean {
  try { const v = JSON.parse(code); return !!v && typeof v === "object" && !Array.isArray(v) && Array.isArray(v.models); } catch { return false; }
}

export const render = (src: string): string => md.parse(String(src ?? "").replace(/\r\n?/g, "\n")) as string;

/** A reply's thinking and its answer: the stream's reasoning, else a leading <think> block in the text. */
export function split(reasoning: string, content: string): { think: string; body: string; closed: boolean } {
  let think = reasoning || "", body = content || "", closed = true;
  const open = /^\s*<think>/.exec(body);
  if (open && !think) {
    const end = body.indexOf("</think>");
    closed = end >= 0;
    think = body.slice(open[0].length, closed ? end : body.length).trim();
    body = closed ? body.slice(end + 8).replace(/^\s+/, "") : "";
  } else if (think) closed = !!body;
  return { think, body, closed };
}
