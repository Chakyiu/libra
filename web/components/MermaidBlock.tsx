"use client";

import { useEffect, useId, useMemo, useState } from "react";
import { cssColorToHex } from "@/lib/color";
import { useResolvedPalette, useResolvedTheme } from "@/lib/prefs";

type RenderState =
  | { state: "loading"; svg: null; error: null }
  | { state: "ready"; svg: string; error: null }
  | { state: "error"; svg: null; error: string };

const FALLBACKS = {
  light: {
    surface: "#fffffe",
    sunken: "#f2f2ef",
    fg: "#1b150d",
    muted: "#625d56",
    border: "#dfdeda",
    accent: "#9a5048",
  },
  dark: {
    surface: "#1c1915",
    sunken: "#181512",
    fg: "#e9e8e3",
    muted: "#99958d",
    border: "#34302b",
    accent: "#d48272",
  },
  githubLight: {
    surface: "#ffffff",
    sunken: "#f6f8fa",
    fg: "#1f2328",
    muted: "#59636e",
    border: "#d1d9e0",
    accent: "#0969da",
  },
  githubDark: {
    surface: "#151b23",
    sunken: "#010409",
    fg: "#f0f6fc",
    muted: "#9198a1",
    border: "#3d444d",
    accent: "#4493f8",
  },
};

function fallbackSet(theme: "light" | "dark", palette: "paper" | "github") {
  if (palette === "github") return theme === "dark" ? FALLBACKS.githubDark : FALLBACKS.githubLight;
  return FALLBACKS[theme];
}

function token(name: keyof (typeof FALLBACKS)["light"], theme: "light" | "dark", palette: "paper" | "github"): string {
  const raw = getComputedStyle(document.documentElement).getPropertyValue(`--${name}`).trim();
  return cssColorToHex(raw) ?? fallbackSet(theme, palette)[name];
}

function mixHex(color: string, toward: string, amount: number): string {
  const channels = [1, 3, 5].map((at) => {
    const c = parseInt(color.slice(at, at + 2), 16);
    const t = parseInt(toward.slice(at, at + 2), 16);
    return Math.round(c * amount + t * (1 - amount)).toString(16).padStart(2, "0");
  });
  return `#${channels.join("")}`;
}

function themeVariables(theme: "light" | "dark", palette: "paper" | "github") {
  const surface = token("surface", theme, palette);
  const sunken = token("sunken", theme, palette);
  const fg = token("fg", theme, palette);
  const muted = token("muted", theme, palette);
  const border = token("border", theme, palette);
  const accent = token("accent", theme, palette);
  const pieBase =
    theme === "light"
      ? [mixHex(accent, surface, 0.45), mixHex(muted, surface, 0.4), mixHex(fg, surface, 0.18), border, sunken, surface]
      : [mixHex(accent, surface, 0.55), mixHex(muted, surface, 0.35), mixHex(fg, surface, 0.25), border, sunken, surface];
  const pie = Array.from({ length: 12 }, (_, i) => pieBase[i % pieBase.length]);

  return {
    background: surface,
    primaryColor: surface,
    primaryTextColor: fg,
    primaryBorderColor: border,
    secondaryColor: sunken,
    secondaryTextColor: muted,
    secondaryBorderColor: border,
    tertiaryColor: surface,
    tertiaryTextColor: muted,
    tertiaryBorderColor: border,
    lineColor: fg,
    arrowheadColor: fg,
    textColor: fg,
    nodeBkg: surface,
    mainBkg: surface,
    nodeBorder: border,
    nodeTextColor: fg,
    clusterBkg: sunken,
    clusterBorder: border,
    defaultLinkColor: fg,
    titleColor: fg,
    edgeLabelBackground: surface,
    actorBorder: border,
    actorBkg: surface,
    actorTextColor: fg,
    actorLineColor: muted,
    labelBoxBkgColor: surface,
    labelBoxBorderColor: border,
    labelTextColor: fg,
    loopTextColor: muted,
    signalColor: fg,
    signalTextColor: fg,
    activationBorderColor: border,
    activationBkgColor: sunken,
    sequenceNumberColor: fg,
    noteBkgColor: sunken,
    noteBorderColor: border,
    noteTextColor: fg,
    errorBkgColor: surface,
    errorTextColor: accent,
    classText: fg,
    pieTitleTextColor: fg,
    pieSectionTextColor: fg,
    pieLegendTextColor: fg,
    pieStrokeColor: border,
    pieOuterStrokeColor: border,
    ...Object.fromEntries(pie.map((color, i) => [`pie${i + 1}`, color])),
  };
}

function conciseError(error: unknown): string {
  const raw = error instanceof Error ? error.message : String(error);
  const first = raw.split("\n").map((line) => line.trim()).find(Boolean) ?? "Unknown Mermaid error.";
  return first.length > 180 ? `${first.slice(0, 177)}…` : first;
}

