import { useT } from "../LocaleContext";
import { TextCursorInput, Zap } from "../icons";
import { BottomSheet } from "./BottomSheet";

/**
 * A picked skill, drawn the way a bot's chip is: an icon where the face goes,
 * then its `/name`. In the box it also carries its text (`body`), which the
 * box reads back when the chip is pressed.
 */
export function SkillChip({ name, body, onClick }: { name: string; body?: string; onClick?: () => void }) {
  const inner = (
    <>
      <span className="mention-chip-avatar skill-face" aria-hidden>
        <Zap size={11} />
      </span>
      <span className="mention-chip-name">/{name}</span>
    </>
  );
  const chip = {
    className: "mention-chip skill-chip",
    contentEditable: false,
    "data-skill": name,
    "data-skill-body": body,
    title: `/${name}`,
  };
  if (!onClick) return <span {...chip}>{inner}</span>;
  return (
    <button
      type="button"
      {...chip}
      onClick={(e) => {
        e.preventDefault();
        e.stopPropagation();
        onClick();
      }}
    >
      {inner}
    </button>
  );
}

/** A skill's text, to read; with `onExpand`, to put into the box as words. */
export function SkillBody({
  name,
  body,
  onExpand,
  onClose,
}: {
  name: string;
  body: string;
  onExpand?: () => void;
  onClose: () => void;
}) {
  const t = useT();
  return (
    <BottomSheet open title={`/${name}`} className="skill-body-dialog" onClose={onClose}>
      <pre className="skill-body">{body}</pre>
      <div className="actions">
        <button type="button" className="ghost" onClick={onClose}>
          {t("common.close")}
        </button>
        {onExpand ? (
          <button type="button" className="primary" onClick={onExpand}>
            <TextCursorInput size={14} />
            {t("composer.pastedExpand")}
          </button>
        ) : null}
      </div>
    </BottomSheet>
  );
}
