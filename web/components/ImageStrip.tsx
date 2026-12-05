"use client";

import { useEffect, useState } from "react";
import { CloseIcon } from "@/components/icons";
import { FileRef, isImageRef } from "@/lib/api";
import { getImagePreview, peekImagePreview } from "@/lib/imagePreviews";

function useImageUrl(id: string) {
  const [url, setUrl] = useState(() => peekImagePreview(id));
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let live = true;
    setUrl(peekImagePreview(id));
    setFailed(false);
    getImagePreview(id).then((next) => {
      if (!live) return;
      if (next) setUrl(next);
      else setFailed(true);
    });
    return () => {
      live = false;
    };
  }, [id]);
  return { url, failed, fail: () => setFailed(true) };
}

function PreviewImage({ file, sent = false }: { file: FileRef; sent?: boolean }) {
  const image = useImageUrl(file.id);
  if (image.failed) return <span className="image-preview-missing">No preview</span>;
  if (!image.url) return <span className="image-preview-loading" aria-hidden="true" />;
  return <img src={image.url} alt={sent ? file.name : ""} onError={image.fail} draggable={false} />;
}

type StripProps = {
  files: FileRef[];
  selected: string[];
  onSelect: (ids: string[]) => void;
  onRemove: (id: string) => void;
  removable?: (file: FileRef) => boolean;
  disabled?: boolean;
};

export function ImageStrip({ files, selected, onSelect, onRemove, removable = () => true, disabled }: StripProps) {
  const images = files.filter(isImageRef);
  if (!images.length) return null;
  const selectedImages = images.filter((f) => selected.includes(f.id)).length;
  const toggle = (id: string) => onSelect(selected.includes(id) ? selected.filter((x) => x !== id) : [...selected, id]);

  return (
    <>
      <div className="image-strip" role="group" aria-label="Attached images">
        {images.map((file) => {
          const on = selected.includes(file.id);
          return (
            <div className="image-tile" key={file.id} data-selected={on ? "true" : "false"} data-pending={file.pending ? "true" : "false"}>
              <button
                type="button"
                className="image-tile__toggle"
                aria-pressed={on}
                aria-busy={file.pending || undefined}
                aria-label={`${on ? "Exclude" : "Include"} ${file.name} ${on ? "from" : "in"} the answer`}
                onClick={() => toggle(file.id)}
                disabled={disabled}
              >
                <PreviewImage file={file} />
              </button>
              {removable(file) && (
                <button type="button" className="image-tile__remove" aria-label={`Remove ${file.name}`} onClick={() => onRemove(file.id)} disabled={disabled}>
                  <CloseIcon />
                </button>
              )}
            </div>
          );
        })}
      </div>
      {selectedImages > 4 && <span className="meta image-strip__limit">Only the first 4 selected images are read.</span>}
    </>
  );
}

export function SentImages({ files }: { files: FileRef[] }) {
  const images = files.filter(isImageRef);
  if (!images.length) return null;
  const shown = images.slice(0, 4);
  const extra = images.length - shown.length;
  return (
    <div className="sent-images">
      {shown.map((file) => (
        <span className="sent-images__item" key={file.id}>
          <PreviewImage file={file} sent />
        </span>
      ))}
      {extra > 0 && <span className="sent-images__item sent-images__more meta">+{extra}</span>}
    </div>
  );
}
