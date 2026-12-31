// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import { SourcesPanel, SourcesSheet } from "./Sources";
import TurnView from "./Turn";
import { attribution } from "@/lib/sources";
import { fromMessages, type Turn } from "@/lib/turn";
import type { Block } from "@/lib/api";

const video = {
  title: "Language overview", snippet: "A public description", url: "https://www.youtube.com/watch?v=abcdefghijk",
  provider: "agent-reach", source: "agent-reach", channel: "youtube",
};
const other = { title: "Docs", url: "https://example.org/", source: "legacy" };
const preview: Block = { type: "sources", data: { step: "search", web: [video, other] } };
const final: Block = { type: "references", data: { web: [other, video] } };

function view() {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const el = document.body.appendChild(document.createElement("div"));
  const root = createRoot(el);
  const retry = vi.fn();
  const cite = vi.fn();
  const noop = () => {};
  onTestFinished(() => {
    act(() => root.unmount());
    el.remove();
    vi.unstubAllGlobals();
  });
  function render(turn: Turn) {
    act(() => root.render(
      <>
        <TurnView turn={turn} chatId="chat" index={0} last busy={false} fileNames={new Map()} fileRefs={new Map()}
          asked={new Set()} register={noop} onRetry={retry} onStop={noop} onHover={noop} onCite={cite} onFollowUp={noop} />
        <SourcesSheet state="full" onState={noop}>
          <SourcesPanel turn={turn} index={0} total={1} kind="all" onKind={noop} scrollRef={null} fileNames={new Map()} />
        </SourcesSheet>
      </>,
    ));
  }
  return { el, render, retry, cite };
}

const current: Turn = { key: "q", question: "Original question", askedAt: null, answer: "", files: [], phase: "search", blocks: [preview] };

describe("Retrieval", () => {
  it("keeps keyboard focus on an unnumbered candidate promoted to [2] in the mobile sheet and after reload", () => {
    const { el, render, cite } = view();
    render(current);
    const first = el.querySelector<HTMLAnchorElement>(".sheet .source")!;
    expect(first.href).toBe(video.url);
    expect(first.textContent).toContain("youtube.com · YouTube via Agent-Reach");
    expect(el.querySelector(".source__n")).toBeNull();
    act(() => first.focus());
    render({ ...current, blocks: [preview, { type: "research", data: { step: "rerank" } }] });
    expect(el.textContent).toContain("2 sources · reranking");
    const done = { ...current, blocks: [preview, final], phase: "done" as const, answer: "See [2]." };
    render(done);
    expect(document.activeElement).toBe(first);
    expect(first.dataset.source).toBe("q:2");
    expect(first.querySelector(".source__n")?.textContent).toBe("2");
    const message = { files: [], created_at: "", status: "done" };
    const [restored] = fromMessages([
      { ...message, role: "user", id: "saved", content: current.question, blocks: [] },
      { ...message, role: "assistant", id: "reply", content: done.answer, blocks: JSON.parse(JSON.stringify(done.blocks)) },
    ]);
    render(restored);
    expect(el.querySelector<HTMLAnchorElement>('[data-source="saved:2"]')?.href).toBe(video.url);
    const button = el.querySelector<HTMLButtonElement>('button[aria-label="Source 2"]')!;
    expect(button.getAttribute("aria-description")).toBe("YouTube via Agent-Reach");
    act(() => button.click());
    expect(cite).toHaveBeenCalledWith(0, "2");
  });

  it("labels only reported providers and recognized channels", () => {
    for (const label of ["Web", "YouTube", "GitHub", "V2EX", "Bilibili"]) {
      expect(attribution({ ...video, channel: label.toLowerCase() })).toBe(`${label} via Agent-Reach`);
    }
    expect(attribution({ ...other, url: video.url })).toBe("");
    expect(attribution({ ...video, channel: "constructor" })).toBe("via Agent-Reach");
    expect(attribution({ ...video, provider: undefined })).toBe("YouTube");
  });

  it.each([
    ["failed", "Search failed."],
    ["unavailable", "No search providers are available."],
    ["empty", "No sources found. Try different keywords."],
    ["unreadable", "Libra couldn’t read these pages. Try another link."],
  ])("renders a single %s state and no numbered candidates", (terminal, message) => {
    const { el, render, retry } = view();
    const links = terminal === "unreadable" ? [video] : [];
    render({ ...current, phase: "done", blocks: [preview, { type: "references", data: { terminal, web: [], links } }] });
    expect(el.querySelectorAll(".callout")).toHaveLength(1);
    expect(el.textContent).toContain(message);
    expect(el.querySelector(".source__n,.rail__empty")).toBeNull();
    expect(el.querySelectorAll(".source")).toHaveLength(links.length);
    if (terminal === "failed") {
      act(() => el.querySelector<HTMLButtonElement>(".callout button")!.click());
      expect(retry).toHaveBeenCalledWith(0);
    }
    if (terminal === "unavailable") expect(el.querySelector(".callout a")?.getAttribute("href")).toMatch(/^\/settings\/?\?tab=search$/);
  });
});
