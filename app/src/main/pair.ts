// LAN pairing with a short code: SPAKE2 over a first-contact TLS connection, bound to the certificate that was seen.
import { PinnedAgent, readText, send } from "./pinned";
import { clientKey, clientMessage, confirm, equalBytes, normalizeCode, randomScalar } from "./spake";

export interface Paired {
  token: string;
  device: string;
  fingerprint: string;
}

const b64u = (b: Uint8Array): string => Buffer.from(b).toString("base64url");
const unb64u = (s: string): Uint8Array => new Uint8Array(Buffer.from(s, "base64url"));
const unhex = (s: string): Uint8Array => new Uint8Array(Buffer.from(s, "hex"));

async function post(host: string, port: number, agent: PinnedAgent, path: string, body: unknown): Promise<Record<string, string>> {
  const res = await send({ host, port, fingerprint: null }, agent, {
    method: "POST",
    path,
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  const text = await readText(res);
  const doc = text ? (JSON.parse(text) as Record<string, string>) : {};
  if ((res.statusCode ?? 0) >= 300) throw new Error(doc.error ?? `HTTP ${res.statusCode} from ${path}`);
  return doc;
}

export async function pairLan(host: string, port: number, rawCode: string, deviceName: string): Promise<Paired> {
  const code = normalizeCode(rawCode);
  const x = randomScalar();
  const first = new PinnedAgent(null);
  let fingerprint: string;
  let ke: Uint8Array;
  let session: string;
  try {
    const start = await post(host, port, first, "/m/v1/pair/start", { X: b64u(clientMessage(code, x)), name: deviceName });
    fingerprint = first.seen ?? "";
    ke = clientKey(code, x, unb64u(start.Y ?? ""));
    const fp = unhex(fingerprint);
    if (!equalBytes(confirm(ke, "server", fp), unb64u(start.confirm ?? ""))) {
      throw new Error("The pairing code does not match, or something is sitting between you and the machine. Check the code on the machine and try again.");
    }
    session = start.session ?? "";
  } finally {
    first.destroy();
  }
  // The second request goes only to the certificate whose fingerprint the confirmation was checked against.
  const second = new PinnedAgent(fingerprint);
  try {
    const done = await post(host, port, second, "/m/v1/pair/finish", { session, confirm: b64u(confirm(ke, "client", unhex(fingerprint))) });
    return { token: done.token ?? "", device: done.device ?? "", fingerprint };
  } finally {
    second.destroy();
  }
}
