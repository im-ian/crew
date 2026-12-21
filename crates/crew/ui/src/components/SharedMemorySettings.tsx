import { useEffect, useRef, useState } from "react";
import { api, errMsg } from "../api";
import { useT } from "../LocaleContext";
import { CopyButton } from "./CopyButton";
import { SettingRow, SettingsGroup } from "./Field";

/**
 * Settings › Shared memory: the short notes every bot reads, the ones
 * `crew share` edits. Crew adds the teammate list itself, so only the notes
 * are here. Saving over notes a bot changed meanwhile is refused, and the
 * newest notes are loaded instead. What this save tried to write stays
 * beside that note, so it can be copied back.
 */
export function SharedMemorySettings({ active }: { active: boolean }) {
  const t = useT();
  const [text, setText] = useState("");
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ kind: "ok" | "warn" | "error"; text: string; mine?: string } | null>(null);
  // The notes as last read, which a save must still find on disk.
  const base = useRef("");

  async function load() {
    try {
      const got = await api.getSharedMemory();
      base.current = got;
      setText(got);
      setLoaded(true);
      return got;
    } catch (err) {
      setMessage({ kind: "error", text: errMsg(err) });
      return null;
    }
  }

  useEffect(() => {
    if (active) void load();
  }, [active]);

  async function save() {
    if (busy) return;
    setBusy(true);
    setMessage(null);
    const mine = text;
    try {
      if (await api.setSharedMemory(mine, base.current)) {
        base.current = mine;
        setMessage({ kind: "ok", text: t("settings.sharedMemory.saved") });
      } else {
        // An empty string is a real load. Only a failed load returns null.
        const latest = await load();
        if (latest !== null) setMessage({ kind: "warn", text: t("settings.sharedMemory.changed"), mine });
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
        {/* The page title already says this. The name stays for the field. */}
        <SettingRow
          className="is-untitled"
          label={t("settings.sharedMemory.label")}
          htmlFor="shared-memory"
          note={t("settings.sharedMemory.note")}
          wide
          after={
            <div className="shared-memory-bar">
              <div className="shared-memory-status">
                <span className="shared-memory-count">{t("settings.sharedMemory.count", { n: text.trim().length })}</span>
                {message ? (
                  <p className={"set-note" + (message.kind === "ok" ? "" : " is-error")} role={message.kind === "ok" ? "status" : "alert"}>
                    <span>{message.text}</span>
                    {message.mine != null ? <CopyButton text={message.mine} /> : null}
                  </p>
                ) : null}
              </div>
              <button type="button" className="primary settings-action" disabled={busy || !loaded || !dirty} onClick={() => void save()}>
                {t("common.save")}
              </button>
            </div>
          }
        >
          <textarea
            id="shared-memory"
            className="textin memory"
            placeholder={t("settings.sharedMemory.ph")}
            value={text}
            disabled={!loaded}
            onChange={(e) => {
              if (message?.kind === "ok") setMessage(null);
              setText(e.target.value);
            }}
          />
        </SettingRow>
      </SettingsGroup>
    </div>
  );
}
