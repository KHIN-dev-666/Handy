import React from "react";
import { useTranslation } from "react-i18next";
import { type } from "@tauri-apps/plugin-os";
import { commands } from "@/bindings";
import { notify } from "@/stores/noticeStore";
import { useSettings } from "../../hooks/useSettings";
import { ShortcutInput } from "./ShortcutInput";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { SettingContainer } from "../ui/SettingContainer";
import { SettingsGroup } from "../ui/SettingsGroup";
import { Input } from "../ui/Input";
import { Button } from "../ui/Button";

const MIN_OBSERVE_SECS = 10;
const MAX_OBSERVE_SECS = 300;

const RemoveIcon = () => (
  <svg
    className="w-3 h-3"
    fill="none"
    stroke="currentColor"
    viewBox="0 0 24 24"
  >
    <path
      strokeLinecap="round"
      strokeLinejoin="round"
      strokeWidth={2}
      d="M6 18L18 6M6 6l12 12"
    />
  </svg>
);

/** Fork: words Handy learns from the user's own corrections. */
export const AutoLearnedWords: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating, refreshSettings } =
    useSettings();
  const isMac = type() === "macos";

  const enabled = getSetting("auto_learn_enabled") ?? false;
  const observeSecs = getSetting("auto_learn_observe_secs") ?? 45;
  const pending = getSetting("pending_corrections") ?? [];
  const learned = getSetting("learned_words") ?? [];

  // Each command saves the settings and the backend emits settings-changed;
  // refresh anyway so the list updates even if the event is missed.
  const run = async (action: () => Promise<{ status: string }>) => {
    const result = await action();
    if (result.status === "error") {
      notify({ title: t("settings.autoLearn.error") });
    }
    await refreshSettings();
  };

  const handleSecs = (event: React.FocusEvent<HTMLInputElement>) => {
    const value = event.currentTarget.valueAsNumber;
    if (
      Number.isInteger(value) &&
      value >= MIN_OBSERVE_SECS &&
      value <= MAX_OBSERVE_SECS
    ) {
      if (value !== observeSecs) {
        updateSetting("auto_learn_observe_secs", value);
      }
    } else {
      event.currentTarget.value = String(observeSecs);
    }
  };

  return (
    <SettingsGroup title={t("settings.autoLearn.title")}>
      <ShortcutInput shortcutId="learn_correction" grouped={true} />
      {isMac && (
        <>
          <ToggleSwitch
            checked={enabled}
            onChange={(value) => updateSetting("auto_learn_enabled", value)}
            isUpdating={isUpdating("auto_learn_enabled")}
            label={t("settings.autoLearn.enabled.title")}
            description={t("settings.autoLearn.enabled.description")}
            descriptionMode="tooltip"
            grouped={true}
          />
          <SettingContainer
            title={t("settings.autoLearn.observeSecs.title")}
            description={t("settings.autoLearn.observeSecs.description")}
            descriptionMode="tooltip"
            grouped={true}
            layout="horizontal"
            disabled={!enabled}
          >
            <div className="flex items-center space-x-2">
              <Input
                key={observeSecs}
                type="number"
                min={MIN_OBSERVE_SECS}
                max={MAX_OBSERVE_SECS}
                defaultValue={observeSecs}
                onBlur={handleSecs}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.currentTarget.blur();
                  }
                }}
                aria-label={t("settings.autoLearn.observeSecs.title")}
                disabled={!enabled || isUpdating("auto_learn_observe_secs")}
                className="w-20"
              />
              <span className="text-sm text-text">
                {t("settings.autoLearn.observeSecs.unit")}
              </span>
            </div>
          </SettingContainer>
        </>
      )}

      <SettingContainer
        title={t("settings.autoLearn.pending.title")}
        description={t("settings.autoLearn.pending.description")}
        descriptionMode="tooltip"
        grouped={true}
        layout="stacked"
      >
        {pending.length === 0 ? (
          <p className="text-sm text-mid-gray">
            {t("settings.autoLearn.pending.empty")}
          </p>
        ) : (
          <ul className="flex flex-col gap-1">
            {pending.map((item) => (
              <li
                key={`${item.from}\u0000${item.to}`}
                className="flex items-center justify-between gap-2 text-sm"
              >
                <span>
                  {t("settings.autoLearn.pending.pair", {
                    from: item.from,
                    to: item.to,
                  })}
                  <span className="ms-2 text-xs text-mid-gray">
                    {t("settings.autoLearn.pending.seen", {
                      count: item.count,
                    })}
                  </span>
                </span>
                <span className="flex gap-1 shrink-0">
                  <Button
                    variant="primary"
                    size="sm"
                    onClick={() =>
                      run(() =>
                        commands.acceptPendingCorrection(item.from, item.to),
                      )
                    }
                  >
                    {t("settings.autoLearn.pending.add")}
                  </Button>
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() =>
                      run(() =>
                        commands.ignorePendingCorrection(item.from, item.to),
                      )
                    }
                  >
                    {t("settings.autoLearn.pending.ignore")}
                  </Button>
                </span>
              </li>
            ))}
          </ul>
        )}
      </SettingContainer>

      <SettingContainer
        title={t("settings.autoLearn.learned.title")}
        description={t("settings.autoLearn.learned.description")}
        descriptionMode="tooltip"
        grouped={true}
        layout="stacked"
      >
        {learned.length === 0 ? (
          <p className="text-sm text-mid-gray">
            {t("settings.autoLearn.learned.empty")}
          </p>
        ) : (
          <div className="flex flex-wrap gap-1">
            {learned.map((item) => (
              <Button
                key={item.word}
                onClick={() => run(() => commands.forgetLearnedWord(item.word))}
                variant="secondary"
                size="sm"
                className="inline-flex items-center gap-1 cursor-pointer"
                aria-label={t("settings.autoLearn.learned.remove", {
                  word: item.word,
                })}
                title={
                  (item.from ?? []).length > 0
                    ? t("settings.autoLearn.learned.from", {
                        from: (item.from ?? []).join(", "),
                      })
                    : undefined
                }
              >
                <span>{item.word}</span>
                <RemoveIcon />
              </Button>
            ))}
          </div>
        )}
      </SettingContainer>
    </SettingsGroup>
  );
};
