function channelHex(value: number): string {
  return Math.round(Math.max(0, Math.min(1, value)) * 255)
    .toString(16)
    .padStart(2, "0");
}

function gamma(value: number): number {
  return value <= 0.0031308 ? 12.92 * value : 1.055 * Math.pow(value, 1 / 2.4) - 0.055;
}

function oklchToHex(lightness: number, chroma: number, hue: number): string {
  const l = lightness / 100;
  const a = chroma * Math.cos((hue * Math.PI) / 180);
  const b = chroma * Math.sin((hue * Math.PI) / 180);
  const lp = l + 0.3963377774 * a + 0.2158037573 * b;
  const mp = l - 0.1055613458 * a - 0.0638541729 * b;
  const sp = l - 0.0894841775 * a - 1.291485548 * b;
  const lc = lp ** 3;
  const mc = mp ** 3;
  const sc = sp ** 3;
  const red = 4.0767416621 * lc - 3.3077115913 * mc + 0.2309699292 * sc;
  const green = -1.2684380046 * lc + 2.6097574011 * mc - 0.3413193965 * sc;
  const blue = -0.0041960863 * lc - 0.7034186147 * mc + 1.707614701 * sc;
  return `#${channelHex(gamma(red))}${channelHex(gamma(green))}${channelHex(gamma(blue))}`;
}

/** The hex form Mermaid's color math accepts for the CSS colors Libra uses. */
export function cssColorToHex(raw: string): string | null {
  const color = raw.trim().toLowerCase();
  const hex = color.match(/^#([0-9a-f]{3}|[0-9a-f]{6})(?:[0-9a-f]{2})?$/);
  if (hex) {
    const value = hex[1];
    return value.length === 3 ? `#${value.split("").map((x) => x + x).join("")}` : `#${value.slice(0, 6)}`;
  }

  const oklch = color.match(/^oklch\(\s*([\d.]+)%\s+([\d.]+)\s+(-?[\d.]+)(?:deg)?(?:\s*\/\s*[^)]+)?\s*\)$/);
  if (oklch) return oklchToHex(Number(oklch[1]), Number(oklch[2]), Number(oklch[3]));

  const rgb = color.match(/^rgba?\(([^)]+)\)$/);
  if (rgb) {
    const channels = rgb[1].replace(/\s*\/.*$/, "").split(/[\s,]+/).filter(Boolean).slice(0, 3);
    if (channels.length === 3 && channels.every((x) => /^\d+(?:\.\d+)?$/.test(x) && Number(x) <= 255)) {
      return `#${channels.map((x) => channelHex(Number(x) / 255)).join("")}`;
    }
  }
  return null;
}
