import { useState, type ReactNode } from "react";
import { errMsg } from "../api";
import { shortHome } from "../homeDir";
import { isWindows } from "../hostOs";
import {
  Check,
  ChevronDown,
  ChevronRight,
  EyeOff,
  FileCode,
  FileText,
  FileX,
  KeyRound,
  Lock,
  MessageSquare,
  Minus,
  Paperclip,
  ShieldCheck,
} from "../icons";
import { useLocale } from "../LocaleContext";
import type { MessageKey } from "../locales";
import { crewFile, maskable, places, unchecked, type CrewFile, type Place, type Secret } from "../scanPlaces";
import {
  cancelSearch,
  findSecrets,
  maskSecrets,
  openFound,
  pickSecrets,
  useSecretScan,
  type ScanState,
} from "../secretScan";
import type { AccountInfo, AgentInfo, Group, SecretInfo } from "../types";
import { ConfirmDialog } from "./ConfirmDialog";
import { SettingRow, SettingsGroup } from "./Field";
import { SiteIcon } from "./SiteIcon";

const AI: Record<string, string> = {
  claude: "Claude",
  codex: "Codex",
  grok: "Grok",
  gemini: "Gemini",
  copilot: "Copilot",
  opencode: "OpenCode",
  agy: "Antigravity",
};

/** Up to this many files each is its own row; more are folded by what they are. */
const FLAT = 5;

type Units = "scan.u.secrets" | "scan.u.places" | "scan.u.files" | "scan.u.chats" | "confirm.mask.secrets";

type Names = {
  agents: AgentInfo[];
  groups: Group[];
  accounts: AccountInfo[];
};

function useWords({ agents, groups, accounts }: Names) {
  const { locale, t } = useLocale();
  const num = (n: number) => n.toLocaleString(locale);
  /** A count with its noun, "1 place" and not "1 places". */
  const unit = (key: Units, n: number) => t(n === 1 ? `${key}.one` : key, { n: num(n) });
  const bot = (id: string) => agents.find((a) => a.id === id)?.name ?? id;
  const group = (id: string) => groups.find((g) => g.id === id)?.name ?? id;
  const account = (id: string) => accounts.find((a) => a.key === id);
  const secretName = (id: string, name: string) => {
    const site = account(id)?.domains[0];
    return site ? t("scan.password", { site }) : name;
  };
  const scope = (id: string) => {
    const [kind, owner] = id.split("/");
    if (kind === "bot") return t("vault.scope.bot", { name: bot(owner) });
    if (kind === "group") return t("vault.scope.group", { name: group(owner) });
    return t("vault.scope.all");
  };
  const owner = (f: CrewFile) => ("bot" in f ? bot(f.bot) : "group" in f ? group(f.group) : null);
  const file = (f: CrewFile): string => {
    if ("name" in f) return f.name;
    if (f.what === "team") return t("scan.team");
    const who = owner(f) ?? "";
    return t(`scan.file.${f.what}` as MessageKey, { who });
  };
  return { t, num, unit, bot, account, secretName, scope, owner, file };
}

type Words = ReturnType<typeof useWords>;

/**
 * Settings › 시크릿, under the list: finds where saved values are still written,
 * masks them in Crew's own chats and notes, and points at the rest.
 */
