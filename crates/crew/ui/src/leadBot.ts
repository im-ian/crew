import type { NewLeadInput } from "./api";
import { randomFace, type AvatarShape } from "./avatar";
import { loadBotDefault } from "./botDefault";
import type { TFn } from "./i18n";
import { cliFromCmd, cliLabel } from "./options";
import type { AgentInfo, CliKind } from "./types";

/**
 * A lead bot still to be made, as the New bot form holds one: its face, its
 * AI, and its name. `name` is what the user typed; until they type, the name
 * follows the group's (`leadName`).
 */
export type LeadDraft = {
  name: string;
  /** The user typed in the name field: it no longer follows the group's name. */
  named: boolean;
  cli: CliKind;
  model: string;
  effort: string;
  /** Only for `custom`. */
  cmd: string;
  shape: AvatarShape | "";
  color: string;
};

/** A new lead on the user's default AI, with a face of its own. */
export function blankLead(): LeadDraft {
  const start = loadBotDefault();
  // As the New bot form: #3a3a3c is a swatch to pick, not a face to start from.
  const face = randomFace({ color: "#3a3a3c" });
  return {
    name: "",
    named: false,
    cli: start.cli,
    model: start.model,
    effort: start.effort,
    cmd: start.cmd,
    shape: face.shape,
    color: face.color,
  };
}

/** "<group> 대표": the lead's name while the user has not typed one. */
export function defaultLeadName(group: string, t: TFn): string {
  const name = group.trim();
  return name ? t("lead.defaultName", { group: name }) : "";
}

/** The name the lead gets: the typed one, or the one that follows the group. */
export function leadName(draft: LeadDraft, group: string, t: TFn): string {
  return draft.named ? draft.name : defaultLeadName(group, t);
}

/** What `create_group` and `set_group_lead` take for the new lead. */
export function newLeadInput(draft: LeadDraft, name: string, id?: string | null): NewLeadInput {
  return {
    id: id ?? null,
    name: name.trim(),
    cli: draft.cli,
    model: draft.model || null,
    effort: draft.effort || null,
    cmd: draft.cli === "custom" ? draft.cmd.trim() : null,
    shape: draft.shape || null,
    color: draft.color || null,
  };
}

/** A custom AI with no command cannot be made. */
export function leadReady(draft: LeadDraft, name: string): boolean {
  return !!name.trim() && (draft.cli !== "custom" || !!draft.cmd.trim());
}

/** "Claude · opus": which AI a bot runs, for a row that offers it as the lead. */
export function aiLine(agent: AgentInfo, t: TFn): string {
  const cli = cliFromCmd(agent.cmd, agent.headless);
  const ai = cli ? cliLabel(cli, t) : agent.cmd[0] ?? "";
  const model = agent.model?.trim();
  return model ? `${ai} · ${model}` : ai;
}
