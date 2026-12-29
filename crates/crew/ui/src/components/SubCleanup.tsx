// 서브 봇 정리, at the foot of a lead's 정보 tab: whether the sub bots it
// makes keep their chats when they go, and how long they may rest. Only a
// group's lead makes sub bots (a fixed rule in the daemon), so only a lead
// has this; saving it gives no right.
import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { TFn } from "../i18n";
import { useLocale } from "../LocaleContext";
import type { AgentInfo, Group, SubCleanupView } from "../types";
import { Select } from "./Select";
import { SettingRow, SettingSwitch, SettingsGroup } from "./Field";

/** How long a maker's sub bots may rest, in minutes. */
export const IDLE_CHOICES = [10, 30, 60, 120, 1_440, 4_320, 10_080, 43_200];

/** `n` minutes as the setting and the spawn card say it. */
export function idleChoiceLabel(n: number, t: TFn): string {
  if (n > 0 && n % 1_440 === 0) return t("subCleanup.days", { n: n / 1_440 });
  if (n > 0 && n % 60 === 0) return t("subCleanup.hours", { n: n / 60 });
  return t("subCleanup.minutes", { n });
}

/** `id` leads a group it is in. The daemon says so too before it shows. */
export function leadsGroup(groups: readonly Group[], id: string | null | undefined): boolean {
  if (!id) return false;
  return groups.some((g) => g.lead === id && g.items.includes(`agent:${id}`));
}

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function SubCleanup({
  open,
  agent,
  leads,
}: {
  open: boolean;
  agent: AgentInfo | null;
  /** It leads its group, as the sidebar's groups say. */
  leads: boolean;
}) {
  const { t } = useLocale();
  const id = agent?.id ?? null;
  // A bot another bot made leads nothing, whatever the group says.
  const wanted = open && !!id && leads && !agent?.sub;
  const [view, setView] = useState<SubCleanupView | null>(null);
  const [loadError, setLoadError] = useState("");
  const [saveError, setSaveError] = useState("");
  const [saving, setSaving] = useState(false);
  // A later save's answer wins over an earlier one that comes back after it.
  const seq = useRef(0);

  useEffect(() => {
    setView(null);
    setLoadError("");
    setSaveError("");
    // A save still on its way is dropped below: nothing would clear this.
    setSaving(false);
    if (!wanted || !id) return;
    let live = true;
    const mine = ++seq.current;
    api.getSubCleanup(id).then(
      (next) => {
        if (live && mine === seq.current) setView(next);
      },
      (err) => {
        if (live) setLoadError(errorText(err));
      },
    );
    return () => {
      live = false;
    };
  }, [wanted, id]);

  if (!wanted || !id) return null;
  if (loadError) {
    return (
      <section className="sub-cleanup" aria-label={t("subCleanup.title")}>
        <SettingsGroup title={t("subCleanup.title")}>
          <div className="set-row">
            <p className="set-note is-error" role="alert">
              {t("subCleanup.loadFailed", { error: loadError })}
            </p>
          </div>
        </SettingsGroup>
      </section>
    );
  }
  if (!view || !view.lead || view.sub) return null;

  function save(change: Parameters<typeof api.setSubCleanup>[1]) {
    if (!id) return;
    const mine = ++seq.current;
    setSaving(true);
    setSaveError("");
    api.setSubCleanup(id, change).then(
      (next) => {
        if (mine !== seq.current) return;
        setView(next);
        setSaving(false);
      },
      (err) => {
        if (mine !== seq.current) return;
        setSaveError(errorText(err));
        setSaving(false);
      },
    );
  }

  const minutes = (n: number) => idleChoiceLabel(n, t);
  const idleChoices = IDLE_CHOICES.includes(view.idle_min)
    ? IDLE_CHOICES
    : [...IDLE_CHOICES, view.idle_min].sort((a, b) => a - b);

  return (
    <section className="sub-cleanup" aria-label={t("subCleanup.title")}>
      <SettingsGroup title={t("subCleanup.title")} lede={t("subCleanup.intro")}>
        <SettingSwitch
          id={`sub-cleanup-archive-${id}`}
          label={t("subCleanup.archive")}
          note={t("subCleanup.archiveHint")}
          checked={view.archive_on_remove}
          disabled={saving}
          title={view.archive_on_remove ? t("common.on") : t("common.off")}
          onChange={(e) => save({ archiveOnRemove: e.target.checked })}
        />
        <SettingRow
          className="sub-cleanup-idle"
          label={t("subCleanup.idle")}
          htmlFor={`sub-cleanup-idle-${id}`}
          note={t("subCleanup.idleHint")}
          after={
            saveError ? (
              <p className="set-note is-error" role="alert">
                {t("subCleanup.saveFailed", { error: saveError })}
              </p>
            ) : null
          }
        >
          <Select
            id={`sub-cleanup-idle-${id}`}
            value={String(view.idle_min)}
            title={t("subCleanup.idle")}
            disabled={saving}
            options={idleChoices.map((n) => ({ value: String(n), label: minutes(n) }))}
            onChange={(v) => save({ idleMin: Number(v) })}
          />
        </SettingRow>
      </SettingsGroup>
    </section>
  );
}
