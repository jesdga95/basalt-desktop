// The KV cache formats a model offers. They are the engine's: a checked model's row in /v1/models (the state frame's
// `models`) carries `kv: { supported, default, experimental }`. A model that takes no --kv has no such field on its
// checked row; a row not checked yet, or an engine older than the field, has none either.
import type { Option } from "./dialog";
import type { StateFrame } from "./store";

export interface KvChoices { options: Option[]; /** the control is not shown: the model takes no --kv */ hidden: boolean }

/** The model's row in the frame, by the alias the engine names it with. */
export function modelRow(frame: StateFrame | null, alias: string): StateFrame | null {
  const rows = (Array.isArray(frame?.models) ? frame?.models : []) as StateFrame[];
  return rows.find((m) => String(m?.id).toLowerCase() === alias.toLowerCase()) ?? null;
}

/** The choices for a model's KV cache: Default first, named for what it is, then the supported formats; the formats
 * the engine calls experimental carry a note. With no `kv` on the row, the value the config sets (if any) and Default;
 * on a checked row, the control is hidden unless the config sets a value (so it can be cleared). */
export function kvChoices(row: StateFrame | null, current: string): KvChoices {
  const kv = row?.kv;
  const supported: string[] = Array.isArray(kv?.supported) ? kv.supported.map(String) : [];
  if (!supported.length) {
    const checked = !!row && row.status?.value !== "starting";
    const options: Option[] = [{ value: "", label: "Default" }];
    if (current) options.push({ value: current, label: current });
    return { options, hidden: checked && !kv && !current };
  }
  const exp = new Set<string>(Array.isArray(kv.experimental) ? kv.experimental.map(String) : []);
  const def = typeof kv.default === "string" && kv.default ? kv.default : "";
  const formats = supported.includes(current) || !current ? supported : [...supported, current];
  return {
    hidden: false,
    options: [
      { value: "", label: def ? `Default (${def})` : "Default" },
      ...formats.map((f) => ({ value: f, label: f, ...(exp.has(f) ? { note: "Experimental" } : {}) })),
    ],
  };
}
