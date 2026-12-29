import { describe, expect, it } from "vitest";
import type { Block, SearchResult } from "./api";
import { hasReferences, previewSourcesOf, retrievingStatus, sourcesOf, type Turn } from "./turn";

const hit = (title: string, url: string): SearchResult => ({ title, url, source: "test" });

const preview = (titles: string[], step: string): Block => ({
  type: "sources",
  data: { step, web: titles.map((title, i) => hit(title, `https://example.com/${i + 1}`)) },
});

const refs = (titles: string[]): Block => ({
  type: "references",
  data: { web: titles.map((title, i) => hit(title, `https://example.com/final-${i + 1}`)) },
});

function turn(blocks: Block[], phase: Turn["phase"] = "search"): Turn {
  return {
    key: "t1",
    question: "What happened?",
    askedAt: null,
    answer: "",
    blocks,
    files: [],
    phase,
  };
}

describe("previewSourcesOf", () => {
  it("shows the latest streamed snapshot before the final references block", () => {
    const blocks = [preview(["Alpha", "Beta"], "search"), preview(["Beta"], "filter")];
    expect(hasReferences(blocks)).toBe(false);
    expect(sourcesOf(blocks)).toEqual([]);
    expect(previewSourcesOf(blocks).map((s) => s.title)).toEqual(["Beta"]);
  });

  it("lets the final references list win after retrieval finishes", () => {
    const blocks = [preview(["Alpha", "Beta", "Gamma"], "rerank"), refs(["Gamma", "Alpha"])];
    expect(hasReferences(blocks)).toBe(true);
    expect(previewSourcesOf(blocks).map((s) => s.title)).toEqual(["Gamma", "Alpha"]);
    expect(sourcesOf(blocks).map((s) => s.title)).toEqual(["Gamma", "Alpha"]);
  });

  it("keeps citation helpers on the final list even when a preview is longer", () => {
    const blocks = [preview(["A", "B", "C", "D"], "search"), refs(["B", "D"])];
    expect(sourcesOf(blocks)).toHaveLength(2);
    expect(previewSourcesOf(blocks)).toHaveLength(2);
  });
});

describe("retrievingStatus", () => {
  it("stays on retrieving until a source arrives", () => {
    expect(retrievingStatus(turn([]), 0)).toBe("retrieving…");
  });

  it("shows a live count and the current step once sources are known", () => {
    const live = turn([preview(["Alpha", "Beta"], "rerank")]);
    expect(retrievingStatus(live, 2)).toBe("2 sources · reranking");
  });

  it("clears once the final references block lands", () => {
    const done = turn([preview(["Alpha"], "rerank"), refs(["Alpha"])], "read");
    expect(retrievingStatus(done, 1)).toBe("");
  });
});
