import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { fetchPinned, offline, SaltyModel } from "../src/main/salty";

const body = Buffer.from("salty ".repeat(5000));
const pin = { file: "m.gguf", size: body.length, sha256: createHash("sha256").update(body).digest("hex") };
let server: Server, base = "", ranges: string[] = [];
const dir = mkdtempSync(path.join(tmpdir(), "salty-"));

beforeAll(async () => {
  server = createServer((req, res) => {
    const r = /bytes=(\d+)-/.exec(req.headers.range ?? "");
    ranges.push(req.headers.range ?? "");
    if (req.url?.endsWith("/m.gguf") && r) { res.writeHead(206); res.end(body.subarray(Number(r[1]))); }
    else if (req.url?.endsWith("/m.gguf")) { res.writeHead(200); res.end(body); }
    else { res.writeHead(404); res.end(); }
  });
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
  base = `http://127.0.0.1:${(server.address() as { port: number }).port}/s/`;
});
afterAll(() => { server.close(); rmSync(dir, { recursive: true, force: true }); });

describe("Salty's model", () => {
  it("downloads a pinned file and checks it", async () => {
    const dest = path.join(dir, "a.gguf");
    let last = 0;
    await fetchPinned(`${base}m.gguf`, dest, pin, (d) => { last = d; });
    expect(readFileSync(dest).equals(body)).toBe(true);
    expect(last).toBe(body.length);
  });

  it("resumes from the part already downloaded", async () => {
    const dest = path.join(dir, "b.gguf");
    writeFileSync(`${dest}.part`, body.subarray(0, 1000));
    ranges = [];
    await fetchPinned(`${base}m.gguf`, dest, pin, () => {});
    expect(ranges).toEqual(["bytes=1000-"]);
    expect(readFileSync(dest).equals(body)).toBe(true);
  });

  it("refuses a file that does not match its checksum, and a file with no pin", async () => {
    const dest = path.join(dir, "c.gguf");
    await expect(fetchPinned(`${base}m.gguf`, dest, { ...pin, sha256: "0".repeat(64) }, () => {})).rejects.toThrow(/checksum/);
    expect(existsSync(dest) || existsSync(`${dest}.part`)).toBe(false);
    await expect(fetchPinned(`${base}m.gguf`, dest, { ...pin, sha256: "" }, () => {})).rejects.toThrow(/no pinned/);
  });

  it("is ready at once on a later launch, and says when the internet is missing", async () => {
    const user = path.join(dir, "user");
    const m = new SaltyModel(user, base, [pin]);
    await m.fetch();
    expect(m.current().state).toBe("ready");
    const again = new SaltyModel(user, "http://127.0.0.1:1/", [pin]);
    await again.fetch();
    expect(again.current().state).toBe("ready");
    expect(offline({ cause: { code: "ENOTFOUND" } })).toBe(true);
    expect(offline(new Error("the server answered 500"))).toBe(false);
  });
});