export function SecretScan({ secrets, ...names }: Names & { secrets: SecretInfo[] | null }) {
  const scan = useSecretScan();
  const words = useWords(names);
  const { t, num, unit } = words;
  const [asking, setAsking] = useState(false);

  const masks = maskable(scan.hits);
  const spots = places(scan.hits, scan.ai);
  const picked = masks.filter((s) => !scan.unpicked.includes(s.id));
  const sum = (list: { count: number }[]) => list.reduce((n, x) => n + x.count, 0);
  const short = secrets?.filter((s) => s.short).length ?? 0;
  const shortLine = short ? t("scan.short", { secrets: unit("scan.u.secrets", short) }) : "";

  // Files to be read: `files_seen` also has those left unopened on purpose.
  // Links are not among them, so this can fall short of the truth, never over.
  const meant = Math.max(0, scan.progress.seen - (scan.found?.left_out ?? 0));

  const running = scan.run === "finding" || scan.run === "masking";
  const found = scan.run === "found";
  const none = found && !scan.hits.length;

  let note = t("scan.start");
  if (secrets && !secrets.length) note = t("scan.needSecret");
  else if (scan.run === "masking") note = t("scan.masking");
  else if (found && !none) {
    note = [
      t("scan.found", {
        secrets: unit("scan.u.secrets", new Set(scan.hits.map((h) => h.id)).size),
        places: unit("scan.u.places", sum(scan.hits)),
      }),
      shortLine,
    ]
      .filter(Boolean)
      .join(" ");
  }
  const failed = scan.error ? errorText(scan.error, words) : "";

  return (
    <div className="scan">
      <SettingsGroup>
        <SettingRow
          label={t("scan.title")}
          note={failed || note}
          noteError={!!failed}
          after={running ? <Progress scan={scan} words={words} /> : null}
        >
          {scan.run === "masking" ? null : scan.run === "finding" ? (
            <button type="button" className="ghost settings-action" onClick={cancelSearch}>
              {t("common.cancel")}
            </button>
          ) : (
            <button type="button" className="ghost settings-action" disabled={!secrets?.length} onClick={findSecrets}>
              {t(scan.run === "idle" ? "scan.find" : "scan.again")}
            </button>
          )}
        </SettingRow>
      </SettingsGroup>

      {found && masks.length ? (
        <section className="scan-block">
          <div className="scan-block-head">
            <div>
              <h3>{t("scan.mask.title")}</h3>
              <p>{t("scan.mask.lede")}</p>
            </div>
            <button type="button" className="vault-new-btn" disabled={!picked.length} onClick={() => setAsking(true)}>
              <EyeOff size={14} />
              {t("scan.mask.button", { places: unit("scan.u.places", sum(picked)) })}
            </button>
          </div>
          <SecretRows key={scan.found?.ticket} masks={masks} picked={picked} words={words} />
        </section>
      ) : null}

      {scan.run === "done" && scan.outcome ? (
        <Done
          outcome={scan.outcome}
          left={masks.filter((s) => scan.unpicked.includes(s.id))}
          only={sum(spots)}
          words={words}
        />
      ) : null}

      {none ? (
        <div className="set-box scan-pad">
          <div className="scan-state">
            <span className={"scan-badge" + (scan.found?.skipped ? "" : " is-ok")}>
              {scan.found?.skipped ? <FileX size={16} /> : <Check size={16} />}
            </span>
            <div>
              <b>{t(scan.found?.skipped ? "scan.none.read" : "scan.none.title")}</b>
              <p>
                {scan.found?.skipped
                  ? t("scan.none.partly", {
                      total: num(meant),
                      done: num(Math.max(0, meant - scan.found.skipped)),
                    })
                  : t("scan.none.checked", { files: unit("scan.u.files", meant) })}
              </p>
              {shortLine ? <p>{shortLine}</p> : null}
              {unchecked(scan).map((cli) => (
                <p key={cli}>{t("scan.unchecked", { ai: AI[cli] ?? cli })}</p>
              ))}
            </div>
          </div>
        </div>
      ) : (found || scan.run === "done") && (spots.length || unchecked(scan).length) ? (
        <Places key={scan.found?.ticket} spots={spots} scan={scan} words={words} />
      ) : null}

      {(found || scan.run === "done") && scan.found?.skipped ? <Unread scan={scan} words={words} /> : null}

      {found && scan.found?.left_out ? <p className="scan-left">{t("scan.leftOut", { n: num(scan.found.left_out) })}</p> : null}

      <ConfirmDialog
        open={asking && found}
        kind="mask-secrets"
        masking={{
          secrets: unit("confirm.mask.secrets", picked.length),
          places: unit("scan.u.places", sum(picked)),
        }}
        onCancel={() => setAsking(false)}
        onConfirm={() => {
          setAsking(false);
          maskSecrets(picked.map((s) => s.id));
        }}
      />
    </div>
  );
}

function errorText({ phase, message }: NonNullable<ScanState["error"]>, { t }: Words): string {
  if (phase === "open") return t("scan.openError");
  if (message.includes("find them")) return t("scan.changed");
  if (message.includes("already running")) return t("scan.busy");
  return t(phase === "find" ? "scan.findError" : "scan.maskError", { error: errMsg(message) });
}

