import React from "react";
import { FilePlus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";
import { notify } from "@/stores/noticeStore";
import { useTranscriptionJobsStore } from "@/stores/transcriptionJobsStore";
import { Button } from "../../ui/Button";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { AccelerationSelector } from "../AccelerationSelector";
import { CustomWords } from "../CustomWords";
import { FillerWordRemoval } from "../FillerWordRemoval";
import { LongFormChunking } from "../LongFormChunking";
import { ModelSettingsCard } from "../general/ModelSettingsCard";
import { HistoryList, OpenRecordingsButton } from "../history/HistorySettings";
import { pickAndTranscribeFiles } from "../history/transcribeFiles";

export const TranscribeSettings: React.FC = () => {
  const { t } = useTranslation();
  // The model can't be swapped while a file is being transcribed.
  const transcribing = useTranscriptionJobsStore(
    (state) => Object.keys(state.jobs).length > 0,
  );

  const reloadModel = async () => {
    const result = await commands.reloadTranscriptionModel();
    if (result.status !== "ok") {
      console.error("Failed to reload the model:", result.error);
    }
  };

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
      {/* The same setting as under Advanced, applied straight away. */}
      <SettingsGroup>
        <AccelerationSelector
          descriptionMode="tooltip"
          grouped={true}
          disabled={transcribing}
          onChanged={reloadModel}
        />
      </SettingsGroup>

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
