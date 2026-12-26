import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { platform, version } from "@tauri-apps/plugin-os";
import {
  AArrowDown,
  AArrowUp,
  Check,
  Copy,
  Palette,
  Play,
  Save,
  Square,
  Trash2,
  X,
} from "lucide-react";
import { commands, type CaptionLine } from "@/bindings";
import { useLiveDictation } from "@/hooks/useLiveDictation";
import { syncLanguageFromSettings } from "@/i18n";
import {
  CAPTION_FONT_SIZE,
  formatLine,
  saveTranscript,
  type LiveSettings,
} from "@/lib/liveDictation";
import { getLanguageDirection } from "@/lib/utils/rtl";
import { PRESETS, THEMES, themeStyle } from "./themes";

const MAX_LINES = 5000;

const GRIPS = [
  ["n", "North"],
  ["s", "South"],
  ["e", "East"],
  ["w", "West"],
  ["ne", "NorthEast"],
  ["nw", "NorthWest"],
  ["se", "SouthEast"],
  ["sw", "SouthWest"],
] as const;

// Windows 10 doesn't round window corners, so the blur behind would show
// outside rounded ones.
const squareCorners = () =>
  platform() === "windows" && Number(version().split(".")[2]) < 22000;

const LiveCaptions: React.FC = () => {
  const { t, i18n } = useTranslation();
  const rootRef = useRef<HTMLDivElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const flowRef = useRef<HTMLDivElement>(null);
  // React renders the editor empty and never touches its content: lines are
  // added by hand, so the caret, selection and the user's edits survive.
  const editorRef = useRef<HTMLDivElement>(null);
  const lines = useRef(new Map<number, CaptionLine>());
  const painted = useRef(new Set<number>());
  const settingsRef = useRef<LiveSettings | null>(null);
  const stick = useRef(true);
  /** The layout the last scroll was seen in. */
  const layout = useRef("");

  const [hasText, setHasText] = useState(false);
  const [scrolledUp, setScrolledUp] = useState(false);
  const [panelOpen, setPanelOpen] = useState(false);
  const [confirmClear, setConfirmClear] = useState(false);
  const [copied, setCopied] = useState(false);

  const paint = useCallback((line: CaptionLine) => {
    const editor = editorRef.current;
    if (!editor) return;
    let element = editor.querySelector<HTMLDivElement>(
      `[data-id="${line.id}"]`,
    );
    if (!element) {
      // Painted before and gone now: the user deleted it.
      if (painted.current.has(line.id)) return;
      painted.current.add(line.id);
      element = document.createElement("div");
      element.dataset.id = String(line.id);
      element.dir = "auto";
      editor.appendChild(element);
      while (editor.childElementCount > MAX_LINES) {
        editor.firstElementChild?.remove();
      }
    }
    element.dataset.pending = String(line.pending);
    if (element.dataset.edited) return;
    element.textContent = formatLine(line, {
      show_original: settingsRef.current?.show_original ?? false,
      show_timestamps: settingsRef.current?.show_timestamps ?? false,
    });
    setHasText(true);
  }, []);

  const { settings, status, partial, level, running, update } =
    useLiveDictation({
      onLine: (line) => {
        lines.current.set(line.id, line);
        if (lines.current.size > MAX_LINES) {
          const oldest = lines.current.keys().next().value;
          if (oldest !== undefined) lines.current.delete(oldest);
        }
        paint(line);
      },
      onCleared: () => {
        lines.current.clear();
        painted.current.clear();
        if (editorRef.current) editorRef.current.textContent = "";
        setHasText(false);
      },
    });
  settingsRef.current = settings;

  useEffect(() => {
    lines.current.forEach(paint);
  }, [settings?.show_original, settings?.show_timestamps, paint]);

  useEffect(() => {
    syncLanguageFromSettings();
  }, []);

  // A line the user has typed in is theirs: don't rewrite it.
  useEffect(() => {
    const editor = editorRef.current;
    if (!editor) return;
    const markEdited = () => {
      const selection = window.getSelection();
      if (!selection?.rangeCount) return;
      const range = selection.getRangeAt(0);
      for (const child of editor.children) {
        if (range.intersectsNode(child)) {
          (child as HTMLElement).dataset.edited = "true";
        }
      }
    };
    editor.addEventListener("beforeinput", markEdited);
    return () => editor.removeEventListener("beforeinput", markEdited);
  }, []);

  // Follow new text, unless the user scrolled back or is selecting.
  useEffect(() => {
    const scroll = scrollRef.current;
    const flow = flowRef.current;
    if (!scroll || !flow) return;
    const follow = () => {
      const selection = window.getSelection();
      const selecting =
        !!selection &&
        !selection.isCollapsed &&
        flow.contains(selection.anchorNode);
      if (stick.current && !selecting) scroll.scrollTop = scroll.scrollHeight;
      layout.current = `${scroll.clientWidth} ${scroll.clientHeight} ${scroll.scrollHeight}`;
    };
    const observer = new ResizeObserver(follow);
    observer.observe(scroll);
    observer.observe(flow);
    return () => observer.disconnect();
  }, []);

  const onScroll = () => {
    const scroll = scrollRef.current;
    if (!scroll) return;
    // A scroll that comes with a resize or rewrap isn't the user's.
    const seen = `${scroll.clientWidth} ${scroll.clientHeight} ${scroll.scrollHeight}`;
    const moved = layout.current !== seen;
    layout.current = seen;
    if (moved && stick.current) return;
    stick.current =
      scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 12;
    setScrolledUp(!stick.current);
  };

  const jumpToLatest = () => {
    window.getSelection()?.removeAllRanges();
    stick.current = true;
    setScrolledUp(false);
    const scroll = scrollRef.current;
    if (scroll) scroll.scrollTop = scroll.scrollHeight;
  };

  /** Everything on screen, including edits and the sentence in progress. */
  const transcript = () =>
    [
      editorRef.current?.innerText.trim() ?? "",
      `${partial.committed}${partial.tentative}`.trim(),
    ]
      .filter(Boolean)
      .join("\n");

  const copyAll = async () => {
    try {
      await navigator.clipboard.writeText(transcript());
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch (e) {
      console.error("Failed to copy captions:", e);
    }
  };

  const saveAll = () =>
    saveTranscript(transcript()).catch((e) =>
      console.error("Failed to save captions:", e),
    );

  // Two presses: there is no undo for a cleared transcript.
  const clear = () => {
    if (!confirmClear) {
      setConfirmClear(true);
      setTimeout(() => setConfirmClear(false), 3000);
      return;
    }
    setConfirmClear(false);
    commands.clearLiveDictation();
  };

  const resize = (delta: number) => {
    const current = settingsRef.current;
    if (!current) return;
    const size = Math.min(
      CAPTION_FONT_SIZE.max,
      Math.max(CAPTION_FONT_SIZE.min, current.font_size + delta),
    );
    if (size !== current.font_size) update({ font_size: size });
  };

  // The listeners below outlive renders, so they call through a ref.
  const actions = useRef({ resize, saveAll });
  actions.current = { resize, saveAll };

  useEffect(() => {
    let travelled = 0;
    // Ctrl/Cmd + wheel, and trackpad pinch, size the text.
    const onWheel = (event: WheelEvent) => {
      if (!event.ctrlKey && !event.metaKey) return;
      event.preventDefault();
      travelled += event.deltaY;
      if (Math.abs(travelled) < 20) return;
      actions.current.resize(travelled < 0 ? 1 : -1);
      travelled = 0;
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setPanelOpen(false);
      if (!event.ctrlKey && !event.metaKey) return;
      if (event.key === "=" || event.key === "+") {
        actions.current.resize(2);
      } else if (event.key === "-") {
        actions.current.resize(-2);
      } else if (event.key.toLowerCase() === "s") {
        actions.current.saveAll();
      } else {
        return;
      }
      event.preventDefault();
    };
    window.addEventListener("wheel", onWheel, { passive: false });
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("wheel", onWheel);
      window.removeEventListener("keydown", onKey);
    };
  }, []);

  const close = () => {
    setPanelOpen(false);
    commands.stopLiveDictation();
    commands.hideLiveCaptions();
  };

  const listening = status?.state === "listening";
  const error = status?.error;
  const inProgress = partial.committed || partial.tentative;
  const barPinned = panelOpen || !listening || !!status?.behind;

  const statusText = () => {
    if (!status) return "";
    if (status.behind) return t("settings.liveDictation.behind");
    if (status.state === "listening") return status.source_name ?? "";
    return t(`settings.liveDictation.${status.state}`);
  };

  const emptyText = () => {
    if (listening) return t("captions.waiting");
    if (status?.state === "starting") return t("captions.loading");
    return t("captions.idle");
  };

  const button = (
    label: string,
    icon: React.ReactNode,
    onClick: () => void,
    props: React.ButtonHTMLAttributes<HTMLButtonElement> = {},
  ) => (
    <button
      type="button"
      title={label}
      aria-label={label}
      onClick={onClick}
      {...props}
    >
      {icon}
    </button>
  );

  return (
    <div
      ref={rootRef}
      className="captions"
      data-square={squareCorners()}
      dir={getLanguageDirection(i18n.language)}
      style={settings ? themeStyle(settings) : undefined}
    >
      <div
        className="bar"
        data-pinned={barPinned}
        title={t("captions.move")}
        onMouseDown={(event) => {
          const onButton = (event.target as HTMLElement).closest("button");
          if (event.button === 0 && !onButton) {
            event.preventDefault();
            getCurrentWindow().startDragging();
          }
        }}
      >
        <div className="status" role="status">
          <span className="dot" data-on={listening && level > 0.04} />
          <span>{statusText()}</span>
        </div>
        {button(
          running ? t("captions.stop") : t("captions.start"),
          running ? <Square size={13} /> : <Play size={14} />,
          () =>
            running
              ? commands.stopLiveDictation()
              : commands.startLiveDictation(),
          { disabled: status?.state === "stopping" },
        )}
        {button(t("captions.smaller"), <AArrowDown size={15} />, () =>
          resize(-2),
        )}
        {button(t("captions.larger"), <AArrowUp size={15} />, () => resize(2))}
        {button(
          t("captions.appearance"),
          <Palette size={14} />,
          () => setPanelOpen((open) => !open),
          { "aria-expanded": panelOpen },
        )}
        {button(
          t("settings.liveDictation.copy"),
          copied ? <Check size={14} /> : <Copy size={14} />,
          copyAll,
          { disabled: !hasText && !inProgress },
        )}
        {button(t("settings.liveDictation.save"), <Save size={14} />, saveAll, {
          disabled: !hasText && !inProgress,
        })}
        {button(
          t("settings.liveDictation.clear"),
          confirmClear ? <Check size={14} /> : <Trash2 size={14} />,
          clear,
          { disabled: !hasText },
        )}
        {button(t("captions.close"), <X size={15} />, close)}
      </div>

      {panelOpen && settings && (
        <div className="panel">
          <div className="swatches">
            {THEMES.map((theme) => {
              const colors =
                theme === "custom"
                  ? {
                      background: settings.custom_background,
                      text: settings.custom_text,
                    }
                  : PRESETS[theme];
              return (
                <button
                  key={theme}
                  type="button"
                  title={t(`settings.liveDictation.theme.${theme}`)}
                  aria-label={t(`settings.liveDictation.theme.${theme}`)}
                  aria-pressed={settings.theme === theme}
                  style={{
                    background: colors.background,
                    color: colors.text,
                  }}
                  onClick={() => update({ theme })}
                >
                  {/* eslint-disable-next-line i18next/no-literal-string */}
                  <span aria-hidden>Aa</span>
                </button>
              );
            })}
          </div>
          {settings.theme === "custom" && (
            <>
              <label>
                {t("settings.liveDictation.background.title")}
                <input
                  type="color"
                  value={settings.custom_background}
                  onChange={(e) =>
                    update({ custom_background: e.target.value })
                  }
                />
              </label>
              <label>
                {t("settings.liveDictation.textColor.title")}
                <input
                  type="color"
                  value={settings.custom_text}
                  onChange={(e) => update({ custom_text: e.target.value })}
                />
              </label>
            </>
          )}
          <label>
            {t("settings.liveDictation.opacity.title")}
            <input
              type="range"
              min={0}
              max={100}
              value={settings.opacity}
              onChange={(e) => update({ opacity: Number(e.target.value) })}
            />
          </label>
          {(
            [
              ["show_original", "showOriginal"],
              ["show_timestamps", "showTimes"],
              ["always_on_top", "onTop"],
            ] as const
          ).map(([key, name]) => (
            <label key={key}>
              {t(`settings.liveDictation.${name}.title`)}
              <input
                type="checkbox"
                checked={settings[key]}
                onChange={(e) => update({ [key]: e.target.checked })}
              />
            </label>
          ))}
        </div>
      )}

      <div
        ref={scrollRef}
        className="scroll"
        style={barPinned ? { marginTop: 32 } : undefined}
        onScroll={onScroll}
      >
        <div ref={flowRef} className="flow">
          <div
            ref={editorRef}
            className="editor"
            role="textbox"
            aria-multiline="true"
            aria-label={t("captions.editor")}
            contentEditable="plaintext-only"
            suppressContentEditableWarning
            spellCheck={false}
          />
          {inProgress && (
            <div className="partial" dir="auto">
              {partial.committed}
              <span className="tentative">{partial.tentative}</span>
            </div>
          )}
        </div>
      </div>

      {error ? (
        <div className="message" role="alert">
          <span>{t(`settings.liveDictation.error.${error.code}`)}</span>
          {error.detail && <small>{error.detail}</small>}
        </div>
      ) : (
        !hasText && !inProgress && <div className="message">{emptyText()}</div>
      )}

      {scrolledUp && (
        <button type="button" className="latest" onClick={jumpToLatest}>
          {t("captions.latest")}
        </button>
      )}
      <div
        className="meter"
        style={{ width: listening ? `${Math.round(level * 60)}%` : 0 }}
      />
      {GRIPS.map(([edge, direction]) => (
        <div
          key={edge}
          className={`grip grip-${edge}`}
          onMouseDown={(event) => {
            if (event.button !== 0) return;
            event.preventDefault();
            getCurrentWindow().startResizeDragging(direction);
          }}
        />
      ))}
    </div>
  );
};

export default LiveCaptions;
