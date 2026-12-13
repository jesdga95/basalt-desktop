// A throwaway self-signed certificate for tests, made with the openssl command line.
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { X509Certificate } from "node:crypto";
import { fingerprintOf } from "../src/main/pinned";

export interface TestCert {
  key: string;
  cert: string;
  fingerprint: string;
}

export function makeCert(cn = "127.0.0.1"): TestCert {
  const dir = mkdtempSync(path.join(tmpdir(), "basalt-cert-"));
  try {
    execFileSync("openssl", ["req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", "2",
      "-subj", `/CN=${cn}`, "-keyout", path.join(dir, "k.pem"), "-out", path.join(dir, "c.pem")], { stdio: "ignore" });
    const cert = readFileSync(path.join(dir, "c.pem"), "utf8");
    return { key: readFileSync(path.join(dir, "k.pem"), "utf8"), cert, fingerprint: fingerprintOf(new X509Certificate(cert).raw) };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
