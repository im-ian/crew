import { AiLogo } from "../aiLogo";
import { ArrowRight } from "../icons";
import type { StatusTone, StatusView } from "../statusView";
import type { Covered } from "../types";

/**
 * A bot's status as the chat header draws it, shared with the lists that show
 * one (the lead's group pane). Another AI answering is the two logos with an
 * arrow; a state in `dots` is its colored dot alone. Either way the sentence
 * stays for the pointer and for screen readers. Anything else is the words.
 */
export function StatusMark({
  status,
  covered,
  dots,
  small = false,
}: {
  status: StatusView;
  /** Who stands in, when the status is `covered`. */
  covered: Covered | null;
  dots: ReadonlySet<StatusTone>;
  /** The list's smaller logos. */
  small?: boolean;
}) {
  if (status.tone === "covered" && covered) {
    return (
      <span className="head-status is-covered" role="img" title={status.text} aria-label={status.text}>
        <span className="cover-route" aria-hidden>
          <AiLogo cli={covered.from} size={small ? 12 : undefined} />
          <ArrowRight className="cover-arrow" size={small ? 10 : 12} strokeWidth={2.4} />
          <AiLogo cli={covered.to} size={small ? 12 : undefined} />
        </span>
      </span>
    );
  }
  if (dots.has(status.tone)) {
    return (
      <span
        className={"head-status is-" + status.tone + " is-dot"}
        role="img"
        title={status.text}
        aria-label={status.text}
      />
    );
  }
  return (
    <span className={"head-status is-" + status.tone} title={status.text}>
      <span className="head-status-text">{status.text}</span>
    </span>
  );
}
