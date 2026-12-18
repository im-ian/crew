import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api } from "../api";
import { ChevronDown } from "../icons";
import { useT } from "../LocaleContext";
import { clippingAncestor, clipContentTop, modelCardMaxPx } from "../modelPick";
import { CLIS, cliLabel, effortOptions, effortsFor, modelRows } from "../options";
import type { CliKind, ModelList } from "../types";
import { useMobile } from "../mobile";
import { usePopover } from "../usePopover";
import { BottomSheet } from "./BottomSheet";
import { Field } from "./Field";
import { Seg } from "./Seg";

type Props = {
  cli: CliKind;
  model: string;
  effort: string;
  active: boolean;
  /** New bots only: step off a default CLI that is not installed. */
  pickInstalled?: boolean;
  /** A template names the AI it wants, which another PC may have. */
  allowMissing?: boolean;
  /** No typed command: a template cannot make one again. */
  noCustom?: boolean;
  onCli: (cli: CliKind) => void;
  onModel: (model: string) => void;
  onEffort: (effort: string) => void;
  /** Set when the CLI is "custom". The message is appended as the last argument. */
  command?: string;
  /** A blank command, shown under the command field. Opens that field. */
  commandError?: string;
  onCommand?: (command: string) => void;
  /** Enter or leaving the field. An empty command is the caller's to ignore. */
  onCommandCommit?: (command: string) => void;
};

