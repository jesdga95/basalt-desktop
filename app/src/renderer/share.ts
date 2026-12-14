// Sharing the engine's API on the network (Settings > API): the URLs, the masked key and the client snippets, as pure
// functions of what the Manager's /m/v1/share route says.

export interface ShareAddress { address: string; kind: "lan" | "tailscale"; interface: string }
export interface Share {
  share_api: boolean; share_port: number; share_key: boolean;
  addresses: ShareAddress[]; models: string[];
  /** The engine's API key. */
  key: string;
}

export const MIN_PORT = 1024, MAX_PORT = 65535;

/** The port as typed, or the reason it cannot be used. */
export function portProblem(text: string): string {
  const n = Number(text);
  return text.trim() !== "" && Number.isInteger(n) && n >= MIN_PORT && n <= MAX_PORT ? "" : `A port from ${MIN_PORT} to ${MAX_PORT}.`;
}

/** The two base URLs for `address`: the OpenAI one ends in /v1, the Anthropic one does not. */
export function urls(address: string, port: number): { openai: string; anthropic: string } {
  const anthropic = `http://${address}:${port}`;
  return { openai: `${anthropic}/v1`, anthropic };
}

/** The key as the view shows it: its length kept, its characters hidden. */
export const mask = (key: string): string => "•".repeat(Math.min(key.length, 32));

/** The three client snippets with the real address, port and key. Without a key, Claude Code and the SDK still need a
 * placeholder (they refuse an empty one) and Open WebUI leaves its key field empty. */
export function snippets(address: string, port: number, key: string | undefined, model: string): { name: string; text: string }[] {
  const u = urls(address, port);
  const k = key ?? "";
  return [
    { name: "Claude Code", text: key ? `ANTHROPIC_BASE_URL=${u.anthropic} ANTHROPIC_API_KEY=${k} claude` : `ANTHROPIC_BASE_URL=${u.anthropic} ANTHROPIC_API_KEY=none claude` },
    { name: "OpenAI Python SDK", text: `from openai import OpenAI\nclient = OpenAI(base_url="${u.openai}", api_key="${key ? k : "none"}")\nclient.chat.completions.create(model="${model}", messages=[{"role": "user", "content": "Hi"}])` },
    { name: "Open WebUI", text: key ? `URL: ${u.openai}\nKey: ${k}` : `URL: ${u.openai}` },
  ];
}

/** The same snippet with the key hidden, for the view. */
export const maskedSnippet = (text: string, key: string | undefined): string => (key ? text.split(key).join(mask(key)) : text);
