import { useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { listen } from "@tauri-apps/api/event";
import {
  commands,
  events,
  type CaptionLine,
  type LiveDictationPartial,
  type LiveDictationStatus,
} from "@/bindings";
import type { LiveSettings } from "@/lib/liveDictation";

interface Handlers {
  /** A new line, or a new version of one. Also replays what came before. */
  onLine?: (line: CaptionLine) => void;
  onCleared?: () => void;
}

/** The Live Dictation session and settings, kept current by backend events. */
export const useLiveDictation = (handlers: Handlers = {}) => {
  const [settings, setSettings] = useState<LiveSettings | null>(null);
  const [status, setStatus] = useState<LiveDictationStatus | null>(null);
  const [partial, setPartial] = useState<LiveDictationPartial>({
    committed: "",
    tentative: "",
  });
  const [level, setLevel] = useState(0);
  /** The highest line id seen: a higher one is a new line. */
  const newest = useRef(0);
  const handlersRef = useRef(handlers);
  handlersRef.current = handlers;

  useEffect(() => {
    let cancelled = false;
    const unlisten: Array<() => void> = [];
    const track = async (listening: Promise<() => void>) => {
      const stop = await listening;
      if (cancelled) stop();
      else unlisten.push(stop);
    };

    const start = async () => {
      // Listen before reading the snapshot, so nothing falls in between.
      await Promise.all([
        track(events.liveDictationStatus.listen((e) => setStatus(e.payload))),
        track(
          events.liveDictationLine.listen(({ payload: { line } }) => {
            if (line.id <= newest.current) {
              handlersRef.current.onLine?.(line);
              return;
            }
            newest.current = line.id;
            // The new line replaces the draft it came from in one paint, so
            // the text is never on screen twice.
            flushSync(() => {
              setPartial({ committed: "", tentative: "" });
              handlersRef.current.onLine?.(line);
            });
          }),
        ),
        track(events.liveDictationPartial.listen((e) => setPartial(e.payload))),
        track(
          events.liveDictationLevel.listen((e) => setLevel(e.payload.level)),
        ),
        track(
          events.liveDictationCleared.listen(() =>
            handlersRef.current.onCleared?.(),
          ),
        ),
        track(
          listen<{ setting: string; value: LiveSettings }>(
            "settings-changed",
            ({ payload }) => {
              if (payload.setting === "live_dictation") {
                setSettings(payload.value);
              }
            },
          ),
        ),
      ]);
      const snapshot = await commands.getLiveDictationSnapshot();
      if (cancelled) return;
      setSettings(snapshot.settings as LiveSettings);
      setStatus(snapshot.status);
      setPartial(snapshot.partial);
      snapshot.lines.forEach((line) => {
        newest.current = Math.max(newest.current, line.id);
        handlersRef.current.onLine?.(line);
      });
    };

    start().catch((e) => console.error("Live Dictation failed to load:", e));
    return () => {
      cancelled = true;
      unlisten.forEach((stop) => stop());
    };
  }, []);

  /** Applies a change at once here; the backend confirms it by event. */
  const update = (patch: Partial<LiveSettings>) => {
    if (!settings) return;
    const next = { ...settings, ...patch };
    setSettings(next);
    commands.changeLiveDictationSettings(next).catch((e) => {
      console.error("Failed to change Live Dictation settings:", e);
    });
  };

  const running = status?.state === "starting" || status?.state === "listening";

  return { settings, status, partial, level, running, update };
};
