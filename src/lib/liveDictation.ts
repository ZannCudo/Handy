import { save } from "@tauri-apps/plugin-dialog";
import { writeTextFile } from "@tauri-apps/plugin-fs";
import type { CaptionLine, LiveDictationSettings } from "@/bindings";

/** The backend always sends every field. */
export type LiveSettings = Required<LiveDictationSettings>;

export const CAPTION_FONT_SIZE = { min: 11, max: 72 };

const clock = (time: number) =>
  new Date(time).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });

/** One caption as it is shown, copied and saved. */
export const formatLine = (
  line: CaptionLine,
  settings: Pick<LiveSettings, "show_original" | "show_timestamps">,
) => {
  const text = line.translation ?? line.text;
  const body =
    line.translation && settings.show_original
      ? `${line.text}\n${line.translation}`
      : text;
  return settings.show_timestamps ? `[${clock(line.time_ms)}] ${body}` : body;
};

/** Asks for a location and writes a .txt, as History does for transcripts.
 * Resolves without writing if the dialog is cancelled. */
export const saveTranscript = async (text: string) => {
  const now = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  const stamp = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())} ${pad(now.getHours())}-${pad(now.getMinutes())}`;
  const path = await save({
    defaultPath: `Live captions ${stamp}.txt`,
    filters: [{ name: "Text", extensions: ["txt"] }],
  });
  if (path) await writeTextFile(path, text);
};
