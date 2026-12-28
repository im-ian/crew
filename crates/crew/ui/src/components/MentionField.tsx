import { useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { enterBreaksLine, enterHint, useEnterBreaksLine } from "../composerEnter";
import { createPortal } from "react-dom";
import { useBotLabel, useLabelGroups } from "../BotLabelContext";
import { piecesNodes, linkPieces, pasteLinks } from "../inputLinks";
import { groupCandidates, mentionRuns } from "../mentions";
import { useGoneNames, withGoneNames } from "../goneNames";
import type { AgentInfo, Group } from "../types";
import { GroupChip, MentionChip } from "./MentionChip";
import { useInputLinkTip } from "./InputLinkTip";
import { MentionMenu } from "./MentionMenu";
import {
  caretTextContext,
  insertChip,
  mentionAtCaret,
  mentionCandidates,
  renderChip,
  serializeEditor,
  typedHandle,
  type MentionQuery,
} from "./mentionEditor";
import { plainSkills } from "../skillLine";

/** Room the menu wants under a box before it opens above it instead. */
const MENU_ROOM = 260;
const MENU_MIN_W = 280;

/**
 * A typed answer that can @name a bot or #name a group, the way the composer
 * does. The text it hands back has each chip as `@id` or `#id`, which is what
 * the bot reads.
 */
export function MentionField({
  id,
  className,
  value,
  placeholder,
  disabled,
  agents,
  skip,
  onChange,
  onEnter,
}: {
  id?: string;
  className: string;
  value: string;
  placeholder?: string;
  disabled: boolean;
  agents: AgentInfo[];
  /** The bot the answer goes to. It is not offered. */
  skip?: string | null;
  onChange: (next: string) => void;
  onEnter: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const linkTip = useInputLinkTip(ref);
  const phoneEnter = useEnterBreaksLine();
  const menuRef = useRef<HTMLDivElement>(null);
  // What the box says now, so a value it sent up is not drawn over the caret.
  const shown = useRef<string | null>(null);
  const composing = useRef(false);
  const labelOf = useBotLabel();
  const groups = useLabelGroups();
  const gone = useGoneNames();
  const named = useMemo(() => withGoneNames(agents, gone), [agents, gone]);
  const [query, setQuery] = useState<MentionQuery | null>(null);
  const [active, setActive] = useState(0);
  const [spot, setSpot] = useState<CSSProperties | null>(null);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || shown.current === value) return;
    shown.current = value;
    // A chip comes from a React root of its own, which cannot render while
    // this commit is under way. A microtask still runs before the paint.
    queueMicrotask(() => {
      if (shown.current !== value) return;
      el.replaceChildren();
      for (const run of mentionRuns(value, named, groups)) {
        if (run.agent) {
          el.append(renderChip(<MentionChip agent={run.agent} label={labelOf(run.agent)} />));
          continue;
        }
        if (run.group) {
          el.append(renderChip(<GroupChip id={run.group.id} name={run.group.name} />));
          continue;
        }
        el.append(...piecesNodes(linkPieces(run.text)));
      }
    });
  }, [value, named, groups, labelOf]);

  const { bots, near, nests } =
    query?.sigil === "@" && !disabled
      ? mentionCandidates(agents, groups, query.query, skip)
      : { bots: [], near: 0, nests: [] };
  const groupHits = query?.sigil === "#" && !disabled ? groupCandidates(groups, query.query) : [];
  const count = bots.length + groupHits.length;
  const open = count > 0;

  useEffect(() => {
    setActive(0);
  }, [query?.start, query?.query, query?.sigil]);

  // The menu is fixed to the screen, so it follows the box when the thread
  // under it scrolls or the window changes size.
  useLayoutEffect(() => {
    if (!open) return;
    place();
    const follow = (e: Event) => {
      if (!menuRef.current?.contains(e.target as Node)) place();
    };
    window.addEventListener("scroll", follow, true);
    window.addEventListener("resize", follow);
    return () => {
      window.removeEventListener("scroll", follow, true);
      window.removeEventListener("resize", follow);
    };
  }, [open]);

  // The card clips what sticks out of it, so the menu sits on the page.
  function place() {
    const el = ref.current;
    if (!el) return;
    const box = el.getBoundingClientRect();
    const width = Math.max(box.width, MENU_MIN_W);
    const left = Math.max(8, Math.min(box.left, window.innerWidth - width - 8));
    const below = window.innerHeight - box.bottom >= MENU_ROOM;
    // Above, the menu hangs from the box's top by its own height.
    setSpot(
      below
        ? { left, width, top: box.bottom + 6 }
        : { left, width, top: box.top - 6, transform: "translateY(-100%)" },
    );
  }

  function send() {
    const el = ref.current;
    if (!el) return;
    // No skill is picked here; a chip dragged in is its `/name`.
    const text = plainSkills(serializeEditor(el));
    shown.current = text;
    onChange(text);
  }

  function scan() {
    const el = ref.current;
    if (composing.current || !el) return;
    const next = mentionAtCaret(el);
    setQuery(next);
    if (next) place();
  }

  function placeChip(chip: () => HTMLElement): boolean {
    if (!insertChip(ref.current, chip)) return false;
    setQuery(null);
    send();
    return true;
  }

  function pick(agent: AgentInfo) {
    placeChip(() => renderChip(<MentionChip agent={agent} label={labelOf(agent)} />));
  }

  function pickGroup(group: Group) {
    placeChip(() => renderChip(<GroupChip id={group.id} name={group.name} />));
  }

  return (
    <>
      <div
        ref={ref}
        id={id}
        className={className + " mention-field" + (value ? "" : " is-empty")}
        contentEditable={!disabled}
        suppressContentEditableWarning
        role="textbox"
        aria-multiline="true"
        enterKeyHint={enterHint(phoneEnter)}
        aria-disabled={disabled || undefined}
        data-placeholder={placeholder}
        onInput={() => {
          send();
          scan();
        }}
        onClick={scan}
        onKeyUp={(e) => {
          if (e.key !== "ArrowDown" && e.key !== "ArrowUp") scan();
        }}
        onBlur={() => setQuery(null)}
        onCompositionStart={() => {
          composing.current = true;
        }}
        onCompositionEnd={() => {
          composing.current = false;
          scan();
        }}
        onPaste={(e) => {
          e.preventDefault();
          if (pasteLinks(e.currentTarget, e.clipboardData)) return;
          document.execCommand("insertText", false, e.clipboardData?.getData("text/plain") ?? "");
        }}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if (open) {
            if (e.key === "ArrowDown" || e.key === "ArrowUp") {
              e.preventDefault();
              const step = e.key === "ArrowDown" ? 1 : -1;
              setActive((i) => (i + step + count) % count);
              return;
            }
            if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey)) {
              e.preventDefault();
              const group = groupHits[active - bots.length];
              if (bots[active]) pick(bots[active]);
              else if (group) pickGroup(group);
              else if (bots[0]) pick(bots[0]);
              else if (groupHits[0]) pickGroup(groupHits[0]);
              return;
            }
            if (e.key === "Escape") {
              e.preventDefault();
              e.stopPropagation();
              setQuery(null);
              return;
            }
          }
          // A phone's return breaks the line like the composer's: the editor
          // does it (after any syllable being composed), and the card's own
          // button goes on.
          if (e.key === "Enter" && enterBreaksLine() && !e.metaKey && !e.ctrlKey) return;
          if (e.key === "Enter" && e.shiftKey) {
            e.preventDefault();
            document.execCommand("insertLineBreak");
            send();
            return;
          }
          if (e.key === "Enter") {
            e.preventDefault();
            onEnter();
            return;
          }
          // `@name` or `#group` typed out and a space after it turns into the chip.
          if (e.key === " " && !composing.current) {
            const ctx = caretTextContext(ref.current);
            const before = ctx?.node.textContent?.slice(0, ctx.offset) ?? "";
            const hit = typedHandle(before, agents, groups);
            if (hit && "group" in hit) {
              e.preventDefault();
              pickGroup(hit.group);
            } else if (hit && hit.agent.id !== skip) {
              e.preventDefault();
              pick(hit.agent);
            }
          }
        }}
      />
      {open && spot
        ? createPortal(
            <div ref={menuRef} className="mention-float" style={spot}>
              <MentionMenu
                bots={bots}
                groups={groupHits}
                near={near}
                nests={nests}
                active={active}
                onPick={pick}
                onPickGroup={pickGroup}
                className="is-floating"
              />
            </div>,
            document.body,
          )
        : null}
      {linkTip}
    </>
  );
}

/** A label around a field gives it the focus, as it would a textarea. */
export function focusField(label: HTMLElement, target: EventTarget | null) {
  const field = label.querySelector<HTMLElement>(".mention-field");
  if (!field || field.getAttribute("contenteditable") !== "true") return;
  if (field.contains(target as Node)) return;
  field.focus();
  const sel = window.getSelection();
  if (!sel) return;
  const end = document.createRange();
  end.selectNodeContents(field);
  end.collapse(false);
  sel.removeAllRanges();
  sel.addRange(end);
}
