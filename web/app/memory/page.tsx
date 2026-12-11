"use client";

import { FormEvent, useCallback, useEffect, useMemo, useState } from "react";
import Link from "next/link";
import Topbar from "@/components/Topbar";
import { useInstance } from "@/components/instance";
import { CloseIcon, PlusIcon, RerunIcon } from "@/components/icons";
import { Memory, MemoryList, api, patchJson, postJson } from "@/lib/api";
import { shortDate } from "@/lib/format";

const EMPTY = { title: "", content: "" };

function memoryDraft(text: string) {
  const split = text.indexOf(":");
  if (split > 0 && split < 60) return { title: text.slice(0, split).trim(), content: text.slice(split + 1).trim() };
  return { title: "", content: text.trim() };
}

export default function MemoryPage() {
  const { settings } = useInstance();
  const [memories, setMemories] = useState<Memory[]>([]);
  const [stats, setStats] = useState<MemoryList["stats"] | null>(null);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<"all" | "pinned" | "paused">("all");
  const [quick, setQuick] = useState("");
  const [adding, setAdding] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [editing, setEditing] = useState<Memory | null>(null);
  const [draft, setDraft] = useState(EMPTY);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      const data = await api<MemoryList>("/api/memories");
      setMemories(data.memories);
      setStats(data.stats);
      setError("");
    } catch (e) {
      setError((e as Error).message);
    }
  }, []);

  useEffect(() => {
    document.title = "Memory — Libra";
    load();
  }, [load]);

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    const rows = memories.filter((m) => {
      if (filter === "pinned" && !m.pinned) return false;
      if (filter === "paused" && m.enabled) return false;
      return !q || `${m.title} ${m.content}`.toLowerCase().includes(q);
    });
    return [...rows].sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.updated_at.localeCompare(a.updated_at));
  }, [memories, query, filter]);

  async function create(e: FormEvent) {
    e.preventDefault();
    const body = memoryDraft(quick);
    if (!body.content || adding) return;
    setAdding(true);
    setError("");
    setNotice("");
    try {
      await postJson("/api/memories", { kind: "fact", ...body });
      setQuick("");
      setNotice("Saved.");
      await load();
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setAdding(false);
    }
  }

  async function patch(memory: Memory, body: Record<string, unknown>, message = "Saved.") {
    setError("");
    setNotice("");
    try {
      await patchJson(`/api/memories/${memory.id}`, body);
      setNotice(message);
      await load();
    } catch (err) {
      setError((err as Error).message);
    }
  }

  async function remove(memory: Memory) {
    if (!window.confirm(`Delete “${memory.title || memory.content.slice(0, 40)}”?`)) return;
    setError("");
    try {
      await api(`/api/memories/${memory.id}`, { method: "DELETE" });
      setNotice("Deleted.");
      await load();
    } catch (err) {
      setError((err as Error).message);
    }
  }

  async function clearAll() {
    if (!window.confirm("Delete every saved memory? This cannot be undone.")) return;
    setError("");
    try {
      await api("/api/memories", { method: "DELETE" });
      setNotice("Deleted all memories.");
      await load();
    } catch (err) {
      setError((err as Error).message);
    }
  }

  async function reindex() {
    setBusy(true);
    setError("");
    try {
      const res = await postJson<{ reindexed: number }>("/api/memories/reindex");
      setNotice(`Re-indexed ${res.reindexed} ${res.reindexed === 1 ? "memory" : "memories"}.`);
      await load();
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setBusy(false);
    }
  }

  function openEditor(memory: Memory) {
    setEditing(memory);
    setDraft({ title: memory.title, content: memory.content });
  }

  async function saveEditor(e: FormEvent) {
    e.preventDefault();
    if (!editing) return;
    await patch(editing, draft);
    setEditing(null);
  }

  const memoryOff = settings?.memoryEnabled === false;
  const stale = stats ? stats.unindexed + stats.stale_model : 0;

  return (
    <>
      <Topbar title="Memory" />
      <div className="page">
        <div className="page__inner">
        <header className="memory-hero">
          <div>
            <p className="kicker">Saved memory</p>
            <h1>Memory</h1>
            <p>
              Explicit facts recalled while answers are written — never in search planning.
              {settings?.defaultEmbeddingModel ? ` Embedded by ${settings.defaultEmbeddingModel}.` : " No embedding model is configured yet."}
              {settings?.memoryLocalOnly !== false ? " Local-only recall is on." : " Local-only recall is off."}
            </p>
          </div>
          {stats && (
            <div className="memory-stats" aria-label="Memory index status">
              <b>{stats.total}</b>
              <span>{stats.total === 1 ? "memory" : "memories"}</span>
              {stale > 0 && <em>{stale} need indexing</em>}
            </div>
          )}
        </header>

        {memoryOff && (
          <p className="callout">
            Memory is off in <Link href="/settings/?tab=answering">Settings → Answering</Link>, so these facts are saved but not recalled.
          </p>
        )}
        {stats && !stats.active_embedding_model && (
          <p className="callout">
            No embedding model is configured. Facts can be saved and pinned, but semantic recall stays off until you pick one in{" "}
            <Link href="/settings/?tab=answering">Settings → Answering</Link>.
          </p>
        )}
        {stats?.active_embedding_model && stale > 0 && (
          <p className="callout memory-callout--warn">
            {stale} {stale === 1 ? "memory needs" : "memories need"} indexing.{" "}
            <button type="button" className="btn btn--quiet" onClick={reindex} disabled={busy}>{busy ? "Re-indexing…" : `Re-index ${stale}`}</button>
          </p>
        )}
        {error && <p className="callout callout--error" role="alert">{error} <button type="button" onClick={load}>Retry</button></p>}
        {notice && <p className="callout callout--made">{notice}</p>}

        <form className="idea memory-add" onSubmit={create}>
          <PlusIcon />
          <input
            className="idea__input"
            value={quick}
            maxLength={560}
            onChange={(e) => setQuick(e.target.value)}
            placeholder='Remember a fact — optionally "Title: fact"'
            aria-label="Remember a fact"
          />
          <button className="btn btn--primary" type="submit" disabled={adding || !quick.trim()}>
            {adding ? "Saving…" : "Remember"}
          </button>
        </form>
        <p className="memory-hint">Secrets are refused. Use a short title before a colon when the fact needs a name.</p>

        <div className="memory-toolbar">
          <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Filter memories" aria-label="Filter memories" />
          <div className="seg" role="group" aria-label="Memory filter">
            <button type="button" aria-pressed={filter === "all"} onClick={() => setFilter("all")}>All</button>
            <button type="button" aria-pressed={filter === "pinned"} onClick={() => setFilter("pinned")}>Pinned</button>
            <button type="button" aria-pressed={filter === "paused"} onClick={() => setFilter("paused")}>Paused</button>
          </div>
          <button type="button" className="btn btn--quiet" onClick={reindex} disabled={busy || !stale} title="Embed memories missing vectors or using another embedding model">
            <RerunIcon />
            {busy ? "Indexing…" : stale ? `Re-index ${stale}` : "Re-index"}
          </button>
          <span className="topbar__spacer" />
          <button type="button" className="btn btn--quiet btn--danger" onClick={clearAll} disabled={!memories.length}>
            Clear all…
          </button>
        </div>

        {!shown.length && <p className="rail__empty memory-empty">No memories yet. Write one stable fact above — preferences, environment, or decisions worth recalling.</p>}
        <div className="memory-list">
          {shown.map((memory) => {
            const staleMemory = !memory.embedding_model || memory.embedding_model !== stats?.active_embedding_model;
            return (
              <article className={`memory-card${memory.pinned ? " is-pinned" : ""}${memory.enabled ? "" : " is-off"}`} key={memory.id}>
                <div className="memory-card__head">
                  <button type="button" className={`pin${memory.pinned ? " is-on" : ""}`} title={memory.pinned ? "Unpin" : "Pin"} onClick={() => patch(memory, { pinned: !memory.pinned }, memory.pinned ? "Unpinned." : "Pinned.")}>
                    ●
                  </button>
                  <div>
                    <h2>{memory.title || "Untitled fact"}</h2>
                    <p className="meta">updated {shortDate(memory.updated_at)}{staleMemory ? " · needs indexing" : ""}</p>
                  </div>
                  <input className="switch" type="checkbox" checked={memory.enabled} title={memory.enabled ? "Disable memory" : "Enable memory"} onChange={(e) => patch(memory, { enabled: e.target.checked }, e.target.checked ? "Enabled." : "Disabled.")} />
                </div>
                <p className="memory-card__content">{memory.content}</p>
                <div className="memory-card__actions">
                  {memory.source_chat_id && <Link href={`/?chat=${encodeURIComponent(memory.source_chat_id)}`}>source thread</Link>}
                  <button type="button" onClick={() => openEditor(memory)}>Edit</button>
                  <button type="button" className="danger" onClick={() => remove(memory)}>Delete</button>
                </div>
              </article>
            );
          })}
        </div>

        {editing && (
          <div className="modal-scrim" onClick={() => setEditing(null)}>
            <form className="modal memory-edit" onClick={(e) => e.stopPropagation()} onSubmit={saveEditor}>
              <div className="modal__head">
                <h2>Edit memory</h2>
                <button type="button" className="btn btn--quiet btn--icon" onClick={() => setEditing(null)} aria-label="Close">
                  <CloseIcon />
                </button>
              </div>
              <label>
                Title
                <input value={draft.title} maxLength={60} onChange={(e) => setDraft({ ...draft, title: e.target.value })} />
              </label>
              <label>
                Fact
                <textarea value={draft.content} maxLength={500} rows={5} onChange={(e) => setDraft({ ...draft, content: e.target.value })} />
              </label>
              <div className="modal__actions">
                <button type="button" className="btn btn--quiet" onClick={() => setEditing(null)}>Cancel</button>
                <button type="submit" className="btn btn--primary" disabled={!draft.content.trim()}>Save memory</button>
              </div>
            </form>
          </div>
        )}
        </div>
      </div>
    </>
  );
}
