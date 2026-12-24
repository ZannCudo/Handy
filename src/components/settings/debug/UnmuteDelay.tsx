import React from "react";
import { useTranslation } from "react-i18next";
import { Slider } from "../../ui/Slider";
import { useSettings } from "../../../hooks/useSettings";

interface UnmuteDelayProps {
  descriptionMode?: "tooltip" | "inline";
  grouped?: boolean;
}

export const UnmuteDelay: React.FC<UnmuteDelayProps> = ({
  descriptionMode = "tooltip",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { settings, updateSetting, resetSetting, isUpdating } = useSettings();

  const handleDelayChange = (value: number) => {
    updateSetting("unmute_delay_ms", value);
  };

  return (
    <Slider
      value={settings?.unmute_delay_ms ?? 0}
      onChange={handleDelayChange}
      onReset={() => resetSetting("unmute_delay_ms")}
      isResetting={isUpdating("unmute_delay_ms")}
      min={0}
      max={2000}
      step={50}
      label={t("settings.debug.unmuteDelay.title")}
      description={t("settings.debug.unmuteDelay.description")}
      descriptionMode={descriptionMode}
      grouped={grouped}
      formatValue={(v) => `${v}ms`}
    />
  );
};
