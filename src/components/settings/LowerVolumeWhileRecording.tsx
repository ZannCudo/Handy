import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import { Input } from "../ui/Input";
import { SettingContainer } from "../ui/SettingContainer";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { useSettings } from "../../hooks/useSettings";

// A slider for rough changes and a box for typing an exact number, 1 to 100.
const PercentInput: React.FC<{
  value: number;
  label: string;
  disabled: boolean;
  onChange: (value: number) => void;
}> = ({ value, label, disabled, onChange }) => {
  // What's being typed; `null` when the box just shows the saved value.
  const [draft, setDraft] = useState<string | null>(null);

  const commit = () => {
    const typed = Math.round(Number(draft));
    if (draft?.trim() && Number.isFinite(typed)) {
      onChange(Math.min(100, Math.max(1, typed)));
    }
    setDraft(null);
  };

  return (
    <div className="flex items-center gap-2">
      <input
        type="range"
        aria-label={label}
        min={1}
        max={100}
        step={1}
        value={value}
        disabled={disabled}
        onChange={(e) => onChange(Number(e.target.value))}
        className="w-32 cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed"
        style={{ accentColor: "var(--color-background-ui)" }}
      />
      <Input
        type="number"
        aria-label={label}
        min={1}
        max={100}
        value={draft ?? value}
        disabled={disabled}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") e.currentTarget.blur();
        }}
        className="w-20"
      />
      <span className="text-sm text-text">%</span>
    </div>
  );
};

interface LowerVolumeWhileRecordingProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

export const LowerVolumeWhileRecording: React.FC<LowerVolumeWhileRecordingProps> =
  React.memo(({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    const enabled = getSetting("lower_volume_while_recording") ?? false;
    // Muting takes precedence, so these have no effect while it is on.
    const muting = getSetting("mute_while_recording") ?? false;

    return (
      <>
        <ToggleSwitch
          checked={enabled}
          onChange={(value) =>
            updateSetting("lower_volume_while_recording", value)
          }
          isUpdating={isUpdating("lower_volume_while_recording")}
          disabled={muting}
          label={t("settings.sound.lowerVolume.label")}
          description={t("settings.sound.lowerVolume.description")}
          descriptionMode={descriptionMode}
          grouped={grouped}
        />
        {enabled && (
          <SettingContainer
            title={t("settings.sound.loweredVolume.title")}
            description={t("settings.sound.loweredVolume.description")}
            descriptionMode={descriptionMode}
            grouped={grouped}
            disabled={muting}
          >
            <PercentInput
              value={getSetting("lowered_volume_percent") ?? 20}
              label={t("settings.sound.loweredVolume.title")}
              disabled={muting}
              onChange={(value) =>
                updateSetting("lowered_volume_percent", value)
              }
            />
          </SettingContainer>
        )}
      </>
    );
  });
