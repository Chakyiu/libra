/** Provider types that speak OpenAI-compatible `/v1/models`. */
const OPENAI_LIST_TYPES = new Set(["ollama", "open_ai", "open_router", "custom", "open_ai_compatible"]);

export function canListModels(type: string) {
  return OPENAI_LIST_TYPES.has(type);
}

/** Saved ids first so a selection stays visible even when the provider no longer lists it. */
export function selectorOptions(saved: string[], fetched: string[]) {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const id of [...saved, ...fetched]) {
    const trimmed = id.trim();
    if (!trimmed || seen.has(trimmed)) continue;
    seen.add(trimmed);
    out.push(trimmed);
  }
  return out;
}
