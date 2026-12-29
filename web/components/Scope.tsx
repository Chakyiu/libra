"use client";

import { useCallback, useRef, useState } from "react";
import type { ClipboardEvent, DragEvent } from "react";
import { ChevronDownIcon, ClipIcon } from "@/components/icons";
import { useAnswerModel, useInstance } from "@/components/instance";
import { useThreads } from "@/components/threads";
import { FileRef, deleteFile, ensureChat, isImageRef, uploadFiles, uuid } from "@/lib/api";
import { dropImagePreview, moveImagePreview, seedImagePreview } from "@/lib/imagePreviews";
import { modelLabel } from "@/lib/format";
import { setPref, usePref } from "@/lib/prefs";

const IMAGE = /\.(png|jpe?g|gif|webp|bmp)$/i;

export function isImageFile(file: File) {
  return file.type.startsWith("image/") || IMAGE.test(file.name);
}

/** The memory chip and the request must agree, including on the first ask from home. */
export function hasSelectedDocument(files: FileRef[], selected: string[]) {
  return files.some((f) => selected.includes(f.id) && !isImageRef(f));
}

/**
 * Files attached to a thread and which of them the next question is scoped to.
 * The server answers from the selected files instead of searching, so "Web" means "no files selected".
 */
export function useAttachments(chatId: string) {
  const { reload } = useThreads();
  const { settings } = useInstance();
  const [files, setFiles] = useState<FileRef[]>([]);
  const [selected, setSelected] = useState<string[]>([]);
  const [uploading, setUploading] = useState(false);
  const [error, setError] = useState("");
  const filesRef = useRef<FileRef[]>([]);
  const droppedPending = useRef(new Set<string>());
  filesRef.current = files;

  const attach = useCallback(
    async (incoming: File[]) => {
      let picked = incoming.filter((f) => f.size > 0);
      if (!picked.length) return;
      const docs = picked.filter((f) => !isImageFile(f));
      let note = "";
      if (docs.length && settings && !settings.defaultEmbeddingModel) {
        note = "Text files are read with an embedding model — pick one in Settings → Answering first.";
        picked = picked.filter(isImageFile);
        if (!picked.length) {
          setError(note);
          return;
        }
      }

      const staged = picked.map((file, index) => ({
        file,
        tempId: `local-${uuid()}-${index}`,
        preview: isImageFile(file) ? URL.createObjectURL(file) : "",
      }));
      const optimistic = staged
        .filter((item) => item.preview)
        .map((item) => ({
          id: item.tempId,
          name: item.file.name,
          kind: "image",
          mime: item.file.type || "image/png",
          pending: true,
        }));
      for (const item of staged) if (item.preview) seedImagePreview(item.tempId, item.preview);
      if (optimistic.length) {
        setFiles((fs) => [...fs, ...optimistic]);
        setSelected((sel) => [...sel, ...optimistic.map((f) => f.id)]);
      }

      setUploading(true);
      setError(note);
      try {
        await ensureChat(chatId);
        const res = await uploadFiles(chatId, picked);
        if (res.files.length !== picked.length) throw new Error("the server stored nothing");
        const uploaded = res.files.map((f, index) => {
          const item = staged[index];
          if (item?.preview) moveImagePreview(item.tempId, f.id);
          return {
            ...f,
            kind: f.kind || (item && isImageFile(item.file) ? "image" : "text"),
            mime: f.mime || "",
          };
        });
        const realByTemp = new Map(staged.map((item, index) => [item.tempId, uploaded[index]?.id ?? ""]));
        const kept: typeof uploaded = [];
        for (const [index, file] of uploaded.entries()) {
          const item = staged[index];
          if (item && droppedPending.current.has(item.tempId)) {
            droppedPending.current.delete(item.tempId);
            void deleteFile(file.id).catch(() => {});
            continue;
          }
          kept.push(file);
        }
        const keptIds = new Set(kept.map((f) => f.id));
        const tempIds = new Set(staged.map((item) => item.tempId));
        setFiles((fs) => [...fs.filter((f) => !tempIds.has(f.id)), ...kept]);
        setSelected((sel) => {
          const next: string[] = [];
          for (const id of sel) {
            const real = realByTemp.get(id);
            if (!real) {
              next.push(id);
            } else if (keptIds.has(real)) {
              next.push(real);
            }
          }
          for (const [index, file] of uploaded.entries()) {
            const item = staged[index];
            if (!keptIds.has(file.id) || item?.preview) continue;
            if (!next.includes(file.id)) next.push(file.id);
          }
          return next;
        });
        reload();
      } catch (e: any) {
        for (const item of staged) if (item.preview) dropImagePreview(item.tempId);
        const tempIds = new Set(staged.map((item) => item.tempId));
        setFiles((fs) => fs.filter((f) => !tempIds.has(f.id)));
        setSelected((sel) => sel.filter((id) => !tempIds.has(id)));
        const message = e?.name === "AbortError" ? "timed out" : e.message;
        setError(`Couldn’t read that file — ${message}`);
      } finally {
        setUploading(false);
      }
    },
    [chatId, reload, settings],
  );

  const remove = useCallback(
    async (id: string) => {
      const file = filesRef.current.find((f) => f.id === id);
      if (!file) return;
      if (file.pending) {
        droppedPending.current.add(id);
        setFiles((fs) => fs.filter((f) => f.id !== id));
        setSelected((sel) => sel.filter((x) => x !== id));
        dropImagePreview(id);
        return;
      }
      try {
        await deleteFile(id);
      } catch (e: any) {
        setError(`Couldn't remove that image — ${e?.message || "the server refused"}`);
        return;
      }
      setFiles((fs) => fs.filter((f) => f.id !== id));
      setSelected((sel) => sel.filter((x) => x !== id));
      dropImagePreview(id);
      reload();
    },
    [reload],
  );

  return { files, setFiles, selected, setSelected, uploading, error, setError, attach, remove };
}

