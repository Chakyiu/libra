import { fetchFileContent } from "./api";

const urls = new Map<string, string>();
const loads = new Map<string, Promise<string | null>>();

export const peekImagePreview = (id: string) => urls.get(id) ?? "";

export function seedImagePreview(id: string, url: string) {
  const old = urls.get(id);
  if (old && old !== url) URL.revokeObjectURL(old);
  urls.set(id, url);
}

export function moveImagePreview(from: string, to: string) {
  const url = urls.get(from);
  if (!url) return;
  urls.delete(from);
  seedImagePreview(to, url);
}

export function dropImagePreview(id: string) {
  const url = urls.get(id);
  if (url) URL.revokeObjectURL(url);
  urls.delete(id);
}

export function getImagePreview(id: string): Promise<string | null> {
  const existing = urls.get(id);
  if (existing) return Promise.resolve(existing);
  const pending = loads.get(id);
  if (pending) return pending;
  const load = fetchFileContent(id)
    .then((blob) => {
      const url = URL.createObjectURL(blob);
      urls.set(id, url);
      return url;
    })
    .catch(() => null)
    .finally(() => loads.delete(id));
  loads.set(id, load);
  return load;
}
