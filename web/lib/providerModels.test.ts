import { describe, expect, it } from "vitest";
import { canListModels, selectorOptions } from "@/lib/providerModels";

describe("provider model listing", () => {
  it("offers fetch for OpenAI-compatible provider types only", () => {
    for (const type of ["ollama", "open_ai", "open_router", "custom", "open_ai_compatible"]) {
      expect(canListModels(type), type).toBe(true);
    }
    expect(canListModels("anthropic")).toBe(false);
    expect(canListModels("gemini")).toBe(false);
  });

  it("keeps a saved model in the selector when the fetch omits it", () => {
    expect(selectorOptions(["saved-only", "mock-chat"], ["mock-chat", "mock-embed"])).toEqual([
      "saved-only",
      "mock-chat",
      "mock-embed",
    ]);
  });

  it("does not drop a saved model when a fetch returns nothing", () => {
    expect(selectorOptions(["kept-model"], [])).toEqual(["kept-model"]);
  });
});
