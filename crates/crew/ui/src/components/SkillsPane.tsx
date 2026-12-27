import { useEffect, useRef, useState } from "react";
import { useT } from "../LocaleContext";
import { api } from "../api";
import { Plus } from "../icons";
import type { AgentInfo, Group, Skill, SkillOnly } from "../types";
import { BotField, readBots, writeBots } from "./AnswerPicks";
import { ConfirmDialog } from "./ConfirmDialog";
import { Field, SwitchRow } from "./Field";
import { Modal } from "./Modal";

type Props = {
  open: boolean;
  onClose: () => void;
  /** What a skill can be kept to. */
  agents: AgentInfo[];
  groups: readonly Group[];
  /** The skill to open on, when there is one. */
  initial?: string | null;
};

export function SkillsPane({ open, onClose, agents, groups, initial = null }: Props) {
  const t = useT();
  const [skills, setSkills] = useState<Skill[]>([]);
  const [editing, setEditing] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [body, setBody] = useState("");
  const [about, setAbout] = useState("");
  // null: every bot.
  const [only, setOnly] = useState<SkillOnly | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  // What waits for a yes: deleting the open skill, leaving unsaved edits for
  // where `go` leads, or writing over another skill that has the typed name.
  const [ask, setAsk] = useState<
    | { kind: "delete-skill"; name: string }
    | { kind: "discard-edits"; go: () => void }
    | { kind: "overwrite-skill"; name: string }
    | null
  >(null);
  const nameRef = useRef<HTMLInputElement>(null);
  const saved = skills.find((s) => s.name === editing);
  const dirty =
    !saved ||
    name.trim() !== saved.name ||
    body !== saved.body ||
    about !== (saved.about ?? "") ||
    JSON.stringify(only) !== JSON.stringify(saved.only ?? null);
  const unsaved = saved ? dirty : Boolean(name.trim() || body.trim() || about.trim() || only);
  // What was picked and is still here; a bot or group that is gone drops out.
  const picked = only && {
    bots: only.bots.filter((id) => agents.some((a) => a.id === id)),
    groups: only.groups.filter((id) => groups.some((g) => g.id === id)),
  };
  // A comma would read as the next pick.
  const chip = (name: string) => name.replace(/,\s/g, " ");
  const picks = writeBots([
    ...(picked?.bots ?? []).map((id) => {
      const a = agents.find((x) => x.id === id)!;
      return { id, name: chip(a.name || id), group: false };
    }),
    ...(picked?.groups ?? []).map((id) => ({ id, name: chip(groups.find((g) => g.id === id)!.name), group: true })),
  ]);

  useEffect(() => {
    if (!open) return;
    load(null);
    void api
      .listSkills()
      .then((list) => {
        setSkills(list);
        const at = list.find((s) => s.name === initial);
        if (at) load(at);
      })
      .catch(() => setSkills([]));
  }, [open]);

  function load(skill: Skill | null) {
    setEditing(skill?.name ?? null);
    setName(skill?.name ?? "");
    setBody(skill?.body ?? "");
    setAbout(skill?.about ?? "");
    setOnly(skill?.only ?? null);
    setError("");
    setAsk(null);
  }

  function leave(go: () => void) {
    if (unsaved) setAsk({ kind: "discard-edits", go });
    else go();
  }

  const close = () => leave(onClose);

  // The window holds the keyboard while open (App stays out), so Escape
  // runs the same unsaved check as a click outside.
  useEffect(() => {
    if (!open) return;
    function onKey(e: KeyboardEvent) {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      close();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  function startNew() {
    leave(() => {
      load(null);
      nameRef.current?.focus();
    });
  }

  async function save(overwrite: string | null = null) {
    const n = name.trim();
    if (!n || !body.trim()) return;
    setBusy(true);
    setError("");
    try {
      const res = await api.saveSkill(n, body, about, picked, editing, overwrite);
      if (res.kind === "exists") {
        setAsk({ kind: "overwrite-skill", name: res.name });
        return;
      }
      setSkills(await api.listSkills());
      setEditing(res.skill.name);
      setName(res.skill.name);
      setAbout(res.skill.about ?? "");
      setOnly(res.skill.only ?? null);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function remove() {
    if (!editing) return;
    setBusy(true);
    try {
      await api.removeSkill(editing);
      setSkills(await api.listSkills());
      load(null);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  function confirm() {
    setAsk(null);
    if (ask?.kind === "delete-skill") void remove();
    else if (ask?.kind === "discard-edits") ask.go();
    else if (ask) void save(ask.name);
  }

  return (
    <>
      <Modal
        open={open}
        title={t("skills.title")}
        onClose={close}
        className="skills-dialog"
      >
        <div className="skill-split">
          <div className="skill-side">
            <div className="field-head">
              <div className="pane-label">{t("skills.list")}</div>
              <button type="button" className="field-action skill-new" onClick={startNew}>
                <Plus size={13} />
                {t("skills.new")}
              </button>
            </div>
            <div className="skill-list">
              {!skills.length ? (
                <div className="skill-empty">{t("skills.empty")}</div>
              ) : (
                skills.map((s) => (
                  <button
                    key={s.name}
                    type="button"
                    className={"skill-row" + (editing === s.name ? " is-open" : "")}
                    onClick={() => leave(() => load(s))}
                  >
                    <span className="skill-name">/{s.name}</span>
                    <span className="skill-peek">{firstLine(s.body)}</span>
                  </button>
                ))
              )}
            </div>
          </div>
          <div className="skill-detail">
            <div className="pane-label">{editing ? t("common.edit") : t("skills.new")}</div>
            <Field label={t("field.name")} htmlFor="skill-name">
              <div className="skill-slug">
                <input
                  id="skill-name"
                  ref={nameRef}
                  className="textin"
                  autoComplete="off"
                  spellCheck={false}
                  placeholder={t("skills.namePh")}
                  value={name}
                  onChange={(e) => {
                    setName(e.target.value);
                  }}
                />
              </div>
            </Field>
            <Field label={t("skills.about")} htmlFor="skill-about">
              <input
                id="skill-about"
                className="textin"
                autoComplete="off"
                placeholder={t("skills.aboutPh")}
                value={about}
                onChange={(e) => {
                  setAbout(e.target.value);
                }}
              />
            </Field>
            <Field label={t("skills.body")} htmlFor="skill-body">
              <textarea
                id="skill-body"
                className="textin skill-body"
                placeholder={t("skills.bodyPh")}
                value={body}
                onChange={(e) => {
                  setBody(e.target.value);
                }}
              />
            </Field>
            <SwitchRow
              label={t("skills.everyBot")}
              checked={!only}
              onChange={(e) => {
                setOnly(e.target.checked ? null : { bots: [], groups: [] });
              }}
            />
            {only ? (
              <Field label={t("skills.only")} hint={t("skills.onlyHint")}>
                <BotField
                  field={{ id: "skill-only", label: t("skills.only"), many: true, groups: true }}
                  value={picks}
                  agents={agents}
                  groups={groups}
                  onChange={(next) => {
                    const list = readBots(next);
                    setOnly({
                      bots: list.filter((x) => !x.group).map((x) => x.id),
                      groups: list.filter((x) => x.group).map((x) => x.id),
                    });
                  }}
                />
                {picked && !picked.bots.length && !picked.groups.length ? (
                  <p className="apply-note is-error">{t("skills.nowhere")}</p>
                ) : null}
              </Field>
            ) : null}
            {error ? <p className="apply-note is-error">{error}</p> : null}
            <p className="apply-note">{t("skills.note")}</p>
            <div className={"actions" + (editing ? " spread" : "")}>
              {editing ? (
                <button
                  type="button"
                  className="danger"
                  disabled={busy}
                  onClick={() => setAsk({ kind: "delete-skill", name: editing })}
                >
                  {t("common.delete")}
                </button>
              ) : null}
              <button
                type="button"
                className="primary"
                disabled={busy || !dirty || !name.trim() || !body.trim()}
                onClick={() => void save()}
              >
                {t("common.save")}
              </button>
            </div>
          </div>
        </div>
      </Modal>
      <ConfirmDialog
        over
        open={open && !!ask}
        kind={ask?.kind ?? "discard-edits"}
        item={ask && "name" in ask ? ask.name : ""}
        onCancel={() => setAsk(null)}
        onConfirm={confirm}
      />
    </>
  );
}

function firstLine(body: string): string {
  const line = body
    .split("\n")
    .map((l) => l.trim().replace(/^#+\s*/, ""))
    .find(Boolean);
  return line ? line.slice(0, 60) : "";
}