// One line for the CLI, model, and think level; it opens in place to change them.
export function ModelPicker({
  cli,
  model,
  effort,
  active,
  pickInstalled = false,
  allowMissing = false,
  noCustom = false,
  onCli,
  onModel,
  onEffort,
  command = "",
  commandError,
  onCommand,
  onCommandCommit,
}: Props) {
  const t = useT();
  const { open: popOpen, setOpen: setPopOpen, rootRef } = usePopover(active);
  // A phone opens the picker as a sheet from the bottom: its card is two
  // columns and a row of think levels, which a narrow dialog cuts off.
  const mobile = useMobile();
  const [sheet, setSheet] = useState(false);
  const open = mobile ? sheet : popOpen;
  const setOpen = mobile ? setSheet : setPopOpen;
  useEffect(() => {
    if (!active) setSheet(false);
  }, [active]);
  // A click on another CLI blurs the command field first. That blur must not
  // save the command and swallow the click.
  const skipCommit = useRef(false);
  const commandRef = useRef<HTMLInputElement>(null);
  const [lists, setLists] = useState<Partial<Record<CliKind, ModelList>>>({});

  // The command lives inside the card, so a missing one opens the card onto it.
  useEffect(() => {
    if (!commandError || cli !== "custom") return;
    setOpen(true);
    const timer = window.setTimeout(() => commandRef.current?.focus(), 0);
    return () => window.clearTimeout(timer);
  }, [commandError, cli, setOpen]);

  useEffect(() => {
    if (!active) return;
    let cancelled = false;
    for (const { value } of CLIS) {
      api
        .listModels(value)
        .then((list) => {
          if (!cancelled) setLists((prev) => ({ ...prev, [value]: list }));
        })
        // A CLI that cannot list still runs; it only offers its default.
        .catch(() => {});
    }
    return () => {
      cancelled = true;
    };
  }, [active]);

  // A saved bot keeps its CLI even when it is missing: moving it is the user's call.
  useEffect(() => {
    if (!pickInstalled || lists[cli]?.installed !== false) return;
    const next = CLIS.find((c) => c.value !== "custom" && lists[c.value]?.installed);
    if (next) onCli(next.value);
  }, [lists, cli, pickInstalled]);

  // The card hangs above the field. Keep its top inside the scroller that
  // would otherwise clip the first rows out of reach.
  useLayoutEffect(() => {
    if (!open || mobile) return;
    const root = rootRef.current;
    if (!root) return;
    const clip = clippingAncestor(root);
    const fit = () => {
      const anchorTop = root.getBoundingClientRect().top;
      const clipTop = clip ? clipContentTop(clip) : 8;
      root.style.setProperty("--model-card-max", `${modelCardMaxPx(anchorTop, clipTop)}px`);
    };
    fit();
    clip?.addEventListener("scroll", fit, { passive: true });
    window.addEventListener("resize", fit);
    return () => {
      clip?.removeEventListener("scroll", fit);
      window.removeEventListener("resize", fit);
      root.style.removeProperty("--model-card-max");
    };
  }, [open, mobile, rootRef]);

  const list = lists[cli];
  const spec = CLIS.find((c) => c.value === cli);
  const showsEffort = spec?.effort ?? false;
  const efforts = effortOptions(effortsFor(cli, list, model), effort, t);
  const name = cliLabel(cli, t);
  const modelLabel =
    cli === "custom"
      ? command.trim() || t("command.placeholder")
      : model ||
        (list?.default
          ? t("model.defaultNamed", { name: list.default })
          : t("model.default"));
  const effortLabel = efforts.find((o) => o.value === effort)?.label ?? effort;

  const cardBody = (
    <>
      <div className="model-pick-cols">
        <div className="model-pick-col">
          {CLIS.filter((c) => !noCustom || c.value !== "custom").map((c) => {
            const missing = lists[c.value]?.installed === false;
            return (
              <button
                key={c.value}
                type="button"
                className={"model-pick-row" + (c.value === cli ? " on" : "")}
                aria-pressed={c.value === cli}
                disabled={missing && !allowMissing}
                onMouseDown={() => {
                  skipCommit.current = true;
                }}
                onClick={() => {
                  skipCommit.current = false;
                  if (c.value !== cli) onCli(c.value);
                }}
              >
                <span className="model-pick-label">{cliLabel(c.value, t)}</span>
                {missing ? (
                  <span className="model-pick-hint">{t("model.notInstalled")}</span>
                ) : null}
              </button>
            );
          })}
        </div>
        <div className="model-pick-col">
          {cli === "custom" ? (
            <>
              <input
                ref={commandRef}
                className="textin"
                value={command}
                placeholder={t("command.placeholder")}
                autoComplete="off"
                spellCheck={false}
                aria-label={t("cli.custom")}
                aria-invalid={commandError ? true : undefined}
                onChange={(e) => onCommand?.(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key !== "Enter") return;
                  e.preventDefault();
                  onCommandCommit?.(command);
                }}
                onBlur={() => {
                  if (skipCommit.current) {
                    skipCommit.current = false;
                    return;
                  }
                  onCommandCommit?.(command);
                }}
              />
              <p className="model-pick-note">{t("command.hint")}</p>
            </>
          ) : (
            modelRows(list, model, t).map((row) => (
              <button
                key={row.value || "default"}
                type="button"
                className={"model-pick-row" + (row.value === model ? " on" : "")}
                aria-pressed={row.value === model}
                onClick={() => onModel(row.value)}
              >
                <span className="model-pick-label">{row.label}</span>
                {row.hint ? <span className="model-pick-hint">{row.hint}</span> : null}
              </button>
            ))
          )}
        </div>
      </div>
      {showsEffort ? (
        <Field label={t("field.effort")}>
          <Seg value={effort} options={efforts} onChange={onEffort} sheet={false} />
        </Field>
      ) : null}
    </>
  );

  return (
    <div className={"model-pick" + (open && !mobile ? " open" : "")} ref={rootRef}>
      <button
        type="button"
        className="textin model-pick-hit"
        aria-expanded={open}
        aria-haspopup="dialog"
        onClick={(e) => {
          e.stopPropagation();
          setOpen((v) => !v);
        }}
      >
        <span className="model-pick-name">
          {name} · {modelLabel}
        </span>
        {showsEffort ? (
          <span className="model-pick-meta">
            {t("field.effort")} {effortLabel}
          </span>
        ) : (
          <span className="model-pick-meta" />
        )}
        <ChevronDown size={14} />
      </button>
      {open && !mobile ? (
        <div className="model-pick-card" role="dialog" aria-label={t("field.ai")}>
          {cardBody}
        </div>
      ) : null}
      {mobile ? (
        <BottomSheet open={sheet} title={t("field.ai")} onClose={() => setSheet(false)} className="model-sheet">
          <div className="model-pick-card in-sheet">{cardBody}</div>
        </BottomSheet>
      ) : null}
    </div>
  );
}
