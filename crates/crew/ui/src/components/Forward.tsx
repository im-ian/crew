import { createContext, useContext } from "react";
import { forwardSnippet, type Forward } from "../forward";
import { MessageSquareShare } from "../icons";
import { useT } from "../LocaleContext";
import type { AgentInfo } from "../types";
import { Avatar } from "./Avatar";

type Value = {
  /** The message the bot is still writing: it cannot be forwarded yet. */
  unfinished: string | null;
  forward: (id: string) => void;
};

/** One chat's messages can be forwarded while this is set. */
export const ForwardContext = createContext<Value | null>(null);

/**
 * In a balloon's buttons. Shown under a tapped balloon on a touch screen; the
 * right click menu presses it on a PC.
 */
export function ForwardButton({ id }: { id: string }) {
  const t = useT();
  const forwards = useContext(ForwardContext);
  if (!forwards || forwards.unfinished === id) return null;
  return (
    <button
      type="button"
      className="copy-btn forward-btn"
      title={t("forward.action")}
      aria-label={t("forward.action")}
      onClick={(e) => {
        e.stopPropagation();
        forwards.forward(id);
      }}
    >
      <MessageSquareShare size={13} />
    </button>
  );
}

/** Whose message it is and how it starts: the composer's chip and the picker's head. */
export function ForwardLabel({ forward, agents }: { forward: Forward; agents: readonly AgentInfo[] }) {
  const t = useT();
  const mine = forward.from === "user";
  const bot = mine ? undefined : agents.find((a) => a.id === forward.from);
  return (
    <span className="forward-label">
      <MessageSquareShare size={13} />
      {bot ? (
        <Avatar
          as="span"
          noTrack
          id={bot.id}
          name={bot.name || bot.id}
          src={bot.avatar}
          shape={bot.avatar_shape}
          color={bot.avatar_color}
        />
      ) : null}
      <b>{mine ? t("forward.mine") : t("forward.from", { name: bot?.name || forward.from })}</b>
      <span className="forward-snippet">{forwardSnippet(forward)}</span>
    </span>
  );
}
