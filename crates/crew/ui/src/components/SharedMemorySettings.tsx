import { useEffect, useRef, useState } from "react";
import { api, errMsg } from "../api";
import { useT } from "../LocaleContext";
import { SettingRow, SettingsGroup } from "./Field";

/**
 * Settings › Shared memory: the short notes every bot reads, the ones
 * `crew share` edits. Crew adds the teammate list itself, so only the notes
 * are here. Saving over notes a bot changed meanwhile is refused, and the
 * newest notes are loaded instead.
 */
export function SharedMemorySettings({ active }: { active: boolean }) {
  const t = useT();
  const [text, setText] = useState("");
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ kind: "ok" | "warn" | "error"; text: string } | null>(null);
  // The notes as last read, which a save must still find on disk.
  const base = useRef("");

  async function load() {
    try {
      const got = await api.getSharedMemory();
      base.current = got;
      setText(got);
      setLoaded(true);
    } catch (err) {
      setMessage({ kind: "error", text: errMsg(err) });
    }
  }

  useEffect(() => {
    if (active) void load();
  }, [active]);

  async function save() {
    if (busy) return;
    setBusy(true);
    setMessage(null);
    try {
      if (await api.setSharedMemory(text, base.current)) {
        base.current = text;
          setMessage({ kind: "ok", text: t("settings.sharedMemory.saved") });
      } else {
        await load();
        setMessage({ kind: "warn", text: t("settings.sharedMemory.changed") });
      }
    } catch (err) {
      setMessage({ kind: "error", text: errMsg(err) });
    } finally {
      setBusy(false);
    }
  }

  const dirty = text !== base.current;
  return (
    <div className="set-page shared-memory">
      <SettingsGroup>
        <SettingRow
          label={t("settings.sharedMemory.label")}
          htmlFor="shared-memory"
          note={t("settings.sharedMemory.note")}
          wide
        >
          <textarea
            id="shared-memory"
            className="textin memory"
            placeholder={t("settings.sharedMemory.ph")}
            value={text}
            disabled={!loaded}
            onChange={(e) => {
              setMessage(null);
              setText(e.target.value);
            }}
          />
        </SettingRow>
      </SettingsGroup>
      <div className="shared-memory-bar">
        <span className="shared-memory-count">{t("settings.sharedMemory.count", { n: text.trim().length })}</span>
        <button type="button" className="primary settings-action" disabled={busy || !loaded || !dirty} onClick={() => void save()}>
          {t("common.save")}
        </button>
      </div>
      {message ? (
        <p className={"set-note" + (message.kind === "ok" ? "" : " is-error")} role={message.kind === "ok" ? "status" : "alert"}>
          {message.text}
        </p>
      ) : null}
    </div>
  );
}
