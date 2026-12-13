import { describe, expect, it } from "vitest";
import { accepts, crumbsHtml, crumbsOf, emptyLine, fileSize, join, parentOf, refusedLine, rowHtml, slugAlias, visible, type FsEntry } from "../src/renderer/picker";

const entries: FsEntry[] = [
  { name: "old-gguf", kind: "dir" },
  { name: "Qwen4-35B-A3B-NVFP4.basalt", kind: "file", size: 21.4e9, model: "Qwen4 35B A3B" },
  { name: "notes.txt", kind: "file", size: 2048 },
];
const file = { mode: "file" as const, accept: [".basalt"] };

describe("file picker", () => {
  it("lets only accepted files and folders be picked", () => {
    expect(entries.map((e) => accepts(e, file))).toEqual([true, true, false]);
    expect(entries.map((e) => accepts(e, { mode: "folder" }))).toEqual([true, false, false]);
    const pack = rowHtml(entries[1], 1, file, true);
    expect(pack).toContain("Qwen4 35B A3B<em>Qwen4-35B-A3B-NVFP4.basalt</em>");
    expect(pack).toContain('aria-selected="true"');
    expect(pack).toContain("21.4 GB");
    expect(rowHtml(entries[2], 2, file, false)).toMatch(/class="fr dim".*disabled/);
    expect(rowHtml(entries[0], 0, file, false)).toContain("data-dir");
  });
  it("filters the folder by file name and model name", () => {
    expect(visible(entries, "qwen4 35b").map((e) => e.name)).toEqual(["Qwen4-35B-A3B-NVFP4.basalt"]);
    expect(visible(entries, "NOTES").map((e) => e.name)).toEqual(["notes.txt"]);
    expect(visible(entries, "  ")).toHaveLength(3);
  });
  it("takes any file when no extensions are named", () => {
    expect(accepts({ name: "notes.txt", kind: "file" }, { mode: "file" })).toBe(true);
    expect(accepts({ name: "notes.txt", kind: "file" }, { mode: "file", accept: [".basalt"] })).toBe(false);
  });
  it("says why a list is empty", () => {
    expect(emptyLine({ mode: "file", accept: [".basalt"] }, "")).toBe("No model files in this folder.");
    expect(emptyLine({ mode: "file" }, "")).toBe("This folder is empty.");
    expect(emptyLine({ mode: "folder" }, "")).toBe("This folder is empty.");
    expect(emptyLine({ mode: "file" }, "zzz")).toBe("Nothing here matches.");
    expect(refusedLine("/root: permission denied")).toBe("You don't have permission to open this folder.");
    expect(refusedLine("/nope: does not exist")).toBe("This folder does not exist.");
  });
  it("walks paths on Linux and Windows", () => {
    expect(join("/mnt/nvme", "a.basalt")).toBe("/mnt/nvme/a.basalt");
    expect(join("/", "mnt")).toBe("/mnt");
    expect(join("C:\\Users\\jay", "x")).toBe("C:\\Users\\jay\\x");
    expect(join("C:\\", "x")).toBe("C:\\x");
    expect(parentOf("/mnt/nvme")).toBe("/mnt");
    expect(parentOf("/mnt")).toBe("/");
    expect(parentOf("/")).toBe(null);
    expect(parentOf("C:\\Users\\jay")).toBe("C:\\Users");
    expect(parentOf("C:\\Users")).toBe("C:\\");
    expect(crumbsOf("/root/secret").map((c) => c.path)).toEqual(["/", "/root", "/root/secret"]);
  });
  it("names the root after the machine", () => {
    const html = crumbsHtml([{ name: "", path: "/" }, { name: "mnt", path: "/mnt" }], "server");
    expect(html).toBe(`<button type="button" data-go="/" title="/">server</button><i>/</i><button type="button" data-go="/mnt" title="/mnt">mnt</button>`);
    const deep = crumbsHtml(crumbsOf("/a/b/c/d/e/f"), "server", 3);
    expect(deep.match(/<button/g)).toHaveLength(4);
    expect(deep).toContain(`class="more"`);
    expect(crumbsHtml([{ name: "C:", path: "C:\\" }], "desk")).toContain(">C:<");
  });
  it("sizes files as a file manager does", () => {
    expect(fileSize(2048)).toBe("2 KB");
    expect(fileSize(0)).toBe("0 KB");
    expect(fileSize(212e6)).toBe("212 MB");
  });
  it("makes a unique alias from a model name", () => {
    expect(slugAlias("Qwen3.6-35B-A3B NVFP4", [])).toBe("qwen3.6-35b-a3b-nvfp4");
    expect(slugAlias("Gemma 4 31B", ["gemma-4-31b"])).toBe("gemma-4-31b-2");
    expect(slugAlias("!!!", [])).toBe("model");
  });
});
