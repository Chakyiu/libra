"use client";

import { selectorOptions } from "@/lib/providerModels";

/** Multi-select populated from a provider's `/v1/models` list. */
export default function FetchedModelSelect({
  saved,
  fetched,
  onChange,
  label,
}: {
  saved: string[];
  fetched: string[];
  onChange: (v: string[]) => void;
  label: string;
}) {
  const options = selectorOptions(saved, fetched);
  if (!options.length) return null;
  return (
    <select
      multiple
      className="model-picker"
      size={Math.min(8, Math.max(3, options.length))}
      value={saved}
      aria-label={label}
      onChange={(e) => {
        const next: string[] = [];
        const opts = e.target.options;
        for (let i = 0; i < opts.length; i++) {
          if (opts[i].selected) next.push(opts[i].value);
        }
        onChange(next);
      }}
    >
      {options.map((id) => (
        <option key={id} value={id}>
          {id}
        </option>
      ))}
    </select>
  );
}
