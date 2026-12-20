/** sRGB channels 0–255 and alpha 0–1. */
export interface Rgba { r: number; g: number; b: number; a: number }
/** Hue 0–360, saturation and value 0–1, alpha 0–1. */
export interface Hsva { h: number; s: number; v: number; a: number }
/** Hue 0–360, saturation and lightness 0–100 (CSS `hsl()`), alpha 0–1. */
export interface Hsla { h: number; s: number; l: number; a: number }

export type ColorFormat = "hex" | "rgb" | "hsl";

const round = (value: number, places = 0) => Number(value.toFixed(places));
const unit = (value: number) => Math.min(1, Math.max(0, value));
const byte = (value: number) => Math.min(255, Math.max(0, Math.round(value)));

function channel(text: string, scale: number): number | undefined {
  const percent = text.endsWith("%");
  const value = Number(percent ? text.slice(0, -1) : text);
  if (text === "" || !Number.isFinite(value)) return undefined;
  return percent ? value / 100 * scale : value;
}

function hue(text: string): number | undefined {
  const match = /^(-?[\d.]+)(deg|turn|rad|grad)?$/.exec(text);
  if (!match) return undefined;
  const value = Number(match[1]);
  if (!Number.isFinite(value)) return undefined;
  const degrees = match[2] === "turn" ? value * 360 : match[2] === "rad" ? value * 180 / Math.PI : match[2] === "grad" ? value * 0.9 : value;
  return ((degrees % 360) + 360) % 360;
}

/** A CSS colour: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`/`rgba()` or `hsl()`/`hsla()` (comma or space syntax); undefined for anything else. */
export function parseColor(text: string): Rgba | undefined {
  const value = text.trim().toLowerCase();
  const hex = /^#?([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/.exec(value);
  if (hex) {
    let digits = hex[1]!;
    if (digits.length <= 4) digits = [...digits].map(digit => digit + digit).join("");
    const part = (index: number) => parseInt(digits.slice(index, index + 2), 16);
    return { r: part(0), g: part(2), b: part(4), a: digits.length === 8 ? round(part(6) / 255, 3) : 1 };
  }
  const call = /^(rgba?|hsla?)\(\s*([^)]*)\)$/.exec(value);
  if (!call) return undefined;
  const [main, slashAlpha] = call[2]!.split("/").map(part => part.trim()) as [string, string?];
  const parts = main.split(/[\s,]+/).filter(Boolean);
  const alphaText = slashAlpha ?? parts[3];
  if (parts.length < 3 || parts.length > (slashAlpha === undefined ? 4 : 3)) return undefined;
  const alpha = alphaText === undefined ? 1 : channel(alphaText, 1);
  if (alpha === undefined) return undefined;
  if (call[1]!.startsWith("rgb")) {
    const [r, g, b] = parts.map(part => channel(part, 255));
    if (r === undefined || g === undefined || b === undefined) return undefined;
    return { r: byte(r), g: byte(g), b: byte(b), a: unit(alpha) };
  }
  const h = hue(parts[0]!);
  const s = channel(parts[1]!.endsWith("%") ? parts[1]! : `${parts[1]}%`, 100);
  const l = channel(parts[2]!.endsWith("%") ? parts[2]! : `${parts[2]}%`, 100);
  if (h === undefined || s === undefined || l === undefined) return undefined;
  return hslToRgb({ h, s, l, a: unit(alpha) });
}

export function rgbToHsv({ r, g, b, a }: Rgba): Hsva {
  const red = r / 255, green = g / 255, blue = b / 255;
  const max = Math.max(red, green, blue), min = Math.min(red, green, blue), delta = max - min;
  let h = 0;
  if (delta > 0) {
    if (max === red) h = 60 * (((green - blue) / delta) % 6);
    else if (max === green) h = 60 * ((blue - red) / delta + 2);
    else h = 60 * ((red - green) / delta + 4);
  }
  return { h: (h + 360) % 360, s: max === 0 ? 0 : delta / max, v: max, a };
}

export function hsvToRgb({ h, s, v, a }: Hsva): Rgba {
  const f = (n: number) => {
    const k = (n + h / 60) % 6;
    return v - v * s * Math.max(0, Math.min(k, 4 - k, 1));
  };
  return { r: byte(f(5) * 255), g: byte(f(3) * 255), b: byte(f(1) * 255), a };
}

export function rgbToHsl({ r, g, b, a }: Rgba): Hsla {
  const red = r / 255, green = g / 255, blue = b / 255;
  const max = Math.max(red, green, blue), min = Math.min(red, green, blue), delta = max - min;
  const l = (max + min) / 2;
  const s = delta === 0 ? 0 : delta / (1 - Math.abs(2 * l - 1));
  return { h: rgbToHsv({ r, g, b, a }).h, s: s * 100, l: l * 100, a };
}

export function hslToRgb({ h, s, l, a }: Hsla): Rgba {
  const saturation = unit(s / 100), lightness = unit(l / 100);
  const k = (n: number) => (n + h / 30) % 12;
  const chroma = saturation * Math.min(lightness, 1 - lightness);
  const f = (n: number) => lightness - chroma * Math.max(-1, Math.min(k(n) - 3, 9 - k(n), 1));
  return { r: byte(f(0) * 255), g: byte(f(8) * 255), b: byte(f(4) * 255), a };
}

const hex2 = (value: number) => byte(value).toString(16).padStart(2, "0");

/** `#rrggbb`, or `#rrggbbaa` when it is not opaque. */
export function formatHex({ r, g, b, a }: Rgba, alpha = true): string {
  return `#${hex2(r)}${hex2(g)}${hex2(b)}${alpha && a < 1 ? hex2(a * 255) : ""}`;
}

export function formatColor(color: Rgba, format: ColorFormat, alpha = true): string {
  const translucent = alpha && color.a < 1;
  if (format === "rgb") {
    return translucent ? `rgba(${color.r}, ${color.g}, ${color.b}, ${round(color.a, 3)})` : `rgb(${color.r}, ${color.g}, ${color.b})`;
  }
  if (format === "hsl") {
    const { h, s, l } = rgbToHsl(color);
    const body = `${round(h)}, ${round(s)}%, ${round(l)}%`;
    return translucent ? `hsla(${body}, ${round(color.a, 3)})` : `hsl(${body})`;
  }
  return formatHex(color, alpha);
}
