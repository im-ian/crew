import { useEffect, useRef, useState } from "react";
import type { AvatarShape } from "../avatar";
import { useT } from "../LocaleContext";
import { cliFromCmd, formatCmd } from "../options";
import type { AgentInfo, CliKind } from "../types";
import { Avatar } from "./Avatar";
import { FacePop } from "./FacePicker";
import { SettingRow, SettingsGroup } from "./Field";
import { ModelPicker } from "./ModelPicker";
import { commitName } from "../rename";

type Props = {
  open: boolean;
  agent: AgentInfo | null;
  onReset: () => void;
  /** Closes this sheet and opens the existing remove confirm. */
  onRemove: () => void;
  onSetFace: (shape?: string | null, color?: string | null) => Promise<void>;
  onSave: (fields: {
    name: string;
    model: string;
    effort: string;
    cwd: string;
  }) => Promise<void>;
  onSetCli: (cli: CliKind, cmd?: string) => Promise<boolean>;
};

export function InfoPane({
  open,
  agent,
  onReset,
  onRemove,
  onSetFace,
  onSave,
  onSetCli,
}: Props) {
  const t = useT();
  const fromAgent = cliFromCmd(agent?.cmd, agent?.headless);
  const [draftCli, setDraftCli] = useState<CliKind | null>(null);
  const cli = draftCli ?? fromAgent;
  const [name, setName] = useState("");
  const [model, setModel] = useState("");
  const [effort, setEffort] = useState("");
  const [cwd, setCwd] = useState("");
  const [command, setCommand] = useState("");
  const saveTimer = useRef<number | null>(null);
  // Set on the remove press, before the focused field blurs, so that blur
  // and the folder's 400ms timer do not save onto a bot that is going away.
  const skipSave = useRef(false);
  // Until the list refreshes the card still shows the old CLI's models, and a
  // pick from it would land on the new CLI.
  const switching = useRef(false);
  // The name saved is the bot's own until its draft is committed: a model or
  // folder saved meanwhile never carries a half-typed name along.
  const savedName = agent?.name || agent?.id || "";
  const fieldsRef = useRef({ name: savedName, model, effort, cwd });
  fieldsRef.current = { name: savedName, model, effort, cwd };

  const cmdKey = agent?.cmd?.join("\0") ?? "";
  useEffect(() => {
    setDraftCli(null);
    setCommand(formatCmd(agent?.cmd));
  }, [open, agent?.id, agent?.headless, cmdKey]);

  useEffect(() => {
    if (open) skipSave.current = false;
  }, [open, agent?.id]);

  const seenAgent = useRef(agent?.id);
  const externalName = useRef<string | null>(null);
  const nameOpen = useRef(open);
  useEffect(() => {
    if (!open || !agent) return;
    setModel(agent.model || "");
    setEffort(agent.effort || "");
    setCwd(agent.cwd || "");
  }, [open, agent?.id]);

  // A rail or header rename updates this field, unless a draft is already in it.
  useEffect(() => {
    if (!open || !agent) {
      nameOpen.current = open;
      return;
    }
    const next = agent.name || agent.id || "";
    const switched = seenAgent.current !== agent.id || !nameOpen.current;
    nameOpen.current = true;
    seenAgent.current = agent.id;
    setName((cur) =>
      switched || externalName.current === null || cur === externalName.current ? next : cur,
    );
    externalName.current = next;
  }, [open, agent?.id, agent?.name]);

  function dropSaveTimer() {
    if (saveTimer.current) {
      window.clearTimeout(saveTimer.current);
      saveTimer.current = null;
    }
  }

  function scheduleSave(next?: Partial<typeof fieldsRef.current>) {
    if (skipSave.current) return;
    const merged = { ...fieldsRef.current, ...next };
    fieldsRef.current = merged;
    if (saveTimer.current) window.clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(() => {
      saveTimer.current = null;
      if (skipSave.current) return;
      void onSave(fieldsRef.current);
    }, 400);
  }

  /** The name typed so far, saved once: on Enter or on leaving the field. Empty or unchanged is not sent. */
  function commitNameDraft() {
    if (skipSave.current) return;
    const next = commitName(name, savedName);
    if (!next) {
      if (name !== savedName) setName(savedName);
      return;
    }
    void flushSave({ name: next });
  }

  async function flushSave(next?: Partial<typeof fieldsRef.current>) {
    dropSaveTimer();
    if (skipSave.current) return;
    const merged = { ...fieldsRef.current, ...next };
    fieldsRef.current = merged;
    await onSave(merged);
  }

  return (
    <div className="form-stack">
      <div className="info-hero">
        <FacePop
          key={agent?.id || "face"}
          active={open}
          id={agent?.id}
          shape={agent?.avatar_shape}
          color={agent?.avatar_color}
          onShape={(next: AvatarShape) => {
            void onSetFace(next, undefined);
          }}
          onColor={(next) => {
            void onSetFace(undefined, next);
          }}
          onFace={(nextShape, nextColor) => {
            void onSetFace(nextShape, nextColor);
          }}
        >
          <Avatar
            className="info-avatar"
            id={agent?.id}
            name={agent?.name || agent?.id}
            src={agent?.avatar}
            shape={agent?.avatar_shape}
            color={agent?.avatar_color}
            status={agent?.status}
          />
        </FacePop>
      </div>
      <SettingsGroup>
      <SettingRow wide label={t("field.name")} htmlFor="info-name">
        <input
          id="info-name"
          className="textin"
          placeholder={t("info.namePh")}
          value={name}
          onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === "Enter") {
              e.preventDefault();
              commitNameDraft();
            } else if (e.key === "Escape") {
              // Back to the saved name; the next Esc closes the panel.
              if (name !== savedName) {
                e.preventDefault();
                e.stopPropagation();
                setName(savedName);
              }
            }
          }}
          onBlur={commitNameDraft}
        />
      </SettingRow>
      {/* A bot on its own command has no CLI to pick for. */}
      {cli ? (
        <SettingRow wide label={t("field.ai")} note={agent?.api_key ? t("info.onKey", { name: agent.api_key }) : null}>
          <ModelPicker
            cli={cli}
            model={model}
            effort={effort}
            command={command}
            active={open}
            onCli={async (next) => {
              if (next === "custom") {
                setDraftCli("custom");
                setCommand("");
                return;
              }
              // Reselecting the bot's CLI cancels a Command draft. set_cli
              // would succeed without changing anything, and the empty model
              // would then be saved over the real one.
              if (next === fromAgent) {
                setDraftCli(null);
                setCommand(formatCmd(agent?.cmd));
                return;
              }
              if (switching.current) return;
              switching.current = true;
              try {
                // Land pending edits under the old CLI; the switch drops its model.
                await flushSave();
                if (await onSetCli(next)) {
                  setDraftCli(null);
                  setModel("");
                }
              } finally {
                switching.current = false;
              }
            }}
            onCommand={setCommand}
            onCommandCommit={async (raw) => {
              const trimmed = raw.trim();
              if (!trimmed || trimmed === formatCmd(agent?.cmd).trim()) {
                setDraftCli(null);
                setCommand(formatCmd(agent?.cmd));
                return;
              }
              if (switching.current) return;
              switching.current = true;
              try {
                await flushSave();
                if (await onSetCli("custom", trimmed)) {
                  setDraftCli(null);
                  setModel("");
                }
              } finally {
                switching.current = false;
              }
            }}
            onModel={(next) => {
              if (switching.current) return;
              setModel(next);
              void flushSave({ model: next });
            }}
            onEffort={(next) => {
              if (switching.current) return;
              setEffort(next);
              void flushSave({ effort: next });
            }}
          />
        </SettingRow>
      ) : null}
      <SettingRow wide label={t("field.cwd")} htmlFor="info-cwd" note={t("info.applyNote")}>
        <input
          id="info-cwd"
          className="textin"
          placeholder={t("info.cwdPh")}
          value={cwd}
          onChange={(e) => {
            setCwd(e.target.value);
            scheduleSave({ cwd: e.target.value });
          }}
          onBlur={() => void flushSave()}
        />
      </SettingRow>
      </SettingsGroup>
      <div className="actions info-actions">
        <button type="button" className="danger" onClick={onReset}>
          {t("info.clearChat")}
        </button>
        {agent && !agent.remote ? (
          <button
            type="button"
            className="danger"
            onPointerDown={() => {
              skipSave.current = true;
              dropSaveTimer();
            }}
            onClick={onRemove}
          >
            {agent.sub ? t("menu.removeSubNow") : t("menu.deleteBot")}
          </button>
        ) : null}
      </div>
    </div>
  );
}
