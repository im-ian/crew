import { useEffect, useRef, useState } from "react";
import { api, errMsg } from "../api";
import type { MessageKey } from "../i18n";
import { useT } from "../LocaleContext";
import { ConfirmDialog } from "./ConfirmDialog";
import { SettingRow, SettingsGroup } from "./Field";
import { Seg } from "./Seg";

/** The choices, shortest first, as the daemon names them. */
const CHOICES: readonly { value: string; label: MessageKey }[] = [
  { value: "1", label: "settings.retention.1" },
  { value: "7", label: "settings.retention.7" },
  { value: "14", label: "settings.retention.14" },
  { value: "30", label: "settings.retention.30" },
  { value: "90", label: "settings.retention.90" },
  { value: "365", label: "settings.retention.365" },
  { value: "forever", label: "settings.retention.forever" },
];

/**
 * Whether going from `from` to `to` can delete lines that stay now. A choice
 * that could not be read deletes nothing, as keeping them does.
 */
export function shortens(from: string | null, to: string): boolean {
  const rank = (keep: string | null) => {
    const at = CHOICES.findIndex((c) => c.value === keep);
    return at < 0 ? CHOICES.length - 1 : at;
  };
  return rank(to) < rank(from);
}

/**
 * Settings › Storage: how long chat lines are kept. A shorter time says what
 * would be deleted and asks first.
 */
export function RetentionSetting({ active }: { active: boolean }) {
  const t = useT();
  // undefined until read; null when the saved choice cannot be read.
  const [keep, setKeep] = useState<string | null | undefined>(undefined);
  const [asking, setAsking] = useState<{ keep: string; rows: number; chats: number; cutoff: number } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  // A closed pane drops a count still on its way.
  const shown = useRef(active);
  shown.current = active;

  useEffect(() => {
    setAsking(null);
    setError("");
    if (!active) return;
    api.getChatRetention().then(setKeep, (err) => setError(errMsg(err)));
  }, [active]);

  async function run(work: () => Promise<void>) {
    setBusy(true);
    setError("");
    try {
      await work();
    } catch (err) {
      setError(errMsg(err));
    } finally {
      setBusy(false);
    }
  }

  const apply = (next: string, cutoff: number | null = null) =>
    run(async () => {
      try {
        await api.setChatRetention(next, cutoff);
      } catch (err) {
        // Refused: the choice here may be old (changed on the phone).
        setKeep(await api.getChatRetention());
        throw err;
      }
      setKeep(next);
    });

  function choose(next: string) {
    if (keep === undefined || next === keep) return;
    if (!shortens(keep, next)) {
      void apply(next);
      return;
    }
    void run(async () => {
      const count = await api.previewChatRetention(next);
      if (shown.current) setAsking({ keep: next, ...count });
    });
  }

  const options = CHOICES.map((c) => ({ value: c.value, label: t(c.label) }));
  const period = options.find((o) => o.value === asking?.keep)?.label ?? "";

  return (
    <SettingsGroup>
      <SettingRow
        wide
        className="retention-row"
        label={t("settings.retention.title")}
        note={t("settings.retention.note")}
        after={
          <>
            {keep === null ? (
              <p className="set-note is-error">{t("settings.retention.unreadable")}</p>
            ) : null}
            {error ? (
              <p className="set-note is-error" role="alert">{error}</p>
            ) : null}
          </>
        }
      >
        <Seg
          value={keep ?? ""}
          options={options}
          disabled={busy || keep === undefined}
          title={t("settings.retention.title")}
          onChange={choose}
        />
      </SettingRow>
      <ConfirmDialog
        open={!!asking}
        kind="shorten-retention"
        retention={asking ? { period, rows: asking.rows, chats: asking.chats } : null}
        onCancel={() => setAsking(null)}
        onConfirm={() => {
          const picked = asking;
          setAsking(null);
          if (picked) void apply(picked.keep, picked.cutoff);
        }}
      />
    </SettingsGroup>
  );
}
