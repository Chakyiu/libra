import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { SourcesPanel } from "@/components/Sources";
import type { Block, SearchResult } from "@/lib/api";
import type { Turn } from "@/lib/turn";

const hit = (title: string, n: number): SearchResult => ({
  title,
  url: `https://example.com/${n}`,
  snippet: `${title} snippet`,
  source: "test",
});

function turn(blocks: Block[], phase: Turn["phase"] = "search"): Turn {
  return {
    key: "t1",
    question: "Balance search",
    askedAt: null,
    answer: "",
    blocks,
    files: [],
    phase,
  };
}

function render(current: Turn) {
  return renderToStaticMarkup(
    <SourcesPanel
      turn={current}
      index={0}
      total={1}
      kind="all"
      onKind={() => {}}
      scrollRef={null}
      fileNames={new Map()}
    />,
  );
}

describe("SourcesPanel", () => {
  it("keeps skeletons only while no source has arrived", () => {
    const html = render(turn([]));
    expect(html).toContain("retrieving…");
    expect(html).toContain("skeleton");
    expect(html).not.toContain("source__title");
  });

  it("shows streamed hits before the final references block", () => {
    const html = render(
      turn([
        {
          type: "research",
          data: { depth: "balance", round: 1, rounds: 2, queries: ["balance search"], step: "rerank" },
        },
        {
          type: "sources",
          data: { step: "rerank", web: [hit("First hit", 1), hit("Second hit", 2)] },
        },
      ]),
    );
    expect(html).toContain("2 sources · reranking");
    expect(html).toContain("First hit");
    expect(html).toContain("Second hit");
    expect(html).not.toContain("retrieving…");
    expect(html).not.toContain("skeleton");
  });

  it("replaces the preview with the final references order", () => {
    const html = render(
      turn(
        [
          { type: "sources", data: { step: "rerank", web: [hit("Old first", 1), hit("Old second", 2)] } },
          { type: "references", data: { web: [hit("Final first", 9), hit("Final second", 8)] } },
        ],
        "read",
      ),
    );
    expect(html).toContain("Final first");
    expect(html).toContain("Final second");
    expect(html).not.toContain("Old first");
    expect(html).toContain("2 sources");
    expect(html).not.toContain("reranking");
  });
});
