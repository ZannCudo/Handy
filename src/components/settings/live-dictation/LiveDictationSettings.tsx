import React, { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { languageIdentity } from "@handy-computer/models";
import { RefreshCw } from "lucide-react";
import {
  commands,
  type AudioSource,
  type CaptionDraft,
  type CaptionFont,
  type CaptionLine,
  type CaptionTheme,
  type LiveDictationPreview,
} from "@/bindings";
import { useLiveDictation } from "@/hooks/useLiveDictation";
import { LANGUAGES, languageName } from "@/lib/constants/languages";
import {
  CAPTION_FONT_SIZE,
  formatLine,
  saveTranscript,
} from "@/lib/liveDictation";
import { useModelStore } from "@/stores/modelStore";
import { colorsOf } from "@/captions/themes";
import { Button } from "../../ui/Button";
import { Dropdown, type DropdownOption } from "../../ui/Dropdown";
import { SettingContainer } from "../../ui/SettingContainer";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { Slider } from "../../ui/Slider";
import { ToggleSwitch } from "../../ui/ToggleSwitch";
import { AccelerationSelector } from "../AccelerationSelector";

// Dropdowns report strings; this stands for the backend's `null`.
const DEFAULT = "";

const THEMES: CaptionTheme[] = [
  "glass",
  "midnight",
  "paper",
  "contrast",
  "custom",
];
const FONTS: CaptionFont[] = ["sans", "serif", "mono"];
const DRAFT_MODES: CaptionDraft[] = ["separate", "inline", "hidden"];

export const LiveDictationSettings: React.FC = () => {
  const { t, i18n } = useTranslation();
  const [lines, setLines] = useState<Map<number, CaptionLine>>(new Map());
  const { settings, status, partial, level, running, update } =
    useLiveDictation({
      onLine: (line) =>
        setLines((previous) => new Map(previous).set(line.id, line)),
      onCleared: () => setLines(new Map()),
    });
  const [sources, setSources] = useState<AudioSource[]>([]);
  const [preview, setPreview] = useState<LiveDictationPreview | null>(null);
  const models = useModelStore((s) => s.models);
  const usableModels = useMemo(
    () =>
      models.filter(
        (m) =>
          m.is_downloaded && (m.supports_streaming || m.supports_translation),
      ),
    [models],
  );

  const loadSources = async () => {
    const result = await commands.listLiveDictationSources();
    if (result.status === "ok") setSources(result.data);
    else console.error("Failed to list audio sources:", result.error);
  };

  useEffect(() => {
    loadSources();
  }, []);

  useEffect(() => {
    let cancelled = false;
    commands.previewLiveDictation().then((next) => {
      if (!cancelled) setPreview(next);
    });
    return () => {
      cancelled = true;
    };
  }, [settings, models, status?.state]);

  if (!settings || !status) return null;

  const key = "settings.liveDictation";

  const sourceOptions: DropdownOption[] = [
    { value: DEFAULT, label: t(`${key}.source.default`) },
    ...sources.map((source) => ({
      value: source.id,
      label: t(`${key}.source.${source.kind}`, { name: source.name }),
    })),
  ];
  if (settings.source_id && !sources.some((s) => s.id === settings.source_id)) {
    sourceOptions.push({
      value: settings.source_id,
      label: t(`${key}.source.missing`),
    });
  }

  const byName = (codes: Iterable<string>): DropdownOption[] =>
    [...new Set(codes)]
      .map((code) => ({
        value: code,
        label: languageName(code, i18n.language),
      }))
      .sort((a, b) => a.label.localeCompare(b.label, i18n.language));

  // What the downloaded models can hear; the whole catalog before any are.
  const spoken = usableModels.flatMap((m) =>
    m.supported_languages.map(languageIdentity),
  );
  const spokenOptions = [
    { value: "auto", label: t(`${key}.language.auto`) },
    ...byName(spoken.length ? spoken : LANGUAGES.map((l) => l.code)),
  ];
  const outputOptions = [
    { value: DEFAULT, label: t(`${key}.outputLanguage.same`) },
    ...byName(LANGUAGES.map((l) => l.code)),
  ];

  const modelOptions: DropdownOption[] = [
    { value: DEFAULT, label: t(`${key}.model.auto`) },
    ...usableModels.map((m) => ({
      value: m.id,
      label: t(`${key}.model.${m.supports_streaming ? "live" : "phrase"}`, {
        name: m.name,
      }),
    })),
  ];

  const statusText = () => {
    if (status.state === "listening") {
      return t(`${key}.listening`, { source: status.source_name });
    }
    return t(`${key}.${status.state}`);
  };

  // The running session's failure, or what would stop the next one.
  const problem = status.error?.code ?? (running ? null : preview?.problem);

  const planText = () => {
    if (!preview?.model_name) return null;
    return [
      t(`${key}.plan.${preview.phrase_mode ? "phrase" : "live"}`, {
        model: preview.model_name,
      }),
      preview.model_translates && t(`${key}.plan.modelTranslates`),
      preview.provider &&
        t(`${key}.plan.providerTranslates`, { provider: preview.provider }),
      t(`${key}.plan.memory`),
    ]
      .filter(Boolean)
      .join(" ");
  };

  const transcript = () =>
    [
      ...[...lines.values()].map((line) => formatLine(line, settings)),
      `${partial.committed}${partial.tentative}`.trim(),
    ]
      .filter(Boolean)
      .join("\n");

  const empty = lines.size === 0 && !partial.committed && !partial.tentative;

  return (
    <div className="max-w-3xl w-full mx-auto space-y-6">
      <div className="space-y-3 rounded-lg border border-line bg-background p-4">
        <p className="text-sm text-ink-2">{t(`${key}.intro`)}</p>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            variant={running ? "secondary" : "primary"}
            disabled={status.state === "stopping"}
            onClick={async () => {
              if (running) {
                await commands.stopLiveDictation();
              } else {
                await commands.showLiveCaptions();
                await commands.startLiveDictation();
              }
            }}
          >
            {running ? t(`${key}.stop`) : t(`${key}.start`)}
          </Button>
          <Button variant="secondary" onClick={commands.showLiveCaptions}>
            {t(`${key}.showWindow`)}
          </Button>
          <Button variant="secondary" onClick={commands.hideLiveCaptions}>
            {t(`${key}.closeWindow`)}
          </Button>
        </div>
        <div className="flex items-center gap-3 text-xs text-ink-3">
          <span role="status">{statusText()}</span>
          {status.state === "listening" && (
            <span className="h-1.5 w-24 overflow-hidden rounded-full bg-line">
              <span
                className="block h-full bg-logo-primary transition-[width] duration-100"
                style={{ width: `${Math.round(level * 100)}%` }}
              />
            </span>
          )}
        </div>
        {status.behind && <p className="text-xs">{t(`${key}.behind`)}</p>}
        {problem && (
          <div role="alert" className="text-sm text-red-500">
            <p>{t(`${key}.error.${problem}`)}</p>
            {status.error?.detail && (
              <p className="text-xs opacity-80 break-words">
                {status.error.detail}
              </p>
            )}
          </div>
        )}
      </div>

      <SettingsGroup title={t(`${key}.audio`)}>
        <SettingContainer
          title={t(`${key}.source.title`)}
          description={t(`${key}.source.description`)}
          grouped
        >
          <div className="flex items-center gap-2">
            <Dropdown
              options={sourceOptions}
              selectedValue={settings.source_id ?? DEFAULT}
              onSelect={(value) => update({ source_id: value || null })}
              onOpen={loadSources}
            />
            <button
              type="button"
              className="cursor-pointer text-ink-3 hover:text-logo-primary"
              title={t(`${key}.source.refresh`)}
              aria-label={t(`${key}.source.refresh`)}
              onClick={loadSources}
            >
              <RefreshCw size={14} />
            </button>
          </div>
        </SettingContainer>
        <SettingContainer
          title={t(`${key}.language.title`)}
          description={t(`${key}.language.description`)}
          grouped
        >
          <Dropdown
            options={spokenOptions}
            selectedValue={settings.language}
            onSelect={(language) => update({ language })}
          />
        </SettingContainer>
        <SettingContainer
          title={t(`${key}.outputLanguage.title`)}
          description={t(`${key}.outputLanguage.description`)}
          grouped
        >
          <Dropdown
            options={outputOptions}
            selectedValue={settings.output_language ?? DEFAULT}
            onSelect={(value) => update({ output_language: value || null })}
          />
        </SettingContainer>
        <SettingContainer
          title={t(`${key}.model.title`)}
          description={t(`${key}.model.description`)}
          grouped
        >
          <Dropdown
            options={modelOptions}
            selectedValue={settings.model_id ?? DEFAULT}
            onSelect={(value) => update({ model_id: value || null })}
          />
        </SettingContainer>
        <AccelerationSelector
          descriptionMode="tooltip"
          grouped
          separate={{
            accelerator: settings.accelerator,
            gpuDevice: settings.gpu_device,
            description: t(`${key}.acceleration`),
            onSelect: (accelerator, gpu_device) =>
              update({ accelerator, gpu_device }),
          }}
        />
      </SettingsGroup>

      {planText() && <p className="px-4 text-xs text-ink-3">{planText()}</p>}
      {settings.output_language && !preview?.model_translates && (
        <p className="px-4 text-xs text-ink-3">{t(`${key}.translationHint`)}</p>
      )}

      <SettingsGroup title={t(`${key}.readability`)}>
        <SettingContainer
          title={t(`${key}.draft.title`)}
          description={t(`${key}.draft.description`)}
          grouped
        >
          <Dropdown
            options={DRAFT_MODES.map((mode) => ({
              value: mode,
              label: t(`${key}.draft.${mode}`),
            }))}
            selectedValue={settings.draft}
            onSelect={(draft) => update({ draft: draft as CaptionDraft })}
          />
        </SettingContainer>
        {(
          [
            ["confirmed_color", "confirmedColor", "text"],
            ["unconfirmed_color", "unconfirmedColor", "draft"],
          ] as const
        ).map(([field, name, part]) => (
          <SettingContainer
            key={field}
            title={t(`${key}.${name}.title`)}
            description={t(`${key}.${name}.description`)}
            grouped
          >
            <div className="flex items-center gap-2">
              {settings[field] && (
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => update({ [field]: null })}
                >
                  {t(`${key}.resetColor`)}
                </Button>
              )}
              <input
                type="color"
                aria-label={t(`${key}.${name}.title`)}
                value={colorsOf(settings)[part]}
                onChange={(e) => update({ [field]: e.target.value })}
              />
            </div>
          </SettingContainer>
        ))}
      </SettingsGroup>

      <SettingsGroup title={t(`${key}.window`)}>
        <SettingContainer
          title={t(`${key}.theme.title`)}
          description={t(`${key}.theme.description`)}
          grouped
        >
          <Dropdown
            options={THEMES.map((theme) => ({
              value: theme,
              label: t(`${key}.theme.${theme}`),
            }))}
            selectedValue={settings.theme}
            onSelect={(theme) => update({ theme: theme as CaptionTheme })}
          />
        </SettingContainer>
        {settings.theme === "custom" && (
          <SettingContainer
            title={t(`${key}.background.title`)}
            description={t(`${key}.background.description`)}
            grouped
          >
            <input
              type="color"
              aria-label={t(`${key}.background.title`)}
              value={settings.custom_background}
              onChange={(e) => update({ custom_background: e.target.value })}
            />
          </SettingContainer>
        )}
        <Slider
          label={t(`${key}.opacity.title`)}
          description={t(`${key}.opacity.description`)}
          grouped
          min={0}
          max={100}
          step={1}
          value={settings.opacity}
          formatValue={(value) => `${Math.round(value)}%`}
          onChange={(opacity) => update({ opacity: Math.round(opacity) })}
        />
        <Slider
          label={t(`${key}.textSize.title`)}
          description={t(`${key}.textSize.description`)}
          grouped
          min={CAPTION_FONT_SIZE.min}
          max={CAPTION_FONT_SIZE.max}
          step={1}
          value={settings.font_size}
          formatValue={(value) => `${Math.round(value)} px`}
          onChange={(size) => update({ font_size: Math.round(size) })}
        />
        <SettingContainer
          title={t(`${key}.font.title`)}
          description={t(`${key}.font.description`)}
          grouped
        >
          <Dropdown
            options={FONTS.map((font) => ({
              value: font,
              label: t(`${key}.font.${font}`),
            }))}
            selectedValue={settings.font}
            onSelect={(font) => update({ font: font as CaptionFont })}
          />
        </SettingContainer>
        {(
          [
            ["blur", "blur"],
            ["always_on_top", "onTop"],
            ["show_original", "showOriginal"],
            ["show_timestamps", "showTimes"],
          ] as const
        ).map(([field, name]) => (
          <ToggleSwitch
            key={field}
            label={t(`${key}.${name}.title`)}
            description={t(`${key}.${name}.description`)}
            grouped
            checked={settings[field]}
            onChange={(checked) => update({ [field]: checked })}
          />
        ))}
      </SettingsGroup>

      <SettingsGroup title={t(`${key}.transcript`)}>
        <div className="flex flex-wrap items-center justify-between gap-2 px-4 py-3">
          <span className="text-sm text-ink-3">
            {t(`${key}.lines`, { count: lines.size })}
          </span>
          <div className="flex gap-2">
            <Button
              variant="secondary"
              size="sm"
              disabled={empty}
              onClick={() =>
                saveTranscript(transcript()).catch((e) =>
                  console.error("Failed to save captions:", e),
                )
              }
            >
              {t(`${key}.save`)}
            </Button>
            <Button
              variant="secondary"
              size="sm"
              disabled={empty}
              onClick={() => navigator.clipboard.writeText(transcript())}
            >
              {t(`${key}.copy`)}
            </Button>
            <Button
              variant="secondary"
              size="sm"
              disabled={lines.size === 0}
              onClick={commands.clearLiveDictation}
            >
              {t(`${key}.clear`)}
            </Button>
          </div>
        </div>
      </SettingsGroup>
    </div>
  );
};
