export type LinkTarget = { kind: "app" | "document"; href: string };

function pathOf(pathname: string) {
  if (pathname.length > 1 && pathname.endsWith("/")) return pathname.slice(0, -1);
  return pathname;
}

export function linkTarget(raw: string | null, current: string): LinkTarget | null {
  if (!raw || raw.startsWith("#") || raw.startsWith("mailto:") || raw.startsWith("javascript:")) return null;
  let url: URL;
  let now: URL;
  try {
    now = new URL(current);
    url = new URL(raw, now);
  } catch {
    return null;
  }
  if (url.origin !== now.origin || url.href === now.href) return null;
  const href = url.pathname + url.search + url.hash;
  if (pathOf(url.pathname) === pathOf(now.pathname)) return { kind: "app", href };
  return { kind: "document", href };
}
