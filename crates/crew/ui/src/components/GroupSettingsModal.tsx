import { useEffect, useRef, useState } from "react";
import { errMsg, type NewLeadInput } from "../api";
import { groupLead, parseItemKey, type GroupWorktree } from "../groups";
import { type LeadDraft, blankLead, leadName, leadReady, newLeadInput } from "../leadBot";
import { useT } from "../LocaleContext";
import type { AgentInfo, Group } from "../types";
import { CopyButton } from "./CopyButton";
import { SettingRow, SettingSwitch } from "./Field";
import { FolderPick } from "./FolderPick";
import { LeadBotForm } from "./LeadBotForm";
import { LeadPicker, type LeadChoice } from "./LeadPicker";
import { Modal } from "./Modal";

type Props = {
  open: boolean;
  group: Group | null;
  /** The bots here: the group's own are offered as its lead. */
  agents: AgentInfo[];
  onClose: () => void;
  onPickFolder: () => Promise<string | null>;
  onLoad: (id: string) => Promise<string>;
  onSave: (
    id: string,
    fields: { path: string; memory: string; base: string; worktree: GroupWorktree },
  ) => Promise<true | false | { conflict: string }>;
  /**
   * Hands the lead on through the daemon: a bot of the group, a new bot, or
   * none. Resolves to the lead it has now; throws why it did not change.
   */
  onSetLead: (group: string, lead: string | null, newLead: NewLeadInput | null) => Promise<string | null>;
  /** Saving: the dialog keeps itself open (Escape, the dimmed area) until done. */
  onBusy?: (busy: boolean) => void;
};

/** The lead the group has now, as the picker's value. */
function leadChoiceOf(group: Group | null): LeadChoice {
  const lead = group ? groupLead(group) : null;
  return lead ? { kind: "bot", id: lead } : { kind: "none" };
}

/** What to ask the daemon for, or null when the pick is the lead it has. */
export function leadChange(
  choice: LeadChoice,
  now: string | null,
): { lead: string | null; make: boolean } | null {
  if (choice.kind === "new") return { lead: null, make: true };
  if (choice.kind === "bot") return choice.id === now ? null : { lead: choice.id, make: false };
  return now ? { lead: null, make: false } : null;
}

/**
 * A group's settings in boxes: its lead (one of its bots, a new bot made as
 * the New bot form makes one, or none), then its folder, worktrees and
 * notes. Nothing is written before Save. The lead goes through the daemon
 * first, so its sub bots follow it; only then the rest.
 */
