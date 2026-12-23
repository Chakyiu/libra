import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import FetchedModelSelect from "@/components/FetchedModelSelect";

describe("FetchedModelSelect", () => {
  it("populates the selector from a mocked /v1/models list", () => {
    const html = renderToStaticMarkup(
      <FetchedModelSelect
        saved={["mock-chat"]}
        fetched={["mock-chat", "mock-embed"]}
        onChange={() => {}}
        label="Local chat models from provider"
      />,
    );
    expect(html).toContain('aria-label="Local chat models from provider"');
    expect(html).toContain('value="mock-chat"');
    expect(html).toContain('value="mock-embed"');
    expect(html).toContain("multiple");
    expect(html).toMatch(/<option[^>]*value="mock-chat"[^>]*selected/);
  });

  it("still shows a saved model when the fetch returned nothing new", () => {
    const html = renderToStaticMarkup(
      <FetchedModelSelect saved={["kept-model"]} fetched={[]} onChange={() => {}} label="Chat models from provider" />,
    );
    expect(html).toContain('value="kept-model"');
  });
});