/** Drop files onto a composer. `over` is true while a file is hovering and the drop is allowed. */
export function useFileDrop(onDropFiles: (files: File[]) => void, disabled: boolean) {
  const [over, setOver] = useState(false);
  const depth = useRef(0);

  const onDragEnter = (e: DragEvent) => {
    if (!Array.from(e.dataTransfer.types).includes("Files")) return;
    e.preventDefault();
    depth.current += 1;
    if (!disabled) setOver(true);
  };
  const onDragOver = (e: DragEvent) => {
    if (!Array.from(e.dataTransfer.types).includes("Files")) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = disabled ? "none" : "copy";
  };
  const onDragLeave = (e: DragEvent) => {
    e.preventDefault();
    depth.current = Math.max(0, depth.current - 1);
    if (depth.current === 0) setOver(false);
  };
  const onDrop = (e: DragEvent) => {
    e.preventDefault();
    depth.current = 0;
    setOver(false);
    if (disabled) return;
    const files = Array.from(e.dataTransfer.files ?? []);
    if (files.length) onDropFiles(files);
  };

  return { over, onDragEnter, onDragOver, onDragLeave, onDrop };
}

/** A screenshot paste has no real filename. `image.png` is the name the browser invents. */
const GENERIC_PASTE_NAME = /^(image\.(png|jpe?g|gif|webp|bmp)|blob)$/i;

const PASTE_EXT: Record<string, string> = {
  "image/png": "png",
  "image/jpeg": "jpg",
  "image/jpg": "jpg",
  "image/gif": "gif",
  "image/webp": "webp",
  "image/bmp": "bmp",
};

function clipboardImages(data: DataTransfer | null): File[] {
  if (!data) return [];
  const fromItems: File[] = [];
  for (const item of Array.from(data.items ?? [])) {
    if (item.kind !== "file") continue;
    if (item.type && !item.type.startsWith("image/")) continue;
    const file = item.getAsFile();
    if (file && file.size > 0 && isImageFile(file)) fromItems.push(file);
  }
  if (fromItems.length) return fromItems;
  return Array.from(data.files ?? []).filter((f) => isImageFile(f) && f.size > 0);
}

let pasted = 0;

function namedPaste(file: File, total: number): File {
  if (file.name && !GENERIC_PASTE_NAME.test(file.name)) return file;
  const ext = PASTE_EXT[file.type] || "png";
  const n = ++pasted;
  const label = n === 1 && total === 1 ? "" : ` ${n}`;
  return new File([file], `Pasted image${label}.${ext}`, {
    type: file.type || "image/png",
    lastModified: file.lastModified,
  });
}

/**
 * Attach images from a paste. Words still land in the box.
 * A screenshot has no text, so that paste is cancelled — otherwise some browsers
 * drop the invented filename into the question.
 */
export function onPasteImages(
  e: ClipboardEvent<HTMLTextAreaElement>,
  onAttach: (files: File[]) => void,
  disabled: boolean,
) {
  const data = e.clipboardData;
  if (!data) return;
  // Read the text first. Some browsers clear it once the image item is taken.
  const text = data.getData("text/plain").trim();
  const raw = clipboardImages(data);
  if (!raw.length) return;
  if (!text || raw.some((f) => f.name === text)) e.preventDefault();
  if (!disabled) onAttach(raw.map((file) => namedPaste(file, raw.length)));
}

