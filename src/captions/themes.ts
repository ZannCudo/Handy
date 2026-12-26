import type { CaptionTheme } from "@/bindings";
import type { LiveSettings } from "@/lib/liveDictation";

interface Palette {
  background: string;
  /** Confirmed text. */
  text: string;
  /** Text that may still change. */
  draft: string;
}

export const PRESETS: Record<Exclude<CaptionTheme, "custom">, Palette> = {
  glass: { background: "#16202c", text: "#ffffff", draft: "#ffd166" },
  midnight: { background: "#090d1c", text: "#e8edff", draft: "#6fd8c4" },
  paper: { background: "#faf9f6", text: "#14171c", draft: "#8a4600" },
  contrast: { background: "#000000", text: "#ffe45c", draft: "#6fe3ff" },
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

const isLight = (hex: string) => {
  const [r, g, b] = channels(hex);
  return 0.299 * r + 0.587 * g + 0.114 * b > 140;
};

/** The colors in use: the theme's, unless the user picked their own. */
export const colorsOf = (settings: LiveSettings): Palette => {
  let theme: Palette;
  if (settings.theme === "custom") {
    const background = settings.custom_background;
    const { text, draft } = isLight(background) ? PRESETS.paper : PRESETS.glass;
    theme = { background, text, draft };
  } else {
    theme = PRESETS[settings.theme];
  }
  return {
    background: theme.background,
    text: settings.confirmed_color ?? theme.text,
    draft: settings.unconfirmed_color ?? theme.draft,
  };
};

const FONTS = {
  sans: 'system-ui, -apple-system, "Segoe UI", Roboto, sans-serif',
  serif: 'Charter, "Sitka Text", Cambria, Georgia, serif',
  mono: 'ui-monospace, "Cascadia Mono", Menlo, Consolas, monospace',
};

/** The CSS variables captions.css draws with. */
export const themeStyle = (settings: LiveSettings) => {
  const colors = colorsOf(settings);
  // Light text needs a shadow to stay legible over a bright desktop.
  const shadow = isLight(colors.text) ? "0 1px 2px rgb(0 0 0 / 0.6)" : "none";
  return {
    "--bg": `rgb(${channels(colors.background).join(" ")} / ${settings.opacity}%)`,
    "--solid-bg": colors.background,
    "--text": colors.text,
    "--draft": colors.draft,
    "--shadow": shadow,
    "--font": FONTS[settings.font],
    "--size": `${settings.font_size}px`,
  } as React.CSSProperties;
};