function Progress({ scan, words: { t, num, unit } }: { scan: ScanState; words: Words }) {
  const { done, total } = scan.progress;
  return (
    <div
      className="scan-prog"
      role="progressbar"
      aria-label={t("scan.title")}
      aria-valuemin={0}
      aria-valuemax={total ?? undefined}
      aria-valuenow={total === null ? undefined : done}
    >
      <span className="storage-bar">
        {total ? (
          <>
            <i style={{ flexGrow: done }} />
            <s style={{ flexGrow: Math.max(0, total - done) }} />
          </>
        ) : null}
      </span>
      <p>
        {total === null
          ? t("scan.progressSome", { files: unit("scan.u.files", done) })
          : t("scan.progress", { total: num(total), done: num(done) })}
      </p>
    </div>
  );
}

function Tick({ label, checked, some, onChange }: { label: string; checked: boolean; some?: boolean; onChange: () => void }) {
  return (
    <label className="scan-tick">
      <input
        type="checkbox"
        aria-label={label}
        checked={checked}
        ref={(el) => {
          if (el) el.indeterminate = !!some;
        }}
        onChange={onChange}
      />
      <span className={"acct-check" + (checked || some ? " is-on" : "")} aria-hidden="true">
        {some ? <Minus size={12} /> : checked ? <Check size={12} /> : null}
      </span>
    </label>
  );
}

