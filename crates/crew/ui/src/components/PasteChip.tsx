import { fileAttrs } from "../fileMenu";
import { useFileOpen } from "../fileRef";
import { useT } from "../LocaleContext";
import { lineCount, pasteLead } from "../longPaste";
import { FileText, TextCursorInput, X } from "../icons";

/**
 * A long paste waiting to be sent, on one line: its first words, how long it
 * is, and the way back to words in the box. Pressing it shows the text beside the chat.
 */
export function PasteChip({
  text,
  path,
  onExpand,
  onRemove,
}: {
  text: string;
  /** Empty while it is being saved. */
  path: string;
  onExpand: () => void;
  onRemove: () => void;
}) {
  const t = useT();
  const files = useFileOpen();
  const lead = pasteLead(text) || t("composer.pasted");
  const lines = lineCount(text);
  const size =
    lines > 1
      ? t("composer.pastedLines", { n: lines.toLocaleString() })
      : t("composer.pastedChars", { n: text.trim().length.toLocaleString() });
  const short =
    lines > 1
      ? t("composer.pastedLinesShort", { n: lines.toLocaleString() })
      : t("composer.pastedCharsShort", { n: text.trim().length.toLocaleString() });
  return (
    <div className="attach-chip is-paste" data-chip aria-busy={!path} {...(path ? fileAttrs({ path }) : null)}>
      <button
        type="button"
        className="attach-paste-open"
        title={`${lead} · ${size}`}
        aria-label={`${t("composer.pastedOpen")} ${lead}, ${size}`}
        disabled={!path || !files}
        onClick={() => files?.open({ path })}
      >
        <span className="attach-file">
          <FileText size={14} />
        </span>
        <span className="attach-name">{lead}</span>
        <span className="attach-paste-size">{short}</span>
      </button>
      <button
        type="button"
        className="attach-remove"
        title={t("composer.pastedExpand")}
        aria-label={t("composer.pastedExpand")}
        onClick={onExpand}
      >
        <TextCursorInput size={13} />
      </button>
      <button
        type="button"
        className="attach-remove"
        title={t("composer.detach")}
        aria-label={t("composer.detachNamed", { name: lead })}
        onClick={onRemove}
      >
        <X size={12} />
      </button>
    </div>
  );
}
