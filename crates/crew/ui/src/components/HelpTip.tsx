import { useId, type ReactNode } from "react";
import { CircleHelp } from "../icons";
import { usePopover } from "../usePopover";

type Props = {
  /** The button's name for a screen reader, and its tooltip. */
  label: string;
  /** What the popover says: whole sentences. */
  children: ReactNode;
  /** Closes it when the dialog around it closes. */
  active?: boolean;
};

/**
 * A ? beside a section's name. A click or tap opens a few sentences on it
 * under the button; another click, a click or tap elsewhere, or Escape
 * closes them (the popover the face picker and the model picker use).
 */
export function HelpTip({ label, children, active = true }: Props) {
  const { open, setOpen, rootRef } = usePopover(active);
  const id = useId();
  return (
    <div className={"help-tip" + (open ? " open" : "")} ref={rootRef}>
      <button
        type="button"
        className="help-tip-hit"
        aria-label={label}
        title={label}
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        onClick={(e) => {
          e.stopPropagation();
          setOpen((v) => !v);
        }}
      >
        <CircleHelp size={15} />
      </button>
      {open ? (
        <div className="help-tip-card" id={id} role="note">
          {children}
        </div>
      ) : null}
    </div>
  );
}
