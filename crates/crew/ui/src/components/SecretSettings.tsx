import { useCallback, useEffect, useMemo, useState, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { api, errMsg } from "../api";
import { listStamp } from "../clock";
import { handleBackdropPointerDown } from "../dialogLayer";
import {
  ArrowUpRight,
  ChevronDown,
  ChevronRight,
  Eye,
  EyeOff,
  KeyRound,
  Plus,
  Search,
  X,
} from "../icons";
import { useLocale, useT } from "../LocaleContext";
import type { MessageKey } from "../locales";
import { cleanDomains, scopeKey, SECRET_NAME, splitVault, vaultMatch } from "../secrets";
import type { AccountInfo, AccountPick, AgentInfo, Group, SecretActivity, SecretInfo, SecretScope } from "../types";
import { Seg } from "./Seg";
import { Select } from "./Select";

type Tab = "all" | "accounts" | "others";
type Detail =
  | { kind: "account"; item: AccountInfo | null; mode: "view" | "edit" }
  | { kind: "other"; item: SecretInfo | null; mode: "view" | "edit" };

const ACTIVITY: Record<SecretActivity["kind"], MessageKey> = {
  used: "vault.used",
  saved: "vault.savedAt",
  updated: "vault.updatedAt",
};

/** The site's first letter on a tile: Crew does not fetch favicons. */
function SiteTile({ site, big }: { site: string; big?: boolean }) {
  let hue = 0;
  for (const ch of site) hue = (hue * 31 + ch.charCodeAt(0)) % 360;
  return (
    <span
      className={"vault-tile" + (big ? " is-big" : "")}
      style={{ background: site ? `hsl(${hue} 45% 40%)` : undefined }}
      aria-hidden="true"
    >
      {(site[0] ?? "?").toUpperCase()}
    </span>
  );
}

function KeyTile({ big }: { big?: boolean }) {
  return (
    <span className={"vault-tile is-key" + (big ? " is-big" : "")} aria-hidden="true">
      <KeyRound size={big ? 18 : 15} />
    </span>
  );
}

/**
 * Settings › 시크릿: one list of accounts and other secrets, tabs and a search
 * over it, and a small dialog per item. Values never come here; an account's
 * id does, and is shown.
 */
export function SecretSettings({ agents, groups }: { agents: AgentInfo[]; groups: Group[] }) {
  const t = useT();
  const { locale } = useLocale();
  const [list, setList] = useState<{ secrets: SecretInfo[]; accounts: AccountInfo[]; picks?: AccountPick[] } | null>(null);
  const [error, setError] = useState("");
  const [tab, setTab] = useState<Tab>("all");
  const [q, setQ] = useState("");
  const [menu, setMenu] = useState(false);
  const [detail, setDetail] = useState<Detail | null>(null);

  const load = useCallback(() => {
    api
      .secretList()
      .then((next) => {
        setList(next);
        setError("");
      })
      .catch((err) => setError(t("vault.loadError", { error: errMsg(err) })));
  }, [t]);
  useEffect(load, [load]);

  const { accounts, others } = useMemo(
    () => splitVault(list?.secrets ?? [], list?.accounts ?? []),
    [list],
  );
  const used = (a?: SecretActivity | null) =>
    a ? t(ACTIVITY[a.kind], { when: listStamp(a.at, locale) }) : t("vault.neverUsed");

  const shownAccounts =
    tab === "others" ? [] : accounts.filter((a) => vaultMatch(q, [...a.domains, a.user, a.user_name, a.pass_name, a.about]));
  const shownOthers =
    tab === "accounts" ? [] : others.filter((s) => vaultMatch(q, [s.name, s.about, ...s.domains]));
  const total = accounts.length + others.length;
  const shown = shownAccounts.length + shownOthers.length;

  const picked = (tab === "others" ? [] : (list?.picks ?? [])).flatMap((pick) => {
    const account = accounts.find((a) => a.key === pick.account);
    if (!account) return [];
    const bot = agents.find((a) => a.id === pick.agent)?.name ?? pick.agent;
    return vaultMatch(q, [bot, pick.site, account.user, account.pass_name]) ? [{ pick, account, bot }] : [];
  });

  function forgetPick(pick: AccountPick) {
    api
      .accountPickForget(pick.agent, pick.site)
      .then(load)
      .catch((err) => setError(t("vault.error", { error: errMsg(err) })));
  }

  function open(next: Detail) {
    setMenu(false);
    setDetail(next);
  }

  return (
    <div className="vault">
      <div className="vault-top">
        <div className="vault-tabs" role="tablist">
          {(
            [
              ["all", t("vault.all"), total],
              ["accounts", t("vault.accounts"), accounts.length],
              ["others", t("vault.others"), others.length],
            ] as const
          ).map(([id, label, n]) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={tab === id}
              className={tab === id ? "on" : ""}
              onClick={() => setTab(id)}
            >
              {label} <span>{n}</span>
            </button>
          ))}
        </div>
        <div className="vault-actions">
          <label className="vault-search">
            <Search size={14} />
            <input
              type="search"
              value={q}
              placeholder={t("vault.search")}
              aria-label={t("vault.search")}
              onChange={(e) => setQ(e.target.value)}
            />
          </label>
          <div className="vault-new">
            <button
              type="button"
              className="vault-new-btn"
              aria-haspopup="menu"
              aria-expanded={menu}
              onClick={() => setMenu((m) => !m)}
            >
              {t("vault.new")}
              <ChevronDown size={14} />
            </button>
            {menu ? (
              <div className="vault-menu" role="menu">
                <button type="button" role="menuitem" onClick={() => open({ kind: "account", item: null, mode: "edit" })}>
                  {t("vault.accounts")}
                </button>
                <button type="button" role="menuitem" onClick={() => open({ kind: "other", item: null, mode: "edit" })}>
                  {t("vault.others")}
                </button>
              </div>
            ) : null}
          </div>
        </div>
      </div>
      {error ? <p className="vault-error" role="alert">{error}</p> : null}
      {list && total === 0 ? (
        <div className="vault-empty">
          <b>{t("vault.empty.title")}</b>
          <p>{t("vault.empty.body")}</p>
          <div className="vault-empty-acts">
            <button type="button" className="ghost sm" onClick={() => open({ kind: "account", item: null, mode: "edit" })}>
              <Plus size={14} />
              {t("vault.addAccount")}
            </button>
            <button type="button" className="ghost sm" onClick={() => open({ kind: "other", item: null, mode: "edit" })}>
              <Plus size={14} />
              {t("vault.addOther")}
            </button>
          </div>
        </div>
      ) : list && shown === 0 ? (
        <div className="vault-none">
          <b>{q.trim() ? t("vault.none", { q: q.trim() }) : t("vault.noneTab")}</b>
          {q.trim() ? (
            <button type="button" className="ghost sm" onClick={() => setQ("")}>
              {t("vault.clear")}
            </button>
          ) : null}
        </div>
      ) : list ? (
        <div className="vault-list">
          {shownAccounts.map((a) => (
            <button key={a.key} type="button" className="vault-row" onClick={() => open({ kind: "account", item: a, mode: "view" })}>
              <SiteTile site={a.domains[0] ?? ""} />
              <span className="vault-row-main">
                <b>{a.domains[0] ?? a.pass_name}</b>
                <span>{a.user}</span>
              </span>
              <ChevronRight size={16} />
            </button>
          ))}
          {shownOthers.map((s) => (
            <button
              key={`${scopeKey(s.scope)}/${s.name}`}
              type="button"
              className="vault-row"
              onClick={() => open({ kind: "other", item: s, mode: "view" })}
            >
              <KeyTile />
              <span className="vault-row-main">
                <b className="mono">{s.name}</b>
                <span>{used(s.last_activity)}</span>
              </span>
              <ChevronRight size={16} />
            </button>
          ))}
        </div>
      ) : null}
      {picked.length ? (
        <section className="vault-picks">
          <h3>{t("vault.picks.title")}</h3>
          <p>{t("vault.picks.hint")}</p>
          <div className="vault-list">
            {picked.map(({ pick, account, bot }) => (
              <div key={`${pick.agent}/${pick.site}`} className="vault-row vault-pick">
                <SiteTile site={pick.site} />
                <span className="vault-row-main">
                  <b>
                    {bot} · {pick.site}
                  </b>
                  <span>
                    {account.user} · {account.pass_name}
                  </span>
                </span>
                <button
                  type="button"
                  className="ghost sm"
                  aria-label={t("vault.picks.remove", { bot, site: pick.site })}
                  onClick={() => forgetPick(pick)}
                >
                  {t("vault.remove")}
                </button>
              </div>
            ))}
          </div>
        </section>
      ) : null}
      {detail
        ? createPortal(
            <SecretDetail
              detail={detail}
              agents={agents}
              groups={groups}
              used={used}
              onClose={() => setDetail(null)}
              onChanged={load}
            />,
            document.body,
          )
        : null}
    </div>
  );
}

