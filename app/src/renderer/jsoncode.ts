// The config editor's JSON: a checker that says where a syntax error is (offset, line, a short reason) and where each value
// sits by JSON pointer (to jump to a server-side problem), and a light highlighter. Whole-line // comments are allowed,
// as Basalt reads them.
import { esc } from "./dom";

export interface SyntaxProblem { pos: number; line: number; message: string }
export interface Parsed { error: SyntaxProblem | null; at: Map<string, number> }

const lineOf = (text: string, pos: number): number => text.slice(0, pos).split("\n").length;

/** Check `text`; on success `at` maps every JSON pointer to its value's offset (its key's, for a member). */
export function checkJson(text: string): Parsed {
  const at = new Map<string, number>();
  let i = 0;
  class Stop extends Error { constructor(public pos: number, msg: string) { super(msg); } }
  const fail = (msg: string, pos = i): never => { throw new Stop(Math.min(pos, text.length), msg); };
  const ws = (): void => {
    for (;;) {
      while (i < text.length && " \t\r\n".includes(text[i])) i++;
      // a whole-line comment: only spaces before it on its line
      if (text.startsWith("//", i) && /^[ \t]*$/.test(text.slice(text.lastIndexOf("\n", i - 1) + 1, i))) { while (i < text.length && text[i] !== "\n") i++; continue; }
      return;
    }
  };
  const near = (): string => (i >= text.length ? "end of file" : text[i] === "\n" ? "line end" : `“${text[i]}”`);
  const str = (): void => {
    const from = i++;
    while (i < text.length && text[i] !== '"') {
      if (text[i] === "\n") fail("This string is not closed", from);
      if (text[i] === "\\") { i++; if (!'"\\/bfnrtu'.includes(text[i] ?? "")) fail("Unknown escape in a string"); }
      i++;
    }
    if (i >= text.length) fail("This string is not closed", from);
    i++;
  };
  const value = (ptr: string): void => {
    ws();
    at.set(ptr, i);
    const c = text[i];
    if (c === "{") {
      i++; ws();
      if (text[i] === "}") { i++; return; }
      for (;;) {
        ws();
        if (text[i] !== '"') fail(text[i] === "}" ? "Trailing comma before }" : `Expected a key in quotes, found ${near()}`);
        const k0 = i; str();
        const key = JSON.parse(text.slice(k0, i)) as string;
        ws();
        if (text[i] !== ":") fail(`Expected : after the key, found ${near()}`);
        i++;
        const p = `${ptr}/${key.replace(/~/g, "~0").replace(/\//g, "~1")}`;
        value(p); at.set(p, k0);
        ws();
        if (text[i] === ",") { i++; continue; }
        if (text[i] === "}") { i++; return; }
        fail(text[i] === '"' ? "Missing comma" : `Expected , or } but found ${near()}`);
      }
    }
    if (c === "[") {
      i++; ws();
      if (text[i] === "]") { i++; return; }
      for (let n = 0; ; n++) {
        ws();
        if (text[i] === "]") fail("Trailing comma before ]");
        value(`${ptr}/${n}`); ws();
        if (text[i] === ",") { i++; continue; }
        if (text[i] === "]") { i++; return; }
        fail(`Expected , or ] but found ${near()}`);
      }
    }
    if (c === '"') { str(); return; }
    const m = /^(-?(0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?|true|false|null)/.exec(text.slice(i, i + 64));
    if (m) { i += m[0].length; return; }
    fail(i >= text.length ? "The file ends too early" : `Expected a value, found ${near()}`);
  };
  try {
    value("");
    ws();
    if (i < text.length) fail(`Unexpected ${near()} after the end`);
    return { error: null, at };
  } catch (e) {
    if (!(e instanceof Stop)) throw e;
    return { error: { pos: e.pos, line: lineOf(text, e.pos), message: e.message }, at };
  }
}

/** The line of a JSON pointer's value, or 0. */
export function pointerLine(text: string, at: Map<string, number>, ptr: string): number {
  for (let p = ptr; ; p = p.slice(0, p.lastIndexOf("/"))) {
    const pos = at.get(p);
    if (pos !== undefined) return lineOf(text, pos);
    if (!p) return 0;
  }
}

/** The text as highlighted HTML: keys, strings, numbers and words, with the character at `err` underlined. */
export function highlight(text: string, err = -1): string {
  const re = /("(?:[^"\\\n]|\\.)*"?)(\s*:)?|(-?\d[\d.eE+-]*)|\b(true|false|null)\b|^([ \t]*\/\/.*)$/gm;
  let out = "", last = 0;
  const plain = (a: number, b: number): string => {
    if (err < a || err >= b) return esc(text.slice(a, b));
    const ch = text[err] === "\n" || err >= text.length ? " " : text[err];
    return esc(text.slice(a, err)) + `<u class="synerr">${esc(ch)}</u>` + esc(text.slice(err + (text[err] === "\n" ? 0 : 1), b)) + (text[err] === "\n" ? "\n" : "");
  };
  const span = (cls: string, a: number, b: number): string => `<span class="${cls}">${plain(a, b)}</span>`;
  for (const m of text.matchAll(re)) {
    const a = m.index ?? 0;
    out += plain(last, a);
    if (m[1] !== undefined) out += span(m[2] ? "k" : "s", a, a + m[1].length) + (m[2] ? plain(a + m[1].length, a + m[0].length) : "");
    else out += span(m[3] ? "n" : m[4] ? "w" : "c", a, a + m[0].length);
    last = a + m[0].length;
  }
  out += plain(last, text.length);
  if (err >= text.length) out += `<u class="synerr"> </u>`;
  return out + "\n";
}
