"use client";

import { Fragment, createContext, memo, useContext, useMemo } from "react";
import Markdown, { MarkdownToJSX, RuleType } from "markdown-to-jsx";
import FileBlock from "@/components/FileBlock";
import MermaidBlock from "@/components/MermaidBlock";
import { linkCitations, parseCiteHref, trimPartial } from "@/lib/cite";
import { fileFromLang, promoteFiles } from "@/lib/files";
import { MERMAID_INCOMPLETE, markIncompleteMermaid } from "@/lib/mermaidFence";
import { useLit } from "@/lib/lit";
import { safeHref } from "@/lib/safeHref";
import type { SearchResult } from "@/lib/api";
import { attribution } from "@/lib/sources";

type CiteHandlers = {
  turnKey: string;
  /** web sources available to this answer; citations past it have nothing to point at */
  count: number;
  sources?: SearchResult[];
  /** memory hits available to this answer */
  memoryCount: number;
  onCite: (key: string) => void;
  onHover: (key: string | null) => void;
};

const CiteContext = createContext<CiteHandlers | null>(null);

function Cite({ token, memory }: { token: string; memory?: boolean }) {
  const ctx = useContext(CiteContext);
  const lit = useLit(`${ctx?.turnKey}:${token}`);
  const n = Number(memory ? token.slice(1) : token);
  const missing = !ctx || n > (memory ? ctx.memoryCount : ctx.count);
  if (missing) {
    return (
      <span className={`cite${memory ? " cite--memory" : ""}`} data-missing="" title={memory ? "No matching memory" : "No matching source"}>
        {memory ? `M${n}` : n}
      </span>
    );
  }
  return (
    <button
      type="button"
      className={`cite${memory ? " cite--memory" : ""}${lit ? " is-lit" : ""}`}
      aria-label={memory ? `Memory ${n}` : `Source ${n}`}
      aria-description={memory ? undefined : attribution(ctx.sources?.[n - 1]) || undefined}
      onMouseEnter={() => ctx.onHover(token)}
      onMouseLeave={() => ctx.onHover(null)}
      onFocus={() => ctx.onHover(token)}
      onBlur={() => ctx.onHover(null)}
      onClick={() => ctx.onCite(token)}
    >
      {memory ? `M${n}` : n}
    </button>
  );
}

function Anchor({ href, children, ...rest }: { href?: string; children?: React.ReactNode }) {
  const refs = parseCiteHref(href);
  if (refs) {
    const tokens = refs.ns.map((n) => (refs.memory ? `m${n}` : String(n)));
    return tokens.length > 1 ? (
      <span className="cite-group">
        {tokens.map((token) => (
          <Cite key={token} token={token} memory={refs.memory} />
        ))}
      </span>
    ) : (
      <Cite token={tokens[0]} memory={refs.memory} />
    );
  }
  const url = safeHref(href);
  // Model-written markdown can carry a `javascript:` href; keep the words, drop the link.
  if (!url) return <span>{children}</span>;
  return (
    <a {...rest} href={url} target="_blank" rel="noreferrer noopener">
      {children}
    </a>
  );
}

function Table(props: React.TableHTMLAttributes<HTMLTableElement>) {
  return (
    <div className="answer__table">
      <table {...props} />
    </div>
  );
}

function markdownOptions(writing: boolean): MarkdownToJSX.Options {
  return {
    forceBlock: true,
    forceWrapper: true,
    wrapper: Fragment,
    disableParsingRawHTML: true,
    overrides: {
      a: { component: Anchor },
      table: { component: Table },
      img: { props: { loading: "lazy", referrerPolicy: "no-referrer" } },
    },
    renderRule(next, node, _renderChildren, state) {
      if (node.type === RuleType.codeBlock) {
        const lang = node.lang?.trim().toLowerCase();
        if (lang === "mermaid") return <MermaidBlock key={state.key} source={node.text} />;
        if (lang === MERMAID_INCOMPLETE) return <MermaidBlock key={state.key} source={node.text} incomplete writing={writing} />;
        const file = fileFromLang(node.lang);
        if (file) return <FileBlock key={state.key} name={file.name} text={node.text} />;
      }
      return next();
    },
  };
}

const Prose = memo(function Prose({ source, writing }: { source: string; writing: boolean }) {
  const options = useMemo(() => markdownOptions(writing), [writing]);
  return <Markdown options={options}>{source}</Markdown>;
});

type AnswerProps = CiteHandlers & {
  text: string;
  writing?: boolean;
};

/** The answer column: serif prose whose [n] citations become chips tied to the sources rail. */
export default function Answer({ text, writing, turnKey, count, sources, memoryCount, onCite, onHover }: AnswerProps) {
  const source = useMemo(() => promoteFiles(markIncompleteMermaid(linkCitations(writing ? trimPartial(text) : text))), [text, writing]);
  const handlers = useMemo(() => ({ turnKey, count, sources, memoryCount, onCite, onHover }), [turnKey, count, sources, memoryCount, onCite, onHover]);
  return (
    <CiteContext.Provider value={handlers}>
      <article className={`answer${writing ? " is-writing" : ""}`}>
        <Prose source={source} writing={!!writing} />
      </article>
    </CiteContext.Provider>
  );
}