function SecretRows({ masks, picked, words }: { masks: Secret[]; picked: Secret[]; words: Words }) {
  const { t, num, unit, account, secretName, scope, owner, file } = words;
  /** Rows the user opened or shut; a lone one starts open. */
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const all = picked.length === masks.length;
  const labels = masks.map((s) => secretName(s.id, s.name));

  return (
    <div className="vault-list">
      {masks.length > 1 ? (
        <div className="vault-row scan-all">
          <Tick
            label={t("scan.all")}
            checked={all}
            some={!all && picked.length > 0}
            onChange={() => pickSecrets(masks.map((s) => s.id), !all)}
          />
          <span>{t("scan.picked", { total: num(masks.length), n: num(picked.length) })}</span>
        </div>
      ) : null}
      {masks.map((s, i) => {
        const name = labels[i];
        const login = account(s.id);
        const on = picked.includes(s);
        const shown = open[s.id] ?? masks.length === 1;
        const where = new Map<string, number>();
        const who = new Set<string>();
        for (const f of s.files) {
          const what = crewFile(f.path);
          const label = file(what);
          where.set(label, (where.get(label) ?? 0) + f.count);
          who.add(owner(what) ?? label);
        }
        // Two bots may each keep their own secret under one name.
        const twice = labels.indexOf(name) !== labels.lastIndexOf(name);
        const holder = twice ? scope(s.id) : "";
        // Its own bot or group is already named by the scope.
        const others = [...who].filter((n) => !holder.endsWith(` · ${n}`));
        const sub = [holder, others.join(", ")].filter(Boolean).join(" · ");
        return (
          <div className="scan-item" key={s.id}>
            <div className="vault-row">
              <Tick label={t("scan.pick", { name })} checked={on} onChange={() => pickSecrets([s.id], !on)} />
              {login?.domains[0] ? (
                <SiteIcon site={login.domains[0]} />
              ) : (
                <span className="vault-tile is-key" aria-hidden="true">
                  <KeyRound size={15} />
                </span>
              )}
              <span className="vault-row-main">
                <b className={login?.domains[0] ? undefined : "mono"}>{login?.domains[0] ?? s.name}</b>
                <span title={sub}>{sub}</span>
              </span>
              <span className="scan-n">{unit("scan.u.places", s.count)}</span>
              <button
                type="button"
                className="scan-caret"
                aria-expanded={shown}
                aria-label={t("scan.where", { name })}
                onClick={() => setOpen((o) => ({ ...o, [s.id]: !shown }))}
              >
                {shown ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
              </button>
            </div>
            {shown ? (
              <div className="scan-sub">
                {[...where].map(([label, count]) => (
                  <div className="vault-row scan-hit" key={label}>
                    <span className="vault-row-main">
                      <b title={label}>{label}</b>
                    </span>
                    <span className="scan-n">{unit("scan.u.places", count)}</span>
                  </div>
                ))}
              </div>
            ) : null}
          </div>
        );
      })}
    </div>
  );
}

const GROUP_ICON: Record<string, typeof FileText> = {
  upload: Paperclip,
  skill: FileCode,
  login: Lock,
  file: FileText,
};

function Tile({ children }: { children: ReactNode }) {
  return (
    <span className="vault-tile is-key" aria-hidden="true">
      {children}
    </span>
  );
}

/** How much of a file name's end always shows: enough for its extension. */
const NAME_END = 10;

/**
 * A path cut in the middle, so files in one folder stay apart: the folders give
 * way first, then the middle of a long name. The whole path is in the tooltip.
 */
function MidPath({ path }: { path: string }) {
  const at = path.lastIndexOf("/");
  const name = path.slice(Math.max(0, at));
  const end = name.slice(-NAME_END);
  return (
    <span className="scan-path" title={path}>
      {at > 0 ? <span className="scan-path-dir">{path.slice(0, at)}</span> : null}
      <span>{name.slice(0, -end.length)}</span>
      <span className="scan-path-end">{end}</span>
    </span>
  );
}

function Places({ spots, scan, words }: { spots: Place[]; scan: ScanState; words: Words }) {
  const { t, unit, bot, secretName, file } = words;
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const names = new Map(scan.hits.map((h) => [h.id, h.name]));
  const keys = (ids: string[]) => ids.map((id) => secretName(id, names.get(id) ?? id)).join(", ");
  const team = spots.filter((p) => p.group === "team");
  const files = spots.filter((p) => p.group !== "team");
  const groupName = (p: Place) =>
    p.ai ? t("scan.ai", { ai: AI[p.group] ?? p.group }).trim() : t(`scan.group.${p.group}` as MessageKey);
  const icon = (p: Place) => {
    const Icon = p.ai ? MessageSquare : (GROUP_ICON[p.group] ?? FileText);
    return (
      <Tile>
        <Icon size={15} />
      </Tile>
    );
  };
  const title = (p: Place) => {
    if (p.ai) return p.bot ? `${groupName(p)} · ${bot(p.bot)}` : groupName(p);
    const what = crewFile(p.path);
    // A bare file name such as "b1.jsonl.bak" does not say whose it is.
    return what.what === "file" ? `${groupName(p)} · ${what.name}` : file(what);
  };

  const row = (p: Place, name: string, tile: ReactNode, flat: boolean) => {
    const reveal = t(isWindows() ? "scan.reveal.win" : "fileMenu.reveal");
    return (
      <div className={"vault-row scan-hit" + (flat ? " is-flat" : "")} key={p.file}>
        {tile}
        <span className="vault-row-main">
          <b title={name}>{name}</b>
          <span title={keys(p.ids)}>{keys(p.ids)}</span>
          <MidPath path={shortHome(p.path)} />
        </span>
        <span className="scan-n">{unit("scan.u.places", p.count)}</span>
        <button type="button" className="ghost sm scan-reveal" aria-label={`${name} ${reveal}`} onClick={() => openFound(p.file)}>
          {reveal}
        </button>
      </div>
    );
  };

  const groups = new Map<string, Place[]>();
  if (files.length > FLAT) for (const p of files) groups.set(p.group, [...(groups.get(p.group) ?? []), p]);

  return (
    <section className="scan-block">
      <div className="scan-block-head">
        <div>
          <h3>{t("scan.only.title")}</h3>
          <p>{t("scan.only.lede")}</p>
        </div>
      </div>
      <div className="vault-list">
        {unchecked(scan).map((cli) => (
          <div className="vault-row scan-hit is-flat" key={cli}>
            <Tile>
              <FileX size={15} />
            </Tile>
            <span className="vault-row-main is-wrap">
              <b>{t("scan.unchecked", { ai: AI[cli] ?? cli })}</b>
              <span>{t("scan.unchecked.note")}</span>
            </span>
          </div>
        ))}
        {team.map((p) => (
          <div className="vault-row scan-hit is-flat" key={p.file}>
            <Tile>
              <FileText size={15} />
            </Tile>
            <span className="vault-row-main is-wrap">
              <b>{`${t("scan.team")} · ${p.path.slice("team-memory/".length).replace(/\.md$/, "")}`}</b>
              <span>{keys(p.ids)}</span>
              <span>{t("scan.team.note")}</span>
            </span>
            <span className="scan-n">{unit("scan.u.places", p.count)}</span>
          </div>
        ))}
        {files.length <= FLAT
          ? files.map((p) => row(p, title(p), icon(p), true))
          : [...groups].map(([group, list]) => {
              const shown = !!open[group];
              const head = list[0];
              return (
                <div className="scan-item" key={group}>
                  <button
                    type="button"
                    className="vault-row"
                    aria-expanded={shown}
                    onClick={() => setOpen((o) => ({ ...o, [group]: !shown }))}
                  >
                    {icon(head)}
                    <span className="vault-row-main">
                      <b>{groupName(head)}</b>
                      <span>{unit("scan.u.files", list.length)}</span>
                    </span>
                    <span className="scan-n">{unit("scan.u.places", list.reduce((n, p) => n + p.count, 0))}</span>
                    {shown ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
                  </button>
                  {shown ? (
                    <div className="scan-sub">
                      {list.map((p) => row(p, p.ai && p.bot ? bot(p.bot) : file(crewFile(p.path)), null, false))}
                    </div>
                  ) : null}
                </div>
              );
            })}
      </div>
    </section>
  );
}

function Done({
  outcome,
  left,
  only,
  words: { t, unit },
}: {
  outcome: NonNullable<ScanState["outcome"]>;
  left: Secret[];
  only: number;
  words: Words;
}) {
  const rest = [
    left.length
      ? t(left.length === 1 ? "scan.done.left.one" : "scan.done.left", {
          secrets: unit("scan.u.secrets", left.length),
          places: unit(
            "scan.u.places",
            left.reduce((n, s) => n + s.count, 0),
          ),
        })
      : "",
    only ? t("scan.done.only", { places: unit("scan.u.places", only) }) : "",
  ]
    .filter(Boolean)
    .join(" ");
  return (
    <div className="set-box scan-pad" role="status">
      <div className="scan-state">
        <span className="scan-badge is-ok">
          <Check size={16} />
        </span>
        <div>
          <b>{t("scan.done.masked", { places: unit("scan.u.places", outcome.masked) })}</b>
          {rest ? <p>{rest}</p> : null}
          {outcome.missed?.length ? (
            <p>{t("scan.done.missed", { chats: unit("scan.u.chats", outcome.missed.length) })}</p>
          ) : null}
          {outcome.skipped ? <p>{t("scan.done.skipped", { files: unit("scan.u.files", outcome.skipped) })}</p> : null}
        </div>
      </div>
      <div className="scan-advice">
        <ShieldCheck size={18} />
        <div>
          <b>{t("scan.advice.title")}</b>
          <p>{t("scan.advice.body")}</p>
        </div>
      </div>
    </div>
  );
}

function Unread({ scan, words }: { scan: ScanState; words: Words }) {
  const { t, num, unit, bot, file } = words;
  const list = scan.found?.unread ?? [];
  const count = scan.found?.skipped ?? 0;
  // The daemon caps the list, not the count.
  const lede =
    list.length && list.length < count
      ? `${t("scan.unread.lede")} ${t("scan.unread.lede.some", { n: num(list.length) })}`
      : t("scan.unread.lede");
  const title = (path: string, owner?: string) => {
    const ai = scan.ai.find((a) => a.root?.split(", ").some((root) => path.startsWith(`${root}/`)));
    if (ai) return [owner && bot(owner), t("scan.ai", { ai: AI[ai.cli] ?? ai.cli })].filter(Boolean).join(" · ");
    const what = crewFile(path);
    return [owner && !("bot" in what) && bot(owner), file(what)].filter(Boolean).join(" · ");
  };
  return (
    <section className="scan-block">
      <div className="scan-block-head">
        <div>
          <h3>{t("scan.unread.title", { files: unit("scan.u.files", count) })}</h3>
          <p>{lede}</p>
        </div>
      </div>
      {list.length ? (
        <div className="vault-list">
          {list.map((f) => (
            <div className="vault-row scan-hit is-flat" key={f.file}>
              <Tile>
                <FileX size={15} />
              </Tile>
              <span className="vault-row-main is-wrap">
                <b>{title(f.path, f.bot)}</b>
                <span>{t(`scan.unread.${f.why}` as MessageKey)}</span>
              </span>
            </div>
          ))}
        </div>
      ) : null}
    </section>
  );
}
