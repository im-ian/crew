import {
  useEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
} from "react";
import { useT } from "../LocaleContext";
import { formatSchedule } from "../schedule";
import type { Routine } from "../types";
import { Play, Trash2 } from "../icons";
import { ContextMenu } from "./ContextMenu";
import { SettingSwitch } from "./Field";

/// A bot, or a channel addressed as `#room` — both keep a routine list.
export type RoutineHost = { id: string; routines?: Routine[] };

type Props = {
  open: boolean;
  agent: RoutineHost | null;
  onToggle: (r: Routine) => Promise<void>;
  onSkip?: (r: Routine, skip: boolean) => Promise<void>;
  onDelete: (r: Routine) => Promise<void>;
  onRun: (r: Routine) => Promise<void>;
};

/// Routines are added and changed by asking a bot in chat, which runs
/// `crew routine`; this sheet only lists them.
export function RoutinesModal({
  open,
  agent,
  onToggle,
  onSkip,
  onDelete,
  onRun,
}: Props) {
  const t = useT();
  const [menu, setMenu] = useState<{ x: number; y: number; r: Routine } | null>(
    null,
  );
  const menuRef = useRef<HTMLDivElement>(null);
  const routines = (agent && agent.routines) || [];

  useEffect(() => {
    if (!open) return;
    setMenu(null);
  }, [open, agent?.id]);

  // Local rather than the app's menu: this one opens inside the right-hand
  // sheet, where it has to be kept on screen, and its Escape must not also
  // close the sheet under it.
  useEffect(() => {
    if (!menu) return;
    menuRef.current?.querySelector("button")?.focus();
    const close = () => setMenu(null);
    function onKey(e: globalThis.KeyboardEvent) {
      if (e.key !== "Escape") return;
      e.preventDefault();
      close();
    }
    document.addEventListener("click", close);
    document.addEventListener("contextmenu", close);
    document.addEventListener("scroll", close, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("blur", close);
    return () => {
      document.removeEventListener("click", close);
      document.removeEventListener("contextmenu", close);
      document.removeEventListener("scroll", close, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("blur", close);
    };
  }, [menu]);

  function openMenu(e: MouseEvent | KeyboardEvent, r: Routine) {
    e.preventDefault();
    // Or the document listener above closes the menu this just opened.
    e.stopPropagation();
    const box = e.currentTarget.getBoundingClientRect();
    const fromKey = !("clientX" in e);
    const x = fromKey ? box.left + 12 : e.clientX;
    const y = fromKey ? box.bottom - 8 : e.clientY;
    setMenu({ x, y, r });
  }

  return (
    <div className="form-stack">
      {menu ? (
        <div className="routine-menu" ref={menuRef}>
          <ContextMenu
            open
            x={menu.x}
            y={menu.y}
            items={[
              {
                type: "action",
                icon: Play,
                label: t("common.runNow"),
                onClick: () => {
                  setMenu(null);
                  void onRun(menu.r);
                },
              },
              { type: "sep" },
              {
                type: "action",
                icon: Trash2,
                label: t("common.delete"),
                danger: true,
                onClick: () => {
                  setMenu(null);
                  void onDelete(menu.r);
                },
              },
            ]}
          />
        </div>
      ) : null}
      <div className="pane-block">
        <div className="pane-label">{t("routine.list")}</div>
        <div className="routine-list">
          {!routines.length ? (
            <div className="empty-routines">{t("routine.empty")}</div>
          ) : (
            routines.map((r) => (
              <div
                className={"routine set-box" + (r.enabled === false ? " is-off" : "")}
                key={r.id || r.name}
                tabIndex={0}
                title={t("routine.menuHint")}
                onContextMenu={(e) => openMenu(e, r)}
                onKeyDown={(e) => {
                  if (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10")) {
                    openMenu(e, r);
                  }
                }}
              >
                {/* Its name and when it runs on the left, on or off at the end;
                    what it asks under them. */}
                <div className="set-row routine-head">
                  <div className="set-head">
                    <div className="set-name routine-text">
                      <div className="routine-name">{r.name || r.id}</div>
                      <div className="routine-meta">{formatSchedule(r.schedule || "", t)}</div>
                      {r.last_skipped ? <div className="routine-meta">{t("routine.lastSkipped")}</div> : null}
                    </div>
                    <div className="set-ctl">
                      {/* The state was a word in the meta line and a button that
                          said the opposite; a switch is both. */}
                      <input
                        type="checkbox"
                        role="switch"
                        className="switch"
                        checked={r.enabled !== false}
                        aria-label={r.name || r.id}
                        title={r.enabled === false ? t("common.off") : t("common.on")}
                        onChange={() => void onToggle(r)}
                      />
                    </div>
                  </div>
                  {r.prompt ? <p className="set-note routine-prompt">{r.prompt}</p> : null}
                </div>
                {onSkip ? (
                  <div className="routine-skip">
                    <SettingSwitch
                      label={t("routine.skip")}
                      note={t("routine.skipNote")}
                      checked={r.skip_if_running === true}
                      title={r.skip_if_running ? t("common.on") : t("common.off")}
                      onChange={(e) => void onSkip(r, e.target.checked)}
                    />
                  </div>
                ) : null}
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  );
}