export function GroupSettingsModal({
  open,
  group,
  agents,
  onClose,
  onPickFolder,
  onLoad,
  onSave,
  onSetLead,
  onBusy,
}: Props) {
  const t = useT();
  const [path, setPath] = useState("");
  const [worktree, setWorktree] = useState<GroupWorktree>("on");
  const [memory, setMemory] = useState("");
  const [choice, setChoice] = useState<LeadChoice>({ kind: "none" });
  const [draft, setDraft] = useState<LeadDraft>(blankLead);
  const [leadError, setLeadError] = useState<{ field: "name" | "cmd"; message: string } | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  // Notes this save tried to write, after a bot saved first. The field shows the latest.
  const [kept, setKept] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const edited = useRef(false);
  const leadRef = useRef<HTMLInputElement>(null);
  // The notes as loaded. A bot may add to them while the dialog is open.
  const base = useRef("");
  // The lead as the dialog found it, or as this dialog last set it. A lead
  // handed on elsewhere meanwhile is not undone by a Save that left the pick
  // alone.
  const leadAtOpen = useRef<string | null>(null);

  useEffect(() => {
    onBusy?.(busy);
  }, [busy]);
  useEffect(() => () => onBusy?.(false), []);

  useEffect(() => {
    if (!open || !group) return;
    setPath(group.path ?? "");
    setWorktree(group.worktree === "off" ? "off" : "on");
    setMemory("");
    setChoice(leadChoiceOf(group));
    leadAtOpen.current = groupLead(group);
    setDraft(blankLead());
    setLeadError(null);
    setFailure(null);
    setKept(null);
    setBusy(false);
    edited.current = false;
    base.current = "";
    void onLoad(group.id).then((text) => {
      if (edited.current) return;
      base.current = text;
      setMemory(text);
    });
  }, [open, group?.id]);

  const bots = (group?.items ?? [])
    .map(parseItemKey)
    .map((item) => (item?.kind === "agent" ? agents.find((a) => a.id === item.id && !a.remote) : undefined))
    .filter((a): a is AgentInfo => !!a);
  const now = group ? groupLead(group) : null;

  async function submit() {
    if (!group || busy) return;
    const change = leadChange(choice, leadAtOpen.current);
    let newLead: NewLeadInput | null = null;
    if (change?.make) {
      const name = leadName(draft, group.name, t).trim();
      if (!leadReady(draft, name)) {
        setLeadError(name ? { field: "cmd", message: t("lead.cmdRequired") } : { field: "name", message: t("lead.nameRequired") });
        if (!name) leadRef.current?.focus();
        return;
      }
      newLead = newLeadInput(draft, name);
    }
    setFailure(null);
    setBusy(true);
    try {
      if (change) {
        try {
          const got = await onSetLead(group.id, change.lead, newLead);
          // Saved: a second Save does not make another bot.
          leadAtOpen.current = got;
          setChoice(got ? { kind: "bot", id: got } : { kind: "none" });
        } catch (err) {
          setFailure(t("groupSettings.leadFailed", { error: errMsg(err).trim().replace(/[.。]+$/, "") }));
          return;
        }
      }
      const saved = await onSave(group.id, { path, memory, base: base.current, worktree });
      if (saved === true) onClose();
      else if (saved && typeof saved === "object") {
        // A load still in flight must not put the old notes back over these.
        edited.current = true;
        base.current = saved.conflict;
        setMemory(saved.conflict);
        setKept(memory);
      }
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal
      open={open}
      title={group ? t("groupSettings.titleOf", { name: group.name }) : t("groupSettings.title")}
      onClose={onClose}
      className="gs-dialog"
    >
      <fieldset className="ng-fieldset" disabled={busy}>
        <div className="set-page gs-page">
          <section className="set-group">
            <h5 className="set-group-title" id="group-lead-title">
              {t("groupSettings.lead")}
            </h5>
            <div className="set-box ng-form lead-form">
              <div className="set-row gs-lead-row">
                <LeadPicker
                  id="group-lead"
                  labelledBy="group-lead-title"
                  bots={bots}
                  current={now}
                  value={choice}
                  active={open}
                  onChange={(next) => {
                    setChoice(next);
                    setLeadError(null);
                    setFailure(null);
                  }}
                />
                <p className="set-note">
                  {choice.kind === "none" && leadAtOpen.current
                    ? t("groupSettings.leadNoneNote")
                    : t("groupSettings.leadNote")}
                </p>
              </div>
              {choice.kind === "new" && group ? (
                <LeadBotForm
                  draft={draft}
                  onDraft={(change) => {
                    setDraft(change);
                    setLeadError(null);
                  }}
                  groupName={group.name}
                  active={open}
                  idBase="group-new-lead"
                  nameRef={leadRef}
                  nameError={leadError?.field === "name" ? leadError.message : null}
                  cmdError={leadError?.field === "cmd" ? leadError.message : null}
                  onEnter={() => void submit()}
                />
              ) : null}
            </div>
          </section>
          <section className="set-group">
            <h5 className="set-group-title">{t("newGroup.groupBox")}</h5>
            <div className="set-box ng-form">
              <SettingRow label={t("newGroup.folder")} htmlFor="group-path" note={t("group.folderHint")} className="ng-row">
                <FolderPick id="group-path" path={path} onPick={onPickFolder} onChange={setPath} />
              </SettingRow>
              <SettingSwitch
                id="group-worktree"
                label={t("groupSettings.worktree")}
                note={t("groupSettings.worktree.hint")}
                checked={worktree === "on"}
                title={worktree === "on" ? t("common.on") : t("common.off")}
                onChange={(e) => setWorktree(e.target.checked ? "on" : "off")}
              />
            </div>
          </section>
          {/* One row named as a title would be: the box goes without one. */}
          <section className="set-group">
            <div className="set-box ng-form">
              <SettingRow
                label={t("groupSettings.memoryLabel")}
                htmlFor="group-memory"
                note={t("groupSettings.memoryNote")}
                wide
                after={
                  kept != null ? (
                    <p className="set-note is-error" role="alert">
                      <span>{t("groupSettings.changed")}</span>
                      <CopyButton text={kept} />
                    </p>
                  ) : null
                }
              >
                <textarea
                  id="group-memory"
                  className="textin memory"
                  placeholder={t("groupSettings.memoryPh")}
                  value={memory}
                  onChange={(e) => {
                    edited.current = true;
                    setMemory(e.target.value);
                  }}
                />
              </SettingRow>
            </div>
          </section>
        </div>
      </fieldset>
      {failure ? (
        <p className="ng-error" role="alert">
          {failure}
        </p>
      ) : null}
      <div className="actions spread">
        <button type="button" className="ghost" disabled={busy} onClick={onClose}>
          {t("common.cancel")}
        </button>
        <button type="button" className="primary" disabled={busy} onClick={() => void submit()}>
          {t("common.save")}
        </button>
      </div>
    </Modal>
  );
}