function SecretDetail({
  detail,
  agents,
  groups,
  used,
  onClose,
  onChanged,
}: {
  detail: Detail;
  agents: AgentInfo[];
  groups: Group[];
  used: (a?: SecretActivity | null) => string;
  onClose: () => void;
  onChanged: () => void;
}) {
  const t = useT();
  const account = detail.kind === "account" ? detail.item : null;
  const other = detail.kind === "other" ? detail.item : null;
  const fresh = !detail.item;
  const start: { scope: SecretScope; keychain: boolean; domains: string[] } = detail.item
    ? { scope: detail.item.scope, keychain: detail.item.keychain, domains: detail.item.domains }
    : { scope: { kind: "all" }, keychain: false, domains: [] };

  const [mode, setMode] = useState(detail.mode);
  const [site, setSite] = useState(start.domains.join(", "));
  const [user, setUser] = useState(account?.user ?? "");
  const [name, setName] = useState(other?.name ?? "");
  const [value, setValue] = useState("");
  const [show, setShow] = useState(false);
  const [scope, setScope] = useState<SecretScope>(start.scope);
  const [keychain, setKeychain] = useState(start.keychain);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [asking, setAsking] = useState(false);
  const [updated, setUpdated] = useState(false);

  useEffect(() => {
    if (!updated) return;
    const done = window.setTimeout(() => setUpdated(false), 1600);
    return () => window.clearTimeout(done);
  }, [updated]);

  const scopeLabel = (s: SecretScope) =>
    s.kind === "all"
      ? t("vault.scope.all")
      : s.kind === "group"
        ? t("vault.scope.group", { name: groups.find((g) => g.id === s.id)?.name ?? s.id })
        : t("vault.scope.bot", { name: agents.find((a) => a.id === s.id)?.name ?? s.id });
  const storageLabel = (kc: boolean) => (kc ? t("vault.storage.keychain") : t("vault.storage.crew"));
  const siteNow = cleanDomains(site)[0] ?? "";

  function cancel() {
    if (fresh) return onClose();
    setMode("view");
    setError("");
    setValue("");
    setSite(start.domains.join(", "));
    setUser(account?.user ?? "");
    setScope(start.scope);
    setKeychain(start.keychain);
  }

  async function save() {
    setError("");
    const domains = cleanDomains(site);
    const key = scopeKey(scope);
    try {
      if (detail.kind === "account") {
        if (!domains.length) return setError(t("vault.needSite"));
        if (fresh && !value) return;
        setBusy(true);
        await api.accountPut({
          old: account?.key ?? null,
          domains,
          about: account?.about ?? null,
          scope: key,
          keychain,
          // The daemon names a new account after its site and keeps an old one's names.
          user: user.trim(),
          pass: value || null,
        });
      } else {
        const n = name.trim();
        if (!SECRET_NAME.test(n)) return setError(t("vault.badName"));
        if (fresh && !value) return;
        const moved = !!other && scopeKey(other.scope) !== key;
        setBusy(true);
        // A move takes the value along; nothing to type again.
        await api.secretPut({
          name: n,
          scope: key,
          oldScope: moved && other ? scopeKey(other.scope) : null,
          about: other?.about ?? null,
          keychain,
          domains,
          value: value || null,
        });
      }
      onChanged();
      if (fresh) return onClose();
      setMode("view");
      setValue("");
      setUpdated(true);
    } catch (err) {
      setError(t("vault.error", { error: errMsg(err) }));
    } finally {
      setBusy(false);
    }
  }

  async function remove() {
    setBusy(true);
    try {
      if (account) await api.accountForget(account.key);
      else if (other) await api.secretForget(other.name, scopeKey(other.scope));
      onChanged();
      onClose();
    } catch (err) {
      setError(t("vault.error", { error: errMsg(err) }));
      setBusy(false);
    }
  }

  function onKey(e: KeyboardEvent) {
    if (e.key !== "Escape") return;
    e.stopPropagation();
    if (asking) setAsking(false);
    else if (mode === "edit" && !fresh) cancel();
    else onClose();
  }

  const secretField = (label: string) => (
    <span className="secret-input">
      <input
        className={"textin" + (detail.kind === "other" ? " mono" : "")}
        type={show ? "text" : "password"}
        value={value}
        autoComplete="new-password"
        spellCheck={false}
        placeholder={fresh ? label : t("vault.overwrite")}
        aria-label={label}
        onChange={(e) => setValue(e.target.value)}
      />
      <button
        type="button"
        className="secret-eye"
        aria-label={show ? t("secret.hide") : t("secret.show")}
        onClick={() => setShow((s) => !s)}
      >
        {show ? <EyeOff /> : <Eye />}
      </button>
    </span>
  );
  const scopePicker = (
    <ScopePicker scope={scope} onChange={setScope} agents={agents} groups={groups} />
  );
  const storagePicker = (
    <label className="vm-switch">
      <span>{t("secret.keychain")}</span>
      <input
        type="checkbox"
        role="switch"
        className="switch"
        checked={keychain}
        aria-label={t("secret.keychain")}
        onChange={(e) => setKeychain(e.target.checked)}
      />
    </label>
  );
  const hidden = <span className="vm-dots">••••••••••</span>;
  const edit = mode === "edit";

  const rows =
    detail.kind === "account"
      ? [
          {
            k: t("vault.site"),
            view: (
              <>
                <span>{account?.domains.join(", ")}</span>
                {siteNow ? (
                  <a className="vm-out" href={`https://${siteNow}`} target="_blank" rel="noreferrer" aria-label={siteNow}>
                    <ArrowUpRight size={15} />
                  </a>
                ) : null}
              </>
            ),
            edit: (
              <input className="textin" value={site} placeholder="github.com" aria-label={t("vault.site")} onChange={(e) => setSite(e.target.value)} />
            ),
          },
          {
            k: t("vault.user"),
            view: <span>{account?.user}</span>,
            edit: <input className="textin" value={user} autoComplete="off" aria-label={t("vault.user")} onChange={(e) => setUser(e.target.value)} />,
          },
          { k: t("vault.pass"), view: hidden, edit: secretField(t("vault.pass")) },
          { k: t("vault.scope"), view: <span>{scopeLabel(start.scope)}</span>, edit: scopePicker },
          { k: t("vault.storage"), view: <span>{storageLabel(start.keychain)}</span>, edit: storagePicker },
        ]
      : [
          {
            k: t("vault.name"),
            view: <code className="vm-name">{other?.name}</code>,
            edit: fresh ? (
              <input className="textin mono" value={name} placeholder="OPENAI_API_KEY" aria-label={t("vault.name")} onChange={(e) => setName(e.target.value.toUpperCase())} />
            ) : (
              <code className="vm-name">{other?.name}</code>
            ),
          },
          { k: t("vault.value"), view: hidden, edit: secretField(t("vault.value")) },
          {
            k: t("vault.domains"),
            view: <span>{other?.domains.join(", ")}</span>,
            edit: <input className="textin" value={site} placeholder="api.openai.com" aria-label={t("vault.domains")} onChange={(e) => setSite(e.target.value)} />,
          },
          { k: t("vault.scope"), view: <span>{scopeLabel(start.scope)}</span>, edit: scopePicker },
          { k: t("vault.storage"), view: <span>{storageLabel(start.keychain)}</span>, edit: storagePicker },
        ];

  const title = fresh
    ? detail.kind === "account"
      ? t("vault.newAccount")
      : t("vault.newOther")
    : account
      ? (account.domains[0] ?? account.pass_name)
      : (other?.name ?? "");
  const canSave =
    !busy &&
    (detail.kind === "account"
      ? !!siteNow && !!user.trim() && (!fresh || !!value)
      : !!name.trim() && (!fresh || !!value));

  return (
    <div className="modal open vm-modal" onPointerDown={(e) => handleBackdropPointerDown(e, onClose)} onKeyDown={onKey}>
      <div className="dialog vm-dialog" role="dialog" aria-modal="true" aria-label={title} data-mode={edit ? "edit" : "view"}>
        <div className="vm-head">
          {detail.kind === "account" ? <SiteTile site={siteNow || (account?.domains[0] ?? "")} big /> : <KeyTile big />}
          <div className="vm-title">
            <b className={detail.kind === "other" && !fresh ? "mono" : ""}>{title}</b>
          </div>
          <button type="button" className="vm-x" aria-label={t("common.close")} onClick={onClose}>
            <X size={16} />
          </button>
        </div>
        <div className="vm-table">
          {rows.map((r) => (
            <div className="vm-tr" key={r.k}>
              <span className="vm-k">{r.k}</span>
              <span className="vm-v">{edit ? r.edit : r.view}</span>
            </div>
          ))}
        </div>
        {!fresh && !edit && detail.item ? (
          <p className="vm-meta">
            {used(detail.item.last_activity)}
            {updated ? <span className="vm-updated"> · {t("vault.updated")}</span> : null}
          </p>
        ) : null}
        {error ? <p className="vault-error" role="alert">{error}</p> : null}
        <div className="vm-foot">
          <span className="vm-left">
            {!fresh && !edit ? (
              asking ? (
                <span className="vm-confirm">
                  {t("vault.removeAsk")}
                  <button type="button" className="vm-remove" disabled={busy} onClick={() => void remove()}>
                    {t("vault.remove")}
                  </button>
                  <button type="button" className="vm-remove-no" onClick={() => setAsking(false)}>
                    {t("common.cancel")}
                  </button>
                </span>
              ) : (
                <button type="button" className="vm-remove" onClick={() => setAsking(true)}>
                  {t("vault.remove")}
                </button>
              )
            ) : null}
          </span>
          {asking ? null : edit ? (
            <span className="vm-right">
              <button type="button" className="ghost sm" onClick={cancel}>
                {t("common.cancel")}
              </button>
              <button type="button" className="primary sm" disabled={!canSave} onClick={() => void save()}>
                {fresh ? t("vault.add") : t("common.save")}
              </button>
            </span>
          ) : (
            <span className="vm-right">
              <button type="button" className="ghost sm" onClick={() => setMode("edit")}>
                {t("vault.edit")}
              </button>
              <button type="button" className="primary sm" onClick={onClose}>
                {t("vault.done")}
              </button>
            </span>
          )}
        </div>
      </div>
    </div>
  );
}

