import React from "react";
import { FilePlus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { notify } from "@/stores/noticeStore";
import { Button } from "../../ui/Button";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { CustomWords } from "../CustomWords";
import { FillerWordRemoval } from "../FillerWordRemoval";
import { LongFormChunking } from "../LongFormChunking";
import { ModelSettingsCard } from "../general/ModelSettingsCard";
import { HistoryList, OpenRecordingsButton } from "../history/HistorySettings";
import { pickAndTranscribeFiles } from "../history/transcribeFiles";

export const TranscribeSettings: React.FC = () => {
  const { t } = useTranslation();

  const chooseFiles = async () => {
    try {
      await pickAndTranscribeFiles();
    } catch (error) {
      console.error("Failed to pick a file to transcribe:", error);
      notify({ title: t("settings.history.transcribeFailed") });
    }
  };

  return (
    <div className="max-w-3xl w-full mx-auto space-y-6">
      <div className="flex flex-col items-center gap-3 px-4 py-6 text-center rounded-lg border-2 border-dashed border-line">
        <p className="text-sm text-ink-2">{t("settings.transcribe.hint")}</p>
        <Button onClick={chooseFiles} className="flex items-center gap-2">
          <FilePlus className="w-4 h-4" />
          <span>{t("settings.history.transcribeFile")}</span>
        </Button>
      </div>

      {/* These settings are shared with dictation. */}
      <ModelSettingsCard />
      <SettingsGroup title={t("settings.transcribe.options")}>
        <FillerWordRemoval descriptionMode="tooltip" grouped={true} />
        <CustomWords descriptionMode="tooltip" grouped />
        <LongFormChunking descriptionMode="tooltip" grouped={true} />
      </SettingsGroup>

      <div className="space-y-2">
        <div className="px-4 flex items-center justify-between">
          <h2 className="text-xs font-medium text-ink-3 uppercase tracking-wide">
            {t("settings.transcribe.files")}
          </h2>
          <OpenRecordingsButton />
        </div>
        <HistoryList filesOnly />
      </div>
    </div>
  );
};
