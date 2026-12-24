import React from "react";
import { useTranslation } from "react-i18next";
import { Slider } from "../ui/Slider";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { useSettings } from "../../hooks/useSettings";

interface LowerVolumeWhileRecordingProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

export const LowerVolumeWhileRecording: React.FC<LowerVolumeWhileRecordingProps> =
  React.memo(({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, resetSetting, isUpdating } =
      useSettings();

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
          <Slider
            value={getSetting("lowered_volume_percent") ?? 20}
            onChange={(value) => updateSetting("lowered_volume_percent", value)}
            onReset={() => resetSetting("lowered_volume_percent")}
            isResetting={isUpdating("lowered_volume_percent")}
            disabled={muting}
            min={0}
            max={100}
            step={5}
            label={t("settings.sound.loweredVolume.title")}
            description={t("settings.sound.loweredVolume.description")}
            descriptionMode={descriptionMode}
            grouped={grouped}
            formatValue={(v) => `${v}%`}
          />
        )}
      </>
    );
  });
