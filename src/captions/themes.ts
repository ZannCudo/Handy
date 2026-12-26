import type { CaptionTheme } from "@/bindings";
import type { LiveSettings } from "@/lib/liveDictation";

export const PRESETS: Record<
  Exclude<CaptionTheme, "custom">,
  { background: string; text: string }
> = {
  glass: { background: "#16202c", text: "#f4f7fa" },
  midnight: { background: "#090d1c", text: "#dfe6ff" },
  paper: { background: "#faf9f6", text: "#1b1e24" },
  contrast: { background: "#000000", text: "#ffe45c" },
};

export const THEMES: CaptionTheme[] = [
  "glass",
  "midnight",
  "paper",
  "contrast",
  "custom",
];

const channels = (hex: string) => {
  const value = /^#?([0-9a-f]{6})$/i.exec(hex)?.[1] ?? "000000";
  return [0, 2, 4].map((i) => parseInt(value.slice(i, i + 2), 16));
};

export const colorsOf = (settings: LiveSettings) =>
  settings.theme === "custom"
    ? {
        background: settings.custom_background,
        text: settings.custom_text,
      }
    : PRESETS[settings.theme];

const FONTS = {
  sans: 'system-ui, -apple-system, "Segoe UI", Roboto, sans-serif',
  serif: 'Charter, "Sitka Text", Cambria, Georgia, serif',
  mono: 'ui-monospace, "Cascadia Mono", Menlo, Consolas, monospace',
};

/** The CSS variables captions.css draws with. */
export const themeStyle = (settings: LiveSettings) => {
  const colors = colorsOf(settings);
  const [r, g, b] = channels(colors.text);
  // Light text needs a shadow to stay legible over a bright desktop.
  const lightText = 0.299 * r + 0.587 * g + 0.114 * b > 140;
  return {
    "--bg": `rgb(${channels(colors.background).join(" ")} / ${settings.opacity}%)`,
    "--solid-bg": colors.background,
    "--text": colors.text,
    "--shadow": lightText ? "0 1px 2px rgb(0 0 0 / 0.6)" : "none",
    "--font": FONTS[settings.font],
    "--size": `${settings.font_size}px`,
  } as React.CSSProperties;
};
