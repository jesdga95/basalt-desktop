// HTTPS and WebSocket to a Manager whose self-signed certificate is pinned by the SHA-256 of its DER encoding.
// The pin is checked on the finished handshake and only then is the socket handed to the HTTP layer, so no request
// byte (the Authorization header included) is written to a server that is not the pinned one.
import { createHash } from "node:crypto";
import http from "node:http";
import https from "node:https";
import net from "node:net";
import type { Duplex } from "node:stream";
import tls from "node:tls";
import { WebSocket } from "ws";

/** Where a Manager is and which certificate it must present. `fingerprint` null is first contact (pairing). */
export interface Target {
  host: string;
  port: number;
  fingerprint: string | null;
}

export function fingerprintOf(der: Uint8Array): string {
  return createHash("sha256").update(der).digest("hex");
}

type Callback = (err: Error | null, stream: Duplex) => void;

export class PinnedAgent extends https.Agent {
  /** The fingerprint of the certificate seen on the latest connection. */
  seen: string | null = null;

  constructor(private readonly pin: string | null) {
    super({ keepAlive: true });
  }

  // The agent defers the request until the callback hands it a socket.
  override createConnection(o: https.RequestOptions, callback?: Callback): undefined {
    const host = o.host ?? "localhost";
    const socket = tls.connect({ host, port: Number(o.port), rejectUnauthorized: false, ...(net.isIP(host) ? {} : { servername: host }) });
    socket.once("error", (e) => callback?.(e, socket));
    socket.once("secureConnect", () => {
      const cert = socket.getPeerCertificate();
      const fp = cert.raw ? fingerprintOf(cert.raw) : "";
      this.seen = fp;
      if (this.pin !== null && fp !== this.pin) {
        socket.destroy();
        callback?.(new Error(`The certificate of ${host}:${o.port} is not the one this machine was paired with (it presents ${fp}). Someone may be intercepting the connection, or the Manager's data was reset: pair the machine again.`), socket);
        return;
      }
      socket.removeAllListeners("error");
      callback?.(null, socket);
    });
    return undefined;
  }
}

export interface Request {
  method: string;
  path: string;
  headers?: Record<string, string>;
  body?: string;
  signal?: AbortSignal;
}

/** Send one request; resolves with the response once its headers are in. */
export function send(target: Target, agent: PinnedAgent, req: Request): Promise<http.IncomingMessage> {
  return new Promise((resolve, reject) => {
    const r = https.request(
      // a body always carries its length: Node sends DELETE bodies without chunking, so with no length the Manager reads none
      { host: target.host, port: target.port, method: req.method, path: req.path, agent, signal: req.signal,
        headers: req.body === undefined ? req.headers : { ...req.headers, "content-length": String(Buffer.byteLength(req.body)) } },
      resolve,
    );
    r.once("error", reject);
    r.end(req.body);
  });
}

export async function readText(res: http.IncomingMessage): Promise<string> {
  const chunks: Buffer[] = [];
  for await (const c of res) chunks.push(c as Buffer);
  return Buffer.concat(chunks).toString("utf8");
}

export function openWebSocket(target: Target, agent: PinnedAgent, path: string, headers: Record<string, string>): WebSocket {
  return new WebSocket(`wss://${target.host.includes(":") ? `[${target.host}]` : target.host}:${target.port}${path}`, { agent, headers });
}
