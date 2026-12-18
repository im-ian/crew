import type { Ref } from "react";
import { useT } from "../LocaleContext";
import { Star } from "../icons";
import { type LeadDraft, defaultLeadName } from "../leadBot";
import { effortOnCli } from "../options";
import { Avatar } from "./Avatar";
import { FacePop } from "./FacePicker";
import { SettingRow } from "./Field";
import { ModelPicker } from "./ModelPicker";

type Props = {
  draft: LeadDraft;
  /** Gets a change to apply to the draft as it is then (a state setter). */
  onDraft: (change: (draft: LeadDraft) => LeadDraft) => void;
  /** The group it will lead: its name is the lead's until the user types one. */
  groupName: string;
  /** The dialog is open: the pickers read their lists and close with it. */
  active: boolean;
  /** Prefix for the fields' ids. */
  idBase: string;
  nameRef?: Ref<HTMLInputElement>;
  /** A blank name, said under the name field. */
  nameError?: string | null;
  /** A custom AI with no command, said in the AI card's command field. */
  cmdError?: string | null;
  /** Enter in the name field. */
  onEnter?: () => void;
};

/**
 * A new lead bot, as the New bot form makes one: its face (shape and color),
 * name, AI, model and effort. Rows of the box it sits in: the face with the
 * name it will have and the lead badge, then one row each for the name and
 * the AI, their controls in the same column as the rest of the dialog's.
 */
export function LeadBotForm({ draft, onDraft, groupName, active, idBase, nameRef, nameError, cmdError, onEnter }: Props) {
  const t = useT();
  const shown = draft.named ? draft.name : defaultLeadName(groupName, t);
  const set = (part: Partial<LeadDraft>) => onDraft((d) => ({ ...d, ...part }));
  return (
    <>
      <div className="set-row lead-hero">
        <FacePop
          active={active}
          id={idBase}
          shape={draft.shape || null}
          color={draft.color || null}
          onShape={(shape) => set({ shape })}
          onColor={(color) => set({ color })}
          onFace={(shape, color) => set({ shape, color })}
          badge={
            <span className="lead-hero-star" aria-hidden="true">
              <Star size={16} />
            </span>
          }
        >
          <Avatar
            className="new-avatar lead-avatar"
            id={idBase}
            name={shown.trim() || "lead"}
            shape={draft.shape || null}
            color={draft.color || null}
          />
        </FacePop>
        <div className="lead-hero-text">
          <span className="lead-hero-name">
            <span className="lead-hero-label">{shown.trim() || t("lead.namePh")}</span>
            <span className="lead-tag">{t("lead.tag")}</span>
          </span>
          <span className="lead-hero-hint">{t("lead.faceHint")}</span>
        </div>
      </div>
      <SettingRow
        label={t("field.name")}
        htmlFor={`${idBase}-name`}
        note={nameError || undefined}
        noteError={!!nameError}
        className="ng-row"
      >
        <input
          id={`${idBase}-name`}
          ref={nameRef}
          className="textin"
          placeholder={t("lead.namePh")}
          autoComplete="off"
          value={shown}
          aria-invalid={nameError ? true : undefined}
          onChange={(e) => set({ name: e.target.value, named: true })}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.nativeEvent.isComposing && onEnter) {
              e.preventDefault();
              onEnter();
            }
          }}
        />
      </SettingRow>
      <SettingRow
        label={t("field.ai")}
        className="ng-row lead-ai"
        note={cmdError || undefined}
        noteError={!!cmdError}
      >
        <ModelPicker
          cli={draft.cli}
          model={draft.model}
          effort={draft.effort}
          active={active}
          pickInstalled
          command={draft.cmd}
          commandError={cmdError || undefined}
          onCli={(cli) =>
            onDraft((d) => ({
              ...d,
              cli,
              model: "",
              effort: effortOnCli(cli, d.effort),
              cmd: cli === "custom" ? "" : d.cmd,
            }))
          }
          onModel={(model) => set({ model })}
          onEffort={(effort) => set({ effort })}
          onCommand={(cmd) => set({ cmd })}
        />
      </SettingRow>
    </>
  );
}
