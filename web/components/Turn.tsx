"use client";

import { memo, useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import Link from "next/link";
import Answer from "@/components/Answer";
import { SentImages } from "@/components/ImageStrip";
import { MediaStrip, Widget } from "@/components/Widgets";
import { CopyIcon, DownloadIcon, Mark } from "@/components/icons";
import type { FileRef, SearchResult } from "@/lib/api";
import { postJson } from "@/lib/api";
import { copyText, download } from "@/lib/clipboard";
import { answerMarkdown } from "@/lib/cite";
import { modelLabel, plural, sameQuestionKey, seconds, slug, stamp, toDate } from "@/lib/format";
import { Turn, hasReferences, isStreaming, mediaOf, memoriesOf, relatedOf, researchOf, retrievalTerminal, sourcesOf, statsOf, widgetsOf } from "@/lib/turn";

function Thinking({ text, live }: { text: string; live: boolean }) {
  const box = useRef<HTMLPreElement>(null);
  const [open, setOpen] = useState(live);
  const wasLive = useRef(live);
  useLayoutEffect(() => {
    if (wasLive.current !== live) {
      wasLive.current = live;
      setOpen(live);
    }
  }, [live]);
  useLayoutEffect(() => {
    const el = box.current;
    if (el && open) el.scrollTop = el.scrollHeight;
  }, [text, open]);
  if (!text.trim()) return null;
  return (
    <details className="think" open={open}>
      <summary
        onClick={(e) => {
          e.preventDefault();
          setOpen((v) => !v);
        }}
      >
        Thinking
      </summary>
      <pre ref={box}>{text}</pre>
    </details>
  );
}

function Stages({ turn, count, onStop }: { turn: Turn; count: number; onStop: () => void }) {
  const p = turn.phase;
  const docs = turn.files.length > 0;
  const found = hasReferences(turn.blocks);
  const skipped = turn.blocks.some((b) => b.type === "answered" && b.data?.need_web_search === false);

  const research = researchOf(turn.blocks);
  const planning = p === "search" && !docs && !skipped && research.queries.length === 0;

  let reading = "Reading sources";
  if (docs) reading = p === "write" ? "Read your files" : "Reading your files";
  else if (found && count === 0) reading = skipped ? "No search needed" : "No sources found";
  else if (found) reading = p === "write" ? `Read ${plural(count, "source")}` : `Reading ${plural(count, "source")}`;

  return (
    <div className="stages" aria-live="polite">
      <span className="stage" data-state={p === "search" ? "active" : "done"}>
        <i className="stage__led" />
        {turn.locating
          ? "Getting your location"
          : docs
            ? "Searching your files"
            : planning
              ? "Deciding what to search"
              : !found && research.step === "filter"
                ? "Filtering sources"
                : !found && research.step === "rerank"
                  ? "Reranking sources"
                  : "Searching the web"}
      </span>
      <span className="stage__sep">/</span>
      <span className="stage" data-state={p === "search" ? "idle" : p === "read" ? "active" : "done"}>
        <i className="stage__led" />
        {reading}
      </span>
      <span className="stage__sep">/</span>
      <span className="stage" data-state={p === "write" ? "active" : "idle"}>
        <i className="stage__led" />
        Writing
      </span>
      <span className="topbar__spacer" />
      <button className="btn btn--quiet" onClick={onStop}>
        Stop
      </button>
    </div>
  );
}

function Actions({ turn, sources, chatId }: { turn: Turn; sources: SearchResult[]; chatId: string }) {
  const [copied, setCopied] = useState(false);
  const [remembering, setRemembering] = useState(false);
  const [title, setTitle] = useState("");
  const [fact, setFact] = useState("");
  const [memoryError, setMemoryError] = useState("");
  const [remembered, setRemembered] = useState(false);

  async function remember() {
    if (!fact.trim()) return;
    setMemoryError("");
    try {
      await postJson("/api/memories", {
        kind: "fact",
        title: title.trim(),
        content: fact.trim(),
        source_chat_id: chatId,
        source_message_id: turn.key,
      });
      setRemembered(true);
      setRemembering(false);
      setFact("");
      setTitle("");
    } catch (e) {
      setMemoryError((e as Error).message);
    }
  }
  return (
    <div className="answer-actions">
      <button
        className="btn btn--quiet"
        onClick={async () => {
          await copyText(answerMarkdown(turn.answer, sources));
          setCopied(true);
          window.setTimeout(() => setCopied(false), 1600);
        }}
      >
        <CopyIcon />
        {copied ? "Copied" : "Copy with citations"}
      </button>
        <button
          className="btn btn--quiet"
          onClick={() => download(`${slug(turn.question)}.md`, answerMarkdown(turn.answer, sources, turn.question), "text/markdown;charset=utf-8")}
        >
        <DownloadIcon />
        Export .md
      </button>
      <button
        className="btn btn--quiet"
        title="Save a fact manually"
        aria-expanded={remembering}
        onClick={() => {
          const selected = window.getSelection()?.toString().trim() ?? "";
          if (selected) setFact(selected.slice(0, 500));
          setRemembering(true);
        }}
      >
        {remembered ? "Remember another" : "Remember"}
      </button>
      {remembering && (
        <div
          className="remember-pop"
          onKeyDown={(e) => {
            if (e.key === "Escape") setRemembering(false);
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) remember();
          }}
        >
          <label>
            Title
            <input type="text" value={title} maxLength={60} onChange={(e) => setTitle(e.target.value)} placeholder="Short label" />
          </label>
          <label>
            Fact
            <textarea className="field" value={fact} maxLength={500} rows={3} onChange={(e) => setFact(e.target.value)} placeholder="Write the exact fact to remember" autoFocus />
          </label>
          {memoryError && <p className="remember-pop__error" role="alert">{memoryError}</p>}
          <div>
            <button type="button" className="btn btn--quiet" onClick={() => setRemembering(false)}>Cancel</button>
            <button type="button" className="btn btn--primary" onClick={remember} disabled={!fact.trim()}>Save memory</button>
          </div>
        </div>
      )}
    </div>
  );
}

