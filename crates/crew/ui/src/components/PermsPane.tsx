// 권한, the bot info sheet's fifth tab: what this bot may do to other bots,
// as one of two picks, and how the sub bots it makes are cleared away. A
// pick is saved at once. The rights underneath stay three (`perms.json`); a
// saved set that is neither pick shows no pick and says so.
import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { MessageKey } from "../i18n";
import { useLocale } from "../LocaleContext";
import type { AgentInfo, PermsPreset, PermsView } from "../types";
import { Select } from "./Select";

export const PRESETS: { id: PermsPreset; name: MessageKey; desc: MessageKey; tag: MessageKey }[] = [
  { id: "alone", name: "perms.alone", desc: "perms.aloneDesc", tag: "perms.aloneTag" },
  { id: "with_subs", name: "perms.withSubs", desc: "perms.withSubsDesc", tag: "perms.withSubsTag" },
];

/** How long a maker's sub bots may rest, in minutes. */
export const IDLE_CHOICES = [10, 30, 60, 120];

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function PermsPane({ open, agent }: { open: boolean; agent: AgentInfo | null }) {
  const { t } = useLocale();
  const id = agent?.id ?? null;
  const [view, setView] = useState<PermsView | null>(null);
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
    if (!open || !id) return;
    let live = true;
    const mine = ++seq.current;
    api.getPerms(id).then(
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
  }, [open, id]);

  if (!id) return null;
  if (loadError) {
    return (
      <p className="apply-note is-error" role="alert">
        {t("perms.loadFailed", { error: loadError })}
      </p>
    );
  }
  if (!view) return null;

  function save(change: Parameters<typeof api.setPerms>[1]) {
    if (!id) return;
    const mine = ++seq.current;
    setSaving(true);
    setSaveError("");
    api.setPerms(id, change).then(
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
    n % 60 === 0 ? t("perms.hours", { n: n / 60 }) : t("perms.minutes", { n });
  const idleChoices = IDLE_CHOICES.includes(view.idle_min)
    ? IDLE_CHOICES
    : [...IDLE_CHOICES, view.idle_min].sort((a, b) => a - b);

  return (
    <div className="perms-pane">
      <p className="apply-note perms-intro">{t("perms.intro")}</p>
      {view.sub ? <p className="apply-note perms-sub-note">{t("perms.subBot")}</p> : null}
      <div className="presets" role="radiogroup" aria-label={t("pane.tab.perms")}>
        {PRESETS.map((p) => {
          const on = view.preset === p.id;
          return (
            <button
              key={p.id}
              type="button"
              role="radio"
              aria-checked={on}
              className={"preset" + (on ? " on" : "")}
              disabled={view.sub || saving}
              onClick={() => {
                if (!on) save({ preset: p.id });
              }}
            >
              <span className="p-head">
                <span className="p-dot" aria-hidden />
                <span className="p-name">{t(p.name)}</span>
                <span className="p-tag">{t(p.tag)}</span>
              </span>
              <span className="p-desc">{t(p.desc)}</span>
            </button>
          );
        })}
      </div>
      {view.preset === null && !view.sub ? (
        <p className="apply-note perms-mismatch" role="status">
          {t("perms.mismatch")}
        </p>
      ) : null}
      {saveError ? (
        <p className="apply-note is-error" role="alert">
          {t("perms.saveFailed", { error: saveError })}
        </p>
      ) : null}
      {/* One that works alone makes and removes no sub bots, and a clean-up
          change would save its rights as they are now. */}
      {view.sub || view.preset === "alone" ? null : (
        <>
          <div className="perms-sec-title">{t("perms.cleanup")}</div>
          <div className="perms-switch-row">
            <label className="perms-switch-text" htmlFor={`perms-archive-${id}`}>
              <span>{t("perms.archive")}</span>
              <small>{t("perms.archiveHint")}</small>
            </label>
            <input
              id={`perms-archive-${id}`}
              type="checkbox"
              role="switch"
              className="switch"
              checked={view.archive_on_remove}
              disabled={saving}
              onChange={(e) => save({ archiveOnRemove: e.target.checked })}
            />
          </div>
          <div className="field-block perms-idle">
            <label className="field" htmlFor={`perms-idle-${id}`}>
              {t("perms.idle")}
            </label>
            <Select
              id={`perms-idle-${id}`}
              value={String(view.idle_min)}
              title={t("perms.idle")}
              disabled={saving}
              options={idleChoices.map((n) => ({ value: String(n), label: minutes(n) }))}
              onChange={(v) => save({ idleMin: Number(v) })}
            />
            <p className="field-hint">{t("perms.idleHint")}</p>
          </div>
        </>
      )}
    </div>
  );
}