function diagramLabel(source: string): string {
  const first = source.trimStart().match(/^([A-Za-z]+)/)?.[1].toLowerCase() ?? "";
  const names: Record<string, string> = {
    graph: "flowchart",
    flowchart: "flowchart",
    sequencediagram: "sequence diagram",
    pie: "pie chart",
    classdiagram: "class diagram",
    statediagram: "state diagram",
    erdiagram: "entity relationship diagram",
    gantt: "Gantt chart",
    gitgraph: "git graph",
    mindmap: "mindmap",
  };
  return `Mermaid ${names[first] ?? "diagram"}`;
}

function setSvgAttribute(open: string, name: string, value: string): string {
  const attr = new RegExp(`\\s${name}=("[^"]*"|'[^']*')`, "i");
  return attr.test(open) ? open.replace(attr, ` ${name}="${value}"`) : open.replace(/>$/, ` ${name}="${value}">`);
}

function prepareSvg(svg: string, label: string, id: string): string {
  const end = svg.indexOf(">");
  if (!svg.startsWith("<svg") || end < 0) return svg;
  let open = svg.slice(0, end + 1);
  let body = svg.slice(end + 1).replace(/^\s*<title\b[\s\S]*?<\/title>/, "");

  open = setSvgAttribute(open, "role", "img");
  open = setSvgAttribute(open, "aria-labelledby", `${id}-title`);
  const naturalWidth = open.match(/max-width:\s*([\d.]+)px/i)?.[1];
  if (/\swidth=("|')100%\1/i.test(open) && naturalWidth) {
    open = setSvgAttribute(open, "width", `${naturalWidth}px`);
    open = open.replace(/max-width:\s*[\d.]+px;?/i, "max-width: none;");
  }
  return `${open}<title id="${id}-title">${label}</title>${body}`;
}

function shownSource(source: string, incomplete: boolean): string {
  if (incomplete) return source.replace(/\n+$/g, "");
  return source.endsWith("\n") ? source.slice(0, -1) : source;
}

export default function MermaidBlock({ source, incomplete = false, writing = false }: { source: string; incomplete?: boolean; writing?: boolean }) {
  const theme = useResolvedTheme();
  const palette = useResolvedPalette();
  const reactId = useId().replace(/[^A-Za-z0-9_-]/g, "");
  const id = `mermaid-${reactId}`;
  const label = useMemo(() => diagramLabel(source), [source]);
  const [rendered, setRendered] = useState<RenderState>({ state: "loading", svg: null, error: null });

  const stopped = incomplete && !writing;
  const empty = !incomplete && !source.trim();
  const immediateError = stopped ? "This Mermaid block did not finish streaming." : empty ? "The Mermaid block is empty." : null;

  useEffect(() => {
    if (immediateError) return;
    let cancelled = false;
    setRendered({ state: "loading", svg: null, error: null });

    async function draw() {
      try {
        const { default: mermaid } = await import("mermaid");
        mermaid.initialize({
          startOnLoad: false,
          securityLevel: "strict",
          suppressErrorRendering: true,
          htmlLabels: false,
          theme: "base",
          darkMode: theme === "dark",
          fontFamily: getComputedStyle(document.body).fontFamily,
          themeVariables: themeVariables(theme, palette),
        });
        const out = await mermaid.render(id, source);
        if (!cancelled) setRendered({ state: "ready", svg: prepareSvg(out.svg, label, id), error: null });
      } catch (error) {
        document.getElementById(`d${id}`)?.remove();
        if (!cancelled) setRendered({ state: "error", svg: null, error: conciseError(error) });
      }
    }
    void draw();
    return () => {
      cancelled = true;
    };
  }, [source, theme, palette, id, label, immediateError]);

  const error = immediateError ?? rendered.error;
  const state = immediateError ? "error" : rendered.state;
  const loadingCopy = incomplete ? "Receiving diagram…" : "Drawing diagram…";

  return (
    <figure className="mermaid" data-state={state} aria-label={label}>
      <div className="mermaid__canvas" tabIndex={state === "ready" ? 0 : undefined}>
        {state === "ready" ? (
          <div className="mermaid__svg" dangerouslySetInnerHTML={{ __html: rendered.svg ?? "" }} />
        ) : state === "loading" ? (
          <div className="mermaid__status" role="status">
            <span className="mermaid__dot" aria-hidden="true" />
            {loadingCopy}
          </div>
        ) : (
          <div className="mermaid__problem">
            <div className="mermaid__error" role="alert">
              <b>Couldn’t draw this Mermaid diagram.</b> {error}
            </div>
            <details className="mermaid__source">
              <summary>Mermaid source</summary>
              <pre spellCheck={false}>
                <code>{shownSource(source, incomplete)}</code>
              </pre>
            </details>
          </div>
        )}
      </div>
    </figure>
  );
}
