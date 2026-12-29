"use client";

import { FormEvent, useCallback, useEffect, useMemo, useRef, useState } from "react";
import Link from "next/link";
import Topbar from "@/components/Topbar";
import { useInstance } from "@/components/instance";
import { BookmarkIcon, CloseIcon, PlusIcon, RerunIcon } from "@/components/icons";
import { Memory, MemoryList, api, patchJson, postJson } from "@/lib/api";
import { plural, shortDate } from "@/lib/format";

const EMPTY = { title: "", content: "" };

function memoryDraft(text: string) {
  const split = text.indexOf(":");
  if (split > 0 && split <= 60) return { title: text.slice(0, split).trim(), content: text.slice(split + 1).trim() };
  return { title: "", content: text.trim() };
}

export default function MemoryPage() {
  const { settings } = useInstance();
  const [memories, setMemories] = useState<Memory[]>([]);
  const [stats, setStats] = useState<MemoryList["stats"] | null>(null);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<"all" | "auto" | "pinned" | "paused">("all");
  const [quick, setQuick] = useState("");
  const [adding, setAdding] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [editing, setEditing] = useState<Memory | null>(null);
  const editor = useRef<HTMLDialogElement>(null);
  const [draft, setDraft] = useState(EMPTY);
  const [saving, setSaving] = useState(false);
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
      if (filter === "auto" && m.kind !== "auto") return false;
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
      setQuery("");
      setFilter("all");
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
      return true;
    } catch (err) {
      setError((err as Error).message);
      return false;
    }
  }

  async function remove(memory: Memory) {
    if (!window.confirm(`Delete “${memory.title || memory.content.slice(0, 40)}”?`)) return;
    setError("");
    setNotice("");
    try {
      await api(`/api/memories/${memory.id}`, { method: "DELETE" });
      setNotice("Deleted.");
      await load();
    } catch (err) {
      setError((err as Error).message);
    }
  }

  async function clearAll() {
    if (!window.confirm("Delete all memories, including automatic summaries and manual entries? This can’t be undone.")) return;
    setError("");
    setNotice("");
    try {
      await api("/api/memories", { method: "DELETE" });
      setQuery("");
      setFilter("all");
      setNotice("Deleted all memories.");
      await load();
    } catch (err) {
      setError((err as Error).message);
    }
  }

  async function reindex() {
    setBusy(true);
    setError("");
    setNotice("");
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
    setError("");
    setNotice("");
    setEditing(memory);
    setDraft({ title: memory.title, content: memory.content });
    editor.current?.showModal();
  }

  function cancelEditor() {
    if (saving) return;
    setError("");
    editor.current?.close();
  }

  async function saveEditor(e: FormEvent) {
    e.preventDefault();
    if (!editing || saving || !draft.content.trim()) return;
    setSaving(true);
    if (await patch(editing, draft)) editor.current?.close();
    setSaving(false);
  }

  const memoryOff = settings?.memoryEnabled === false;
  const stale = stats ? stats.unindexed + stats.stale_model : 0;
  const count = shown.length < memories.length ? `${shown.length} of ${memories.length}` : plural(memories.length, "memory", "memories");

  return (
    <>
      <Topbar title="Memory" />
      <div className="page">
        <div className="page__inner">
        <header className="page__head memory-hero">
          <h1>Saved memories</h1>
          <p>
            {memoryOff
              ? "Automatic saving and recall are off. You can still add, edit or clear memories here."
              : "After each answer, Libra can automatically save or update short summaries of your preferences and facts. Edit or clear them here. Memories guide replies, never searches."}
          </p>
          {settings && (
            <div className="meta">
              <span>
                <Link href="/settings/?tab=answering">Memory settings</Link>
                {settings.memoryLocalOnly !== false ? " · Local models only" : " · Remote models allowed"}
              </span>
              {stats?.active_embedding_model && <span>Embedding: {stats.active_embedding_model}</span>}
            </div>
          )}
        </header>

        {stats && !stats.active_embedding_model && (
          <p className="callout">
            You can save and pin memories. To recall them by relevance, choose an embedding model in{" "}
            <Link href="/settings/?tab=answering">Settings → Answering</Link>.
          </p>
        )}
        {!editing && error && <p className="callout callout--error" role="alert">{error} <button type="button" onClick={load}>Reload memories</button></p>}
        {notice && <p className="callout callout--made" role="status">{notice}</p>}

        <form className="idea memory-add" onSubmit={create}>
          <PlusIcon />
          <input
            type="text"
            className="idea__input"
            value={quick}
            maxLength={561}
            onChange={(e) => setQuick(e.target.value)}
            placeholder="Language: French"
            aria-label="Remember a fact"
          />
          <button className="btn btn--primary" type="submit" disabled={adding || !quick.trim()}>
            {adding ? "Saving…" : "Remember"}
          </button>
        </form>
        <p className="memory-hint">Add a title before a colon, or just enter a fact. Libra won’t save secrets.</p>

        <div className="memory-toolbar">
          <input type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Filter memories" aria-label="Filter memories" />
          <div className="seg" role="group" aria-label="Memory filter">
            <button type="button" aria-pressed={filter === "all"} onClick={() => setFilter("all")}>All</button>
            <button type="button" aria-pressed={filter === "auto"} onClick={() => setFilter("auto")}>Automatic</button>
            <button type="button" aria-pressed={filter === "pinned"} onClick={() => setFilter("pinned")}>Pinned</button>
            <button type="button" aria-pressed={filter === "paused"} onClick={() => setFilter("paused")}>Paused</button>
          </div>
        </div>
        <div className="memory-toolbar">
          <span className="meta" role="status">
            {stats ? count : !error && "Loading memories…"}
          </span>
          <span className="topbar__spacer" />
          <button type="button" className="btn btn--quiet" onClick={reindex} disabled={busy || !stale || !stats?.active_embedding_model} title="Index memories for recall with the current embedding model">
            <RerunIcon />
            {busy ? "Indexing…" : stale ? `Re-index ${stale}` : "Re-index"}
          </button>
          <button type="button" className="btn btn--quiet btn--danger" onClick={clearAll} disabled={!memories.length}>
            Clear all…
          </button>
        </div>

        {stats && !shown.length && (
          <p className="rail__empty memory-empty">
            {memories.length ? "No memories match these filters." : "No saved memories yet. Add a fact above or use Remember on an answer."}
          </p>
        )}
        <div className="memory-list">
          {shown.map((memory) => {
            const staleMemory = !memory.embedding_model || memory.embedding_model !== stats?.active_embedding_model;
            const name = memory.title || memory.content.slice(0, 40);
            return (
              <article className={`memory-card${memory.enabled ? "" : " is-off"}`} key={memory.id}>
                <div className="memory-card__head">
                  <button
                    type="button"
                    className="pin"
                    aria-label={`Pin ${name}`}
                    aria-pressed={memory.pinned}
                    title={memory.pinned ? "Unpin" : "Pin"}
                    onClick={() => patch(memory, { pinned: !memory.pinned }, memory.pinned ? "Unpinned." : "Pinned.")}
                  >
                    <BookmarkIcon />
                  </button>
                  <div>
                    <h2>{memory.title || "Untitled memory"}</h2>
                    <p className="meta">
                      {memory.kind === "auto" ? "Automatic" : "Manual"} · <time dateTime={memory.updated_at}>updated {shortDate(memory.updated_at)}</time>
                      {!memory.enabled && " · paused"}
                      {staleMemory && " · needs indexing"}
                    </p>
                  </div>
                  <input
                    className="switch"
                    type="checkbox"
                    checked={memory.enabled}
                    aria-label={`Use ${name} in answers`}
                    title={memory.enabled ? "Pause recall" : "Resume recall"}
                    onChange={(e) => patch(memory, { enabled: e.target.checked }, e.target.checked ? "Recall resumed." : "Recall paused. Libra can still update this memory.")}
                  />
                </div>
                <p className="memory-card__content">{memory.content}</p>
                <div className="memory-card__actions">
                  {memory.source_chat_id && <Link href={`/?chat=${encodeURIComponent(memory.source_chat_id)}`}>Source thread</Link>}
                  <button type="button" onClick={() => openEditor(memory)}>Edit</button>
                  <button type="button" className="danger" onClick={() => remove(memory)}>Delete</button>
                </div>
              </article>
            );
          })}
        </div>

        <dialog
          ref={editor}
          aria-labelledby="memory-editor-title"
          className="modal memory-edit"
          onClose={() => { setEditing(null); setDraft(EMPTY); }}
          onCancel={(e) => { e.preventDefault(); cancelEditor(); }}
          onClick={(e) => { if (e.target === e.currentTarget) cancelEditor(); }}
        >
            <form onSubmit={saveEditor}>
              <div className="modal__head">
                <h2 id="memory-editor-title">Edit memory</h2>
                <button type="button" className="btn btn--quiet btn--icon" onClick={cancelEditor} disabled={saving} aria-label="Close">
                  <CloseIcon />
                </button>
              </div>
              <label>
                Title (optional, up to 60 characters)
                <input type="text" autoFocus disabled={saving} value={draft.title} maxLength={60} onChange={(e) => setDraft({ ...draft, title: e.target.value })} />
              </label>
              <label>
                {editing?.kind === "auto" ? "Summary" : "Fact"} (up to 500 characters)
                <textarea className="field" disabled={saving} value={draft.content} maxLength={500} rows={5} onChange={(e) => setDraft({ ...draft, content: e.target.value })} />
              </label>
              {editing && error && <p className="callout callout--error" role="alert">{error}</p>}
              <div className="modal__actions">
                <button type="button" className="btn btn--quiet" onClick={cancelEditor} disabled={saving}>Cancel</button>
                <button type="submit" className="btn btn--primary" disabled={saving || !draft.content.trim()}>{saving ? "Saving…" : "Save memory"}</button>
              </div>
            </form>
        </dialog>
        </div>
      </div>
    </>
  );
}
