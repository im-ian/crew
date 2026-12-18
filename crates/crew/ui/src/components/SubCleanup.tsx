// 서브 봇 정리, at the foot of a lead's 정보 tab: whether the sub bots it
// makes keep their chats when they go, and how long they may rest. Only a
// group's lead makes sub bots (a fixed rule in the daemon), so only a lead
// has this; saving it gives no right.
import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import { useLocale } from "../LocaleContext";
import type { AgentInfo, Group, SubCleanupView } from "../types";
import { Select } from "./Select";

/** How long a maker's sub bots may rest, in minutes. */
export const IDLE_CHOICES = [10, 30, 60, 120];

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
      <section className="sub-cleanup">
        <div className="sub-cleanup-title">{t("subCleanup.title")}</div>
        <p className="apply-note is-error" role="alert">
          {t("subCleanup.loadFailed", { error: loadError })}
        </p>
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

  const minutes = (n: number) =>
    n % 60 === 0 ? t("subCleanup.hours", { n: n / 60 }) : t("subCleanup.minutes", { n });
  const idleChoices = IDLE_CHOICES.includes(view.idle_min)
    ? IDLE_CHOICES
    : [...IDLE_CHOICES, view.idle_min].sort((a, b) => a - b);

  return (
    <section className="sub-cleanup" aria-label={t("subCleanup.title")}>
      <div className="sub-cleanup-title">{t("subCleanup.title")}</div>
      <p className="apply-note sub-cleanup-intro">{t("subCleanup.intro")}</p>
      <div className="sub-cleanup-switch-row">
        <label className="sub-cleanup-switch-text" htmlFor={`sub-cleanup-archive-${id}`}>
          <span>{t("subCleanup.archive")}</span>
          <small>{t("subCleanup.archiveHint")}</small>
        </label>
        <input
          id={`sub-cleanup-archive-${id}`}
          type="checkbox"
          role="switch"
          className="switch"
          checked={view.archive_on_remove}
          disabled={saving}
          onChange={(e) => save({ archiveOnRemove: e.target.checked })}
        />
      </div>
      <div className="field-block sub-cleanup-idle">
        <label className="field" htmlFor={`sub-cleanup-idle-${id}`}>
          {t("subCleanup.idle")}
        </label>
        <Select
          id={`sub-cleanup-idle-${id}`}
          value={String(view.idle_min)}
          title={t("subCleanup.idle")}
          disabled={saving}
          options={idleChoices.map((n) => ({ value: String(n), label: minutes(n) }))}
          onChange={(v) => save({ idleMin: Number(v) })}
        />
        <p className="field-hint">{t("subCleanup.idleHint")}</p>
      </div>
      {saveError ? (
        <p className="apply-note is-error" role="alert">
          {t("subCleanup.saveFailed", { error: saveError })}
        </p>
      ) : null}
    </section>
  );
}
