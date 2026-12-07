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

type CiteHandlers = {
  turnKey: string;
  /** sources available to this answer; citations past it have nothing to point at */
  count: number;
  onCite: (n: number) => void;
  onHover: (n: number | null) => void;
};

const CiteContext = createContext<CiteHandlers | null>(null);

function Cite({ n }: { n: number }) {
  const ctx = useContext(CiteContext);
  const lit = useLit(`${ctx?.turnKey}:${n}`);
  const missing = !ctx || n > ctx.count;
  if (missing) {
    return (
      <span className="cite" data-missing="" title="No matching source">
        {n}
      </span>
    );
  }
  return (
    <button
      type="button"
      className={`cite${lit ? " is-lit" : ""}`}
      aria-label={`Source ${n}`}
      onMouseEnter={() => ctx.onHover(n)}
      onMouseLeave={() => ctx.onHover(null)}
      onFocus={() => ctx.onHover(n)}
      onBlur={() => ctx.onHover(null)}
      onClick={() => ctx.onCite(n)}
    >
      {n}
    </button>
  );
}

function Anchor({ href, children, ...rest }: { href?: string; children?: React.ReactNode }) {
  const refs = parseCiteHref(href);
  if (refs) {
    return refs.length > 1 ? (
      <span className="cite-group">
        {refs.map((n) => (
          <Cite key={n} n={n} />
        ))}
      </span>
    ) : (
      <Cite n={refs[0]} />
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
export default function Answer({ text, writing, turnKey, count, onCite, onHover }: AnswerProps) {
  const source = useMemo(() => promoteFiles(markIncompleteMermaid(linkCitations(writing ? trimPartial(text) : text))), [text, writing]);
  const handlers = useMemo(() => ({ turnKey, count, onCite, onHover }), [turnKey, count, onCite, onHover]);
  return (
    <CiteContext.Provider value={handlers}>
      <article className={`answer${writing ? " is-writing" : ""}`}>
        <Prose source={source} writing={!!writing} />
      </article>
    </CiteContext.Provider>
  );
}
