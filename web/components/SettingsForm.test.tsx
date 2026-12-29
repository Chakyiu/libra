// @vitest-environment happy-dom

import { act } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import SettingsForm from "@/components/SettingsForm";
import type { Settings } from "@/lib/api";

vi.mock("next/navigation", () => ({ useSearchParams: () => new URLSearchParams() }));
vi.mock("@/components/Topbar", () => ({ default: () => null, useHost: () => "", VERSION: "" }));
vi.mock("@/components/instance", () => ({ useInstance: () => ({ setSettings: vi.fn(), refresh: vi.fn() }) }));

const local = {
  id: "local",
  name: "Local",
  type: "open_ai_compatible",
  base_url: "http://localhost/v1",
  api_key: "",
  models: ["saved-chat"],
  embedding_models: ["saved-embed"],
};
const models = ["mock-chat", "mock-embed", "vendor/42"];

async function openProviders(providers = [local]) {
  const container = document.createElement("div");
  const root = createRoot(container);
  const list = vi.fn(async (id: string) => Response.json({ models: id === "local" ? models : ["other"] }));
  const save = vi.fn((settings: Settings) => Response.json(settings));
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("fetch", async (url: string, init: RequestInit = {}) => {
    if (url === "/api/settings" && (init.method ?? "GET") === "GET") return Response.json({ providers });
    if (url === "/api/settings" && init.method === "PUT") return save(JSON.parse(String(init.body)));
    if (url === "/api/providers/models" && init.method === "POST") return list(JSON.parse(String(init.body)).id);
    throw new Error(`Unexpected request: ${init.method} ${url}`);
  });
  onTestFinished(() => {
    act(() => root.unmount());
    vi.unstubAllGlobals();
  });

  const buttons = (name: string) => [...container.querySelectorAll("button")].filter((b) => b.textContent === name);
  const picker = (field: string) => container.querySelector<HTMLSelectElement>(`select[aria-label="${field} models from provider"]`)!;
  await act(() => root.render(<SettingsForm />));
  expect(list).not.toHaveBeenCalled();
  await act(() => buttons("Model providers")[0].click());
  return { container, list, save, buttons, picker };
}

const options = (select: HTMLSelectElement) => Array.from(select.options, (o) => o.value);
const selected = (select: HTMLSelectElement) => Array.from(select.selectedOptions, (o) => o.value);

async function choose(select: HTMLSelectElement, id: string) {
  await act(() => {
    select.value = id;
    select.dispatchEvent(new Event("change", { bubbles: true }));
  });
}

describe("Model providers", () => {
  it("posts once per eligible provider on open and shares each full list between its two pickers", async () => {
    const { list, buttons, picker } = await openProviders([
      local,
      { ...local, id: "ollama", name: "Ollama", type: "ollama", models: [], embedding_models: [] },
      { ...local, id: "blank", name: "Blank", base_url: "" },
    ]);
    expect(list.mock.calls).toEqual([["local"], ["ollama"]]);
    expect(buttons("Fetch models")).toHaveLength(3);
    expect(buttons("Fetch models").filter((b) => b.disabled)).toHaveLength(1);
    expect(options(picker("Local chat"))).toEqual(["saved-chat", ...models]);
    expect(options(picker("Local embedding"))).toEqual(["saved-embed", ...models]);
    expect(selected(picker("Local chat"))).toEqual(["saved-chat"]);
    expect(selected(picker("Local embedding"))).toEqual(["saved-embed"]);
    for (const field of ["Ollama chat", "Ollama embedding"]) {
      expect(options(picker(field))).toEqual(["other"]);
      expect(selected(picker(field))).toEqual([]);
    }
    expect(buttons("Save changes")).toHaveLength(0);
  });

  it.each(["anthropic", "gemini"])("keeps %s typed-only", async (type) => {
    const { container, list, buttons } = await openProviders([{ ...local, type }]);
    expect(list).not.toHaveBeenCalled();
    expect(buttons("Fetch models")).toHaveLength(0);
    expect(container.querySelectorAll("select[multiple]")).toHaveLength(0);
    expect(container.querySelectorAll('input[aria-label$=" models"]')).toHaveLength(2);
  });

  it("refreshes both pickers with one POST and saves their choices independently", async () => {
    const { list, save, buttons, picker } = await openProviders();
    expect(buttons("Fetch models")).toHaveLength(1);
    list.mockResolvedValueOnce(Response.json({ models: ["new-chat", "new-embed"] }));
    await act(() => buttons("Fetch models")[0].click());
    expect(list.mock.calls).toEqual([["local"], ["local"]]);
    const chat = picker("Local chat");
    const embedding = picker("Local embedding");
    expect(options(chat)).toEqual(["saved-chat", "new-chat", "new-embed"]);
    expect(options(embedding)).toEqual(["saved-embed", "new-chat", "new-embed"]);
    expect(buttons("Save changes")).toHaveLength(0);
    // The user, not the model name, determines which list each id belongs to.
    await choose(chat, "new-embed");
    expect(selected(embedding)).toEqual(["saved-embed"]);
    await choose(embedding, "new-chat");
    await act(() => buttons("Save changes")[0].click());
    expect(save).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ providers: [{ ...local, models: ["new-embed"], embedding_models: ["new-chat"] }] }),
    );
    expect(list).toHaveBeenCalledTimes(2);
  });

  it.each([
    ["502", async () => new Response("<html>gateway page</html>", { status: 502, statusText: "Bad Gateway" }), "502 Bad Gateway"],
    ["timeout", async () => Promise.reject(new DOMException("aborted", "AbortError")), "Timed out"],
    ["empty list", async () => Response.json({ models: [] }), "returned no models"],
  ] as const)("keeps both selections on %s", async (_, response, message) => {
    const { container, list, buttons, picker } = await openProviders();
    await choose(picker("Local embedding"), "mock-embed");
    list.mockImplementationOnce(response);
    await act(() => buttons("Fetch models")[0].click());
    expect(container.querySelector('[role="status"]')?.textContent).toContain(message);
    expect(container.textContent).not.toContain("gateway page");
    expect(selected(picker("Local chat"))).toEqual(["saved-chat"]);
    expect(selected(picker("Local embedding"))).toEqual(["mock-embed"]);
  });
});
