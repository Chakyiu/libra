import { describe, expect, it } from "vitest";
import { answerMarkdown, citationKeysIn, linkCitations, parseCiteHref } from "@/lib/cite";

describe("memory citations", () => {
  it("rewrites memory citations separately from numeric source citations", () => {
    expect(linkCitations("web [1] and memory [M2]")).toContain("[M2](#cite-m-2)");
    expect(parseCiteHref("#cite-m-2")).toEqual({ memory: true, ns: [2] });
    expect(parseCiteHref("#cite-2")).toEqual({ memory: false, ns: [2] });
  });

  it("returns memory keys for hover and rail synchronization", () => {
    expect(citationKeysIn("memory [M1] then web [2]")).toContain("m1");
    expect(citationKeysIn("memory [M1] then web [2]")).toContain("2");
  });

  it("strips memory citations from copied and exported markdown", () => {
    const out = answerMarkdown("Uses a saved preference [M1] and a web source [1].", [
      { title: "Source", url: "https://example.com", source: "web" },
    ]);
    expect(out).not.toContain("[M1]");
    expect(out).toContain("web source [1]");
    expect(out).toContain("[1] Source — https://example.com");
  });
});