/** All bots, a group, or one bot: Settings has no bot of its own to start from. */
function ScopePicker({
  scope,
  onChange,
  agents,
  groups,
}: {
  scope: SecretScope;
  onChange: (s: SecretScope) => void;
  agents: AgentInfo[];
  groups: Group[];
}) {
  const t = useT();
  const local = agents.filter((a) => !a.remote);
  const kinds = [
    { value: "all" as const, label: t("vault.pick.all") },
    ...(groups.length ? [{ value: "group" as const, label: t("vault.pick.group") }] : []),
    ...(local.length ? [{ value: "bot" as const, label: t("vault.pick.bot") }] : []),
  ];
  function pick(kind: SecretScope["kind"]) {
    if (kind === "all") onChange({ kind: "all" });
    else if (kind === "group") onChange({ kind: "group", id: scope.kind === "group" ? scope.id : (groups[0]?.id ?? "") });
    else onChange({ kind: "bot", id: scope.kind === "bot" ? scope.id : (local[0]?.id ?? "") });
  }
  return (
    <span className="vm-scope">
      <Seg value={scope.kind} options={kinds} onChange={pick} />
      {scope.kind === "all" ? null : (
        <Select
          value={scope.id}
          ariaLabel={scope.kind === "group" ? t("vault.pick.group") : t("vault.pick.bot")}
          options={(scope.kind === "group" ? groups : local).map((x) => ({ value: x.id, label: x.name }))}
          onChange={(id) => onChange({ kind: scope.kind, id } as SecretScope)}
        />
      )}
    </span>
  );
}