type TurnProps = {
  turn: Turn;
  chatId: string;
  index: number;
  last: boolean;
  busy: boolean;
  fileNames: Map<string, string>;
  fileRefs: Map<string, FileRef>;
  /** questions already asked in this thread (sameQuestionKey), so suggestions don't repeat them */
  asked: Set<string>;
  minHeight?: number;
  register: (key: string, el: HTMLElement | null) => void;
  onCite: (index: number, n: string) => void;
  onHover: (index: number, n: string | null) => void;
  onFollowUp: (question: string) => void;
  onStop: () => void;
  onRetry: (index: number) => void;
};

function TurnView({ turn, chatId, index, last, busy, fileNames, fileRefs, asked, minHeight, register, onCite, onHover, onFollowUp, onStop, onRetry }: TurnProps) {
  const sources = useMemo(() => sourcesOf(turn.blocks), [turn.blocks]);
  const terminal = retrievalTerminal(turn.blocks);
  const streaming = isStreaming(turn.phase);
  const stats = statsOf(turn);
  const related = relatedOf(turn.blocks).filter((q) => !asked.has(sameQuestionKey(q)));
  const widgets = widgetsOf(turn.blocks);
  const images = mediaOf(turn.blocks, "images");
  const videos = mediaOf(turn.blocks, "videos");
  const docs = turn.files.length > 0;
  const memories = memoriesOf(turn.blocks);
  const research = researchOf(turn.blocks);
  const depthName = research.depth === "fast" ? "Fast" : research.depth === "deep" ? "Deep" : research.depth ? "Balance" : "";
  const Question = index === 0 ? "h1" : "h2";

  const cite = useCallback((n: string) => onCite(index, n), [onCite, index]);
  const hoverCite = useCallback((n: string | null) => onHover(index, n), [onHover, index]);
  const ref = useCallback((el: HTMLElement | null) => register(turn.key, el), [register, turn.key]);

  const searched =
    !docs && stats.searchQuery && sameQuestionKey(stats.searchQuery) !== sameQuestionKey(turn.question) ? stats.searchQuery : "";
  const fileList = turn.files.map((id) => fileNames.get(id)).filter(Boolean).join(", ");
  const attachedFiles = turn.files.map((id) => fileRefs.get(id)).filter((f): f is FileRef => !!f);
  const sent = toDate(turn.askedAt);
  const when = streaming ? "just now" : stamp(sent);

  return (
    <section className="turn" data-turn={index} ref={ref} style={minHeight ? { minHeight } : undefined}>
      {turn.question && (
        <div className={`ask${streaming ? " is-sent" : ""}`}>
          <div className="ask__bubble">
            <SentImages files={attachedFiles} />
            <Question className="ask__q">{turn.question}</Question>
          </div>
          {(when || docs) && (
            <div className="ask__meta">
              {when && (
                <time className="meta" dateTime={sent?.toISOString()}>
                  {when}
                </time>
              )}
              {docs && (
                <span className="meta" title={fileList}>
                  {plural(turn.files.length, "file")}
                </span>
              )}
            </div>
          )}
        </div>
      )}

      <div className="reply">
        <div className="reply__head">
          <span className="reply__avatar">
            <Mark size={13} stroke={1.8} />
          </span>
          <div className="reply__by">
            <span className="reply__who">Libra</span>
            {!streaming && turn.phase !== "error" && (
              <>
                {!docs && hasReferences(turn.blocks) && <span className="meta">{plural(sources.length, "source")}</span>}
                {memories.length > 0 && <span className="meta">{plural(memories.length, "memory", "memories")} recalled</span>}
                {stats.elapsedMs != null && (
                  <span className="meta">
                    {seconds(stats.elapsedMs)}
                    {stats.model ? ` · ${modelLabel(stats.model)}` : ""}
                  </span>
                )}
                {research.queries.length > 0 ? (
                  <span className="meta" title={research.queries.join("\n")}>
                    {depthName} · {plural(research.queries.length, "search")}
                  </span>
                ) : (
                  searched && (
                    <span className="meta" title="What the engine searched for">
                      searched “{searched}”
                    </span>
                  )
                )}
                {stats.memorySkipped === "embedding_unavailable" && memories.length === 0 && <span className="meta">memory recall unavailable</span>}
                {turn.phase === "stopped" && <span className="meta">stopped early</span>}
              </>
            )}
          </div>
        </div>

        {streaming && !terminal && <Stages turn={turn} count={sources.length} onStop={onStop} />}
        {streaming && research.queries.length > 0 && (
          <div className="research">
            <p className="kicker">
              {depthName}
              {research.rounds > 1 ? ` · round ${research.round} of ${research.rounds}` : ""}
            </p>
            <ul>
              {research.queries.map((q) => (
                <li key={q}>{q}</li>
              ))}
            </ul>
          </div>
        )}
        <Thinking text={turn.thought || ""} live={streaming} />

        {widgets.map((b, i) => (
          <Widget key={i} block={b} />
        ))}
        {images.length > 0 && <MediaStrip items={images} kind="images" />}
        {videos.length > 0 && <MediaStrip items={videos} kind="videos" />}

        {turn.answer && (
          <Answer text={turn.answer} writing={turn.phase === "write"} turnKey={turn.key} count={sources.length} sources={sources} memoryCount={memories.length} onCite={cite} onHover={hoverCite} />
        )}

        {terminal ? (
          <div className="callout" role="status">
            {terminal.message}
            {terminal.retry && (
              <div><button type="button" className="btn" onClick={() => onRetry(index)} disabled={busy}>Try again</button></div>
            )}
            {terminal.settings && (
              <div><Link className="btn" href="/settings/?tab=search">Open search settings</Link></div>
            )}
          </div>
        ) : turn.phase === "error" && (
          <div className="callout callout--error" role="alert">
            <b>This answer didn’t finish.</b> {turn.error}
            {last && (
              <div>
                <button className="btn" onClick={() => onRetry(index)} disabled={busy}>
                  Try again
                </button>
              </div>
            )}
          </div>
        )}
        {!terminal && turn.phase === "done" && !turn.answer && !widgets.length && <p className="callout">No answer came back for this question.</p>}

        {!streaming && turn.answer && <Actions turn={turn} sources={sources} chatId={chatId} />}
      </div>

      {last && !streaming && related.length > 0 && (
        <nav className="followups" aria-label="Follow-up questions">
          <p className="kicker">Keep pulling the thread</p>
          <ul>
            {related.map((q) => (
              <li key={q}>
                <button type="button" onClick={() => onFollowUp(q)} disabled={busy}>
                  {q}
                </button>
              </li>
            ))}
          </ul>
        </nav>
      )}
    </section>
  );
}

export default memo(TurnView);