type ScopeProps = {
  files: FileRef[];
  selected: string[];
  onSelect: (ids: string[]) => void;
  onAttach: (files: File[]) => void;
  uploading: boolean;
  disabled?: boolean;
};

export default function Scope({ files, selected, onSelect, onAttach, uploading, disabled }: ScopeProps) {
  const input = useRef<HTMLInputElement>(null);
  const { models, settings } = useInstance();
  const [model, setModel] = useAnswerModel();
  const depth = usePref("depth");
  const mode = usePref("mode");
  const memory = usePref("memory");
  const documentMode = hasSelectedDocument(files, selected);
  const memoryOff = settings?.memoryEnabled === false;
  const toggle = (id: string) => onSelect(selected.includes(id) ? selected.filter((x) => x !== id) : [...selected, id]);

  return (
    <div className="scope">
      <div className="chips" role="group" aria-label="Answer from">
        <button
          type="button"
          className="chip"
          aria-pressed={selected.length === 0}
          onClick={() => onSelect([])}
          disabled={disabled}
          title="Search the web for the answer"
        >
          <i className="chip__led" />
          Web
        </button>
        {files.filter((f) => !isImageRef(f)).map((f) => (
          <button
            key={f.id}
            type="button"
            className="chip chip--file"
            aria-pressed={selected.includes(f.id)}
            onClick={() => toggle(f.id)}
            disabled={disabled}
            title={`Answer from ${f.name}`}
          >
            <i className="chip__led" />
            <span>{f.name}</span>
          </button>
        ))}
        <button
          type="button"
          className="chip chip--memory"
          aria-pressed={memory && !documentMode && !memoryOff}
          onClick={() => setPref("memory", !memory)}
          disabled={disabled || documentMode || memoryOff}
          title={
            memoryOff
              ? "Memory is off in Settings → Answering"
              : documentMode
                ? "Automatic saving and recall pause when answering from attached documents"
                : "Recall memories in answers and save short summaries afterward"
          }
        >
          <i className="chip__led" />
          {documentMode ? "Memory paused" : "Memory"}
        </button>
        <button
          type="button"
          className="chip chip--action"
          onClick={() => input.current?.click()}
          disabled={disabled || uploading}
          title="Attach a text file, PDF, Word document, or image. You can also drop it on the box or paste an image into it."
        >
          <ClipIcon />
          {uploading ? "Reading…" : "Attach"}
        </button>
        <input
          ref={input}
          type="file"
          multiple
          hidden
          accept="image/*,.png,.jpg,.jpeg,.gif,.webp,.bmp,.txt,.md,.csv,.pdf,.docx,text/plain,application/pdf"
          onChange={(e) => {
            // copy first: clearing the input empties its live FileList
            const picked = Array.from(e.target.files ?? []);
            e.target.value = "";
            onAttach(picked);
          }}
        />
        <label
          className="chip chip--select"
          title="The fast model plans the first search, then decides the next round from what came back. It drops sources that do not help, and the rerank model orders what is left. Fast is one round, Balance is two, Deep is three."
        >
          <span className="sr-only">Search depth</span>
          <select
            value={depth}
            disabled={disabled}
            onChange={(e) => {
              const v = e.target.value;
              if (v === "fast" || v === "balance" || v === "deep") setPref("depth", v);
            }}
          >
            <option value="fast">Fast search</option>
            <option value="balance">Balance search</option>
            <option value="deep">Deep search</option>
          </select>
          <ChevronDownIcon />
        </label>
        <label
          className="chip chip--select"
          title="A short answer leads with the result and stops. A discussion report plans 4–6 sections from the same research and writes them one after another — longer to read, slower to write, still cited."
        >
          <span className="sr-only">Answer length</span>
          <select
            value={mode}
            disabled={disabled}
            onChange={(e) => {
              const v = e.target.value;
              if (v === "answer" || v === "discussion") setPref("mode", v);
            }}
          >
            <option value="answer">Short answer</option>
            <option value="discussion">Discussion report</option>
          </select>
          <ChevronDownIcon />
        </label>
      </div>
      {models.chat.length > 0 && (
        <label className="chip chip--select scope__model" title="Answer model">
          <span className="sr-only">Answer model</span>
          <select value={model} onChange={(e) => setModel(e.target.value)} disabled={disabled}>
            {models.chat.map((m) => (
              <option key={m} value={m}>
                {modelLabel(m)}
              </option>
            ))}
          </select>
          <ChevronDownIcon />
        </label>
      )}
    </div>
  );
}
