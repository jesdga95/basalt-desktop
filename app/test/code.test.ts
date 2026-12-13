import { describe, expect, it } from "vitest";
import { parseCode, wholeCode } from "../src/renderer/code";

describe("pairing code parsing", () => {
  it.each(["TG3 5TL M57", "TG3-5TL-M57", "tg35tlm57", "  TG3 5TL M57\n", "\tTg3.5tl_m57 \r\n", "TG3 5TL M57"])("reads %j as three groups", (text) => {
    expect(parseCode(text)).toEqual(["TG3", "5TL", "M57"]);
  });
  it("keeps what a short paste holds and drops the excess", () => {
    expect(parseCode("tg35")).toEqual(["TG3", "5", ""]);
    expect(parseCode("")).toEqual(["", "", ""]);
    expect(parseCode("TG35TLM57XYZ")).toEqual(["TG3", "5TL", "M57"]);
  });
  it("is whole only with nine characters", () => {
    expect(wholeCode(parseCode("TG35TLM57"))).toBe("TG35TLM57");
    expect(wholeCode(parseCode("TG35TLM5"))).toBeNull();
  });
});
