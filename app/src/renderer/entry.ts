// Model entries in basalt_config.json: `{"models": [{"alias": ..., "model": ..., <keys>}]}`. Salty suggests changes as
// one entry; the config page applies it by alias, and the Models page adds a new entry for a pack.

export type Entry = Record<string, unknown> & { alias: string };
type Config = Record<string, unknown> & { models: Record<string, unknown>[] };

const isObject = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

/** The model entry a JSON snippet holds: one entry with an alias, or a config with exactly one entry. Else null. */
export function modelEntry(code: string): Entry | null {
  let v: unknown;
  try { v = JSON.parse(code.replace(/^\s*\/\/.*$/gm, "")); } catch { return null; }
  if (isObject(v) && Array.isArray(v.models) && v.models.length === 1) v = v.models[0];
  return isObject(v) && typeof v.alias === "string" && v.alias ? (v as Entry) : null;
}

/** The config file's text as an object; whole-line // comments are dropped. Throws with the parser's message. */
function parse(text: string): Config {
  const v: unknown = JSON.parse(text.replace(/^\s*\/\/.*$/gm, "") || "{}");
  if (!isObject(v)) throw new Error("The config file is not a JSON object.");
  return { ...v, models: Array.isArray(v.models) ? v.models.filter(isObject) : [] };
}

const print = (c: Config): string => `${JSON.stringify(c, null, 2)}\n`;

/** Apply an entry by alias: its keys replace the entry's, a null value removes the key; a new alias needs a model. */
export function applyEntry(text: string, entry: Entry): string {
  const c = parse(text);
  const at = c.models.findIndex((m) => m.alias === entry.alias);
  if (at < 0) {
    if (typeof entry.model !== "string") throw new Error(`The config has no model "${entry.alias}", and the suggestion names no model file to add.`);
    c.models.push(Object.fromEntries(Object.entries(entry).filter(([, v]) => v !== null)));
    return print(c);
  }
  const next: Record<string, unknown> = { ...c.models[at] };
  for (const [k, v] of Object.entries(entry)) { if (v === null) delete next[k]; else next[k] = v; }
  c.models[at] = next;
  return print(c);
}

/** Add a pack as a new entry, unless an entry already uses that file. */
export function addPack(text: string, pack: { model: string; alias: string }): string {
  const c = parse(text);
  if (!c.models.some((m) => m.model === pack.model)) c.models.push(pack);
  return print(c);
}

/** Set keys of the top-level `engine` block, which applies to every model; a null value removes the key. */
export function applyEngine(text: string, keys: Record<string, number | string | boolean | null>): string {
  const c = parse(text);
  const engine: Record<string, unknown> = isObject(c.engine) ? { ...c.engine } : {};
  for (const [k, v] of Object.entries(keys)) { if (v === null) delete engine[k]; else engine[k] = v; }
  const next: Config = { ...c };
  if (Object.keys(engine).length) next.engine = engine; else delete next.engine;
  return print(next);
}

/** A setting's value for every model: the top-level `engine` value, and the entries that set their own. */
export function engineSetting(text: string, key: string): { value: unknown; own: { alias: string; value: unknown }[] } {
  let c: Config;
  try { c = parse(text); } catch { return { value: undefined, own: [] }; }
  const own = c.models.filter((m) => key in m).map((m) => ({ alias: String(m.alias ?? m.model ?? ""), value: m[key] }));
  return { value: isObject(c.engine) ? c.engine[key] : undefined, own };
}

/** The aliases of the config's model entries, in order; none when the file does not parse. */
export function aliases(text: string): string[] {
  try { return parse(text).models.map((m) => String(m.alias ?? "")).filter(Boolean); } catch { return []; }
}

/** A key of the model entry with this alias, or undefined. */
export function entryValue(text: string, alias: string, key: string): unknown {
  try { return parse(text).models.find((m) => m.alias === alias)?.[key]; } catch { return undefined; }
}

/** The entry that loads this model file, or undefined (also when the file does not parse). */
export function entryFor(text: string, modelPath: string): Entry | undefined {
  try { return parse(text).models.find((m) => m.model === modelPath) as Entry | undefined; } catch { return undefined; }
}
