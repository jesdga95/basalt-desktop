import { describe, expect, it } from "vitest";
import { freeAt, pickFile, Rate, timeLeft, type Machine } from "../src/renderer/views/first";

describe("onboarding", () => {
  it("says the time left the way a person would", () => {
    expect(timeLeft(12)).toBe("About 10 s left");
    expect(timeLeft(3)).toBe("About 5 s left");
    expect(timeLeft(4 * 60 + 20)).toBe("About 4 min left");
    expect(timeLeft(2 * 3600 + 10 * 60)).toBe("About 2 h 10 min left");
    expect(timeLeft(0)).toBe("");
    expect(timeLeft(Infinity)).toBe("");
  });

  it("smooths the download rate so a burst does not swing the time left", () => {
    const r = new Rate();
    r.push(0, 0);
    r.push(100e6, 1000);
    expect(r.bps).toBe(100e6);
    r.push(100e6 + 500e6, 2000); // one burst of 500 MB/s
    expect(r.bps).toBe(180e6);
    r.push(600e6 + 1e6, 2500); // samples closer than 0.9 s wait for the next
    expect(r.bps).toBe(180e6);
  });

  it("finds the free space of the disk a folder is on", () => {
    const m = { disks: [{ mount: "/", free_mib: 1000, total_mib: 9000 }, { mount: "/mnt/nvme", free_mib: 600000, total_mib: 900000 }] } as unknown as Machine;
    expect(freeAt(m, "/mnt/nvme/models")).toBe(600000 * 1048576);
    expect(freeAt(m, "/home/jay/models")).toBe(1000 * 1048576);
  });

  it("picks a model's pack among the files of a repo several models share", () => {
    const f = (file: string) => ({ file, size: 1, sha256: "" });
    const gemma = [f("Gemma-4-12B-it-F8.basalt"), f("Gemma-4-26B-A4B-it-NVFP4-F8.basalt")];
    expect(pickFile(gemma, "Gemma-4-12B")?.file).toBe("Gemma-4-12B-it-F8.basalt");
    expect(pickFile(gemma, "Gemma-4-26B-A4B")?.file).toBe("Gemma-4-26B-A4B-it-NVFP4-F8.basalt");
    expect(pickFile([f("Qwen4-35B-A3B-MXFP8.basalt"), f("Qwen4-35B-A3B-NVFP4.basalt")], "Qwen4-35B-A3B")?.file).toBe("Qwen4-35B-A3B-NVFP4.basalt");
    expect(pickFile([], "x")).toBeUndefined();
  });
});
