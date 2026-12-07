export const MERMAID_INCOMPLETE = "mermaid-incomplete";

const FENCE = /^(\s{0,3})(`{3,}|~{3,})(.*)$/;

/** Mark the one still-open Mermaid fence at the end of a streaming answer without changing its source. */
export function markIncompleteMermaid(md: string): string {
  const lines = md.split("\n");
  let open: { char: string; len: number; mermaidLine?: number } | null = null;

  for (let i = 0; i < lines.length; i++) {
    const m = lines[i].match(FENCE);
    if (!m) continue;
    const marker = m[2];
    const info = m[3].trim();
    if (open) {
      if (marker[0] === open.char && marker.length >= open.len && info === "") open = null;
      continue;
    }
    open = { char: marker[0], len: marker.length };
    if (/^mermaid$/i.test(info)) open.mermaidLine = i;
  }

  if (open?.mermaidLine == null) return md;
  const i = open.mermaidLine;
  const m = lines[i].match(FENCE);
  if (!m) return md;
  lines[i] = `${m[1]}${m[2]}${m[3].replace(/mermaid/i, MERMAID_INCOMPLETE)}`;
  return lines.join("\n");
}
