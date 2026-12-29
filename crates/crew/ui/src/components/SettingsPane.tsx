import { useEffect, useMemo, useState, useSyncExternalStore, type KeyboardEvent, type ReactNode } from "react";
import { loadBotDefault } from "../botDefault";
import type { AiChoice } from "../aiList";
import { ANSWER_HOLD_SECS, useAnswerHold } from "../answerHoldPref";
import { useNextSuggest } from "../nextSuggestPref";
import { loadAiList, saveAiList } from "../aiListSync";
import { pageVersion, readDaemonVersion, versionLines } from "../daemonVersion";
import { useLocale, useT } from "../LocaleContext";
import type { Locale } from "../i18n";
import type { ChatWidth } from "../chatWidth";
import type { Delivery } from "../deliveryPref";
import {
  applyCodeFont,
  applyFont,
  loadCodeFont,
  loadFont,
  missingFonts,
  pageMeasure,
  saveCodeFont,
  saveFont,
} from "../fontPref";
import {
  applyFontSize,
  applyLeading,
  applyTracking,
  applyWeight,
  FONT_PX,
  LEADING,
  loadFontSize,
  loadLeading,
  loadTracking,
  loadWeight,
  saveFontSize,
  saveLeading,
  saveTracking,
  saveWeight,
  TRACKING,
  WEIGHT,
} from "../fontSize";
import { TypeMetric } from "./TypeMetric";
import {
  changeLeadOnlyNotify,
  changePushSkipWatching,
  changeNotify,
  getNotifyPrefs,
  refreshNotifyPrefs,
  subscribeNotifyPrefs,
} from "../notifyPref";
import { loadNoticeKeep, saveNoticeKeep } from "../noticeKeepPref";
import type { NoticeKeep } from "../island";
import type { ThemePref } from "../theme";
import type { UpdaterApi } from "../updater";
import { api } from "../api";
import type { AgentInfo, AiStanding, Group, RemoteInfo } from "../types";
import { BookOpen, Globe, HardDrive, Info, KeyRound, Keyboard, MessageSquare, Monitor, SlidersHorizontal, Smartphone } from "../icons";
import { MobileSettings } from "./MobileSettings";
import { WebPushSettings } from "./WebPushSettings";
import { RetentionSetting } from "./RetentionSetting";
import { StorageSettings } from "./StorageSettings";
import { SharedMemorySettings } from "./SharedMemorySettings";
import { SettingRow, SettingSwitch, SettingsGroup } from "./Field";
import { Modal } from "./Modal";
import { AiList } from "./AiList";
import { RemoteSettings, type RemoteChange } from "./RemoteSettings";
import { SecretSettings } from "./SecretSettings";
import { closeScan } from "../secretScan";
import { Seg } from "./Seg";
import { ShortcutList } from "./ShortcutHelp";
import { isWindows } from "../hostOs";
import { isWeb } from "../web";
import { useTouch } from "../mobile";
import { mirrorDisplayPrefs, setDeviceText, setFollowPc, useDeviceText, useLaptopPrefs } from "../displayPrefs";
import { shownText } from "../deviceText";

type Props = {
  open: boolean;
  theme: ThemePref;
  onTheme: (theme: ThemePref) => void;
  chatWidth: ChatWidth;
  onChatWidth: (width: ChatWidth) => void;
  showTools: boolean;
  onShowTools: (show: boolean) => void;
  delivery: Delivery;
  onDelivery: (mode: Delivery) => void;
  /** This window only. The phone site does not show the switch. */
  typeToQuote?: boolean;
  onTypeToQuote?: (on: boolean) => void;
  onClose: () => void;
  onOpenSkills: () => void;
  updater: UpdaterApi;
  /** Install the update, asking first when bots are at work. */
  onInstallUpdate: () => void;
  remotes: RemoteInfo[];
  agents: AgentInfo[];
  groups: Group[];
  onSetRemote: (change: RemoteChange) => Promise<void>;
  onLeaveRemote: (alias: string) => void;
  onAddRemote: () => void;
};

type Section = "general" | "display" | "chat" | "storage" | "memory" | "secrets" | "remote" | "mobile" | "shortcuts" | "about";

const LANGS: { value: Locale; label: string }[] = [
  { value: "ko", label: "한글" },
  { value: "en", label: "English" },
];

export function SettingsPane({
  open,
  theme,
  onTheme,
  chatWidth,
  onChatWidth,
  showTools,
  onShowTools,
  delivery,
  onDelivery,
  typeToQuote = false,
  onTypeToQuote,
  onClose,
  onOpenSkills,
  updater,
  onInstallUpdate,
  remotes,
  agents,
  groups,
  onSetRemote,
  onLeaveRemote,
  onAddRemote,
}: Props) {
  const t = useT();
  const { locale, setLocale, userName, setUserName } = useLocale();
  const touch = useTouch();
  // The daemon's switches, read when this opens and written only when moved.
  const { enabled: notify, leadOnly, pushSkipWatching } = useSyncExternalStore(subscribeNotifyPrefs, getNotifyPrefs, getNotifyPrefs);
  useEffect(() => {
    if (open) void refreshNotifyPrefs();
  }, [open]);
  useEffect(() => {
    if (!open) closeScan();
  }, [open]);
  const [noticeKeep, setNoticeKeep] = useState(loadNoticeKeep);
  const [answerHold, setAnswerHold] = useAnswerHold(open);
  const [nextSuggest, setNextSuggest] = useNextSuggest();

  function changeNoticeKeep(next: NoticeKeep) {
    setNoticeKeep(next);
    saveNoticeKeep(next);
  }
  const [font, setFont] = useState(loadFont);
  const [codeFont, setCodeFont] = useState(loadCodeFont);
  const [fontSize, setFontSize] = useState(loadFontSize);
  const [tracking, setTracking] = useState(loadTracking);
  const [leading, setLeading] = useState(loadLeading);
  const [weight, setWeight] = useState(loadWeight);

  function changeFontSize(next: number) {
    if (web) return setDeviceText("fontSize", next);
    setFontSize(next);
    applyFontSize(next);
    saveFontSize(next);
    mirrorDisplayPrefs();
  }
  function changeTracking(next: number) {
    if (web) return setDeviceText("letterSpacing", next);
    setTracking(next);
    applyTracking(next);
    saveTracking(next);
    mirrorDisplayPrefs();
  }
  function changeLeading(next: number) {
    if (web) return setDeviceText("lineHeight", next);
    setLeading(next);
    applyLeading(next);
    saveLeading(next);
    mirrorDisplayPrefs();
  }
  function changeWeight(next: number) {
    if (web) return setDeviceText("fontWeight", next);
    setWeight(next);
    applyWeight(next);
    saveWeight(next);
    mirrorDisplayPrefs();
  }
  // A phone shows the laptop's name and fonts; its text settings are its own.
  const web = isWeb();
  const win = !web && isWindows();
  const laptop = useLaptopPrefs();
  const shownName = web ? (laptop?.userName ?? "") : userName;
  const shownFont = web ? (laptop?.font ?? "") : font;
  const shownCodeFont = web ? (laptop?.codeFont ?? "") : codeFont;
  const deviceText = useDeviceText();
  const phoneText = web ? shownText(deviceText, laptop) : null;
  const shownSize = phoneText?.fontSize ?? fontSize;
  const shownTrack = phoneText?.letterSpacing ?? tracking;
  const shownLead = phoneText?.lineHeight ?? leading;
  const shownWeight = phoneText?.fontWeight ?? weight;
  const measure = useMemo(pageMeasure, []);
  // A phone lacks the laptop's fonts by nature; that is no mistake to flag.
  const missing = useMemo(() => (web ? [] : missingFonts(font, measure)), [web, font, measure]);
  const missingCode = useMemo(
    () => (web ? [] : missingFonts(codeFont, measure)),
    [web, codeFont, measure],
  );
  // The plain default until the daemon's list is read: it is that list's top.
  const [aiList, setAiList] = useState<AiChoice[]>(() => [loadBotDefault()]);

  useEffect(() => {
    if (!open) return;
    let gone = false;
    void loadAiList()
      .then((list) => {
        if (!gone) setAiList(list);
      })
      .catch(() => {});
    return () => {
      gone = true;
    };
  }, [open]);

  // The secrets an API key may come from, and how each AI on the list stands.
  const [aiKeys, setAiKeys] = useState<string[]>([]);
  const [aiStandings, setAiStandings] = useState<AiStanding[]>([]);

  useEffect(() => {
    if (!open) return;
    let gone = false;
    const read = () => {
      void api
        .secretList()
        .then((v) => {
          if (gone) return;
          // A login's id and password are secrets too, but not keys.
          const names = (v?.secrets ?? []).filter((s) => !s.account && !s.shown).map((s) => s.name);
          setAiKeys([...new Set(names)].sort());
        })
        .catch(() => {});
      void api
        .getFallbackStandings()
        .then((v) => {
          if (!gone) setAiStandings(Array.isArray(v) ? v : []);
        })
        .catch(() => {});
    };
    read();
    const timer = window.setInterval(read, 5000);
    return () => {
      gone = true;
      window.clearInterval(timer);
    };
  }, [open, aiList]);

  function changeAiList(next: AiChoice[]) {
    setAiList(next);
    void saveAiList(next).catch(() => {});
  }
  // Stays on the last page while the app runs, like the window it came from.
  const [section, setSection] = useState<Section>("general");
  const [daemonVersion, setDaemonVersion] = useState<string | null>(null);
  useEffect(() => {
    if (!open || !web || section !== "about") return;
    let gone = false;
    void readDaemonVersion().then((v) => {
      if (!gone) setDaemonVersion(v);
    });
    return () => {
      gone = true;
    };
  }, [open, web, section]);
  const versions = versionLines(daemonVersion, pageVersion());

  const themes: { value: ThemePref; label: string }[] = [
    { value: "dark", label: t("settings.theme.dark") },
    { value: "light", label: t("settings.theme.light") },
    { value: "system", label: t("settings.theme.system") },
    { value: "glass", label: t("settings.theme.glass") },
  ];
  const themeNote =
    theme === "system"
      ? t(
          web
            ? "settings.theme.note.system.web"
            : win
              ? "settings.theme.note.system.win"
              : "settings.theme.note.system",
        )
      : theme === "light"
        ? t("settings.theme.note.light")
        : theme === "glass"
          ? t("settings.theme.note.glass")
          : t("settings.theme.note.dark");

  const sections: { id: Section; label: string; icon: ReactNode }[] = [
    { id: "general", label: t("settings.group.general"), icon: <SlidersHorizontal /> },
    { id: "display", label: t("settings.group.display"), icon: <Monitor /> },
    { id: "chat", label: t("settings.group.chat"), icon: <MessageSquare /> },
    { id: "storage", label: t("settings.group.storage"), icon: <HardDrive /> },
    { id: "memory", label: t("settings.group.memory"), icon: <BookOpen /> },
    { id: "secrets", label: t("settings.group.secrets"), icon: <KeyRound /> },
    { id: "remote", label: t("settings.group.remote"), icon: <Globe /> },
    // The phone does not hand out access to itself.
    ...(isWeb()
      ? []
      : [{ id: "mobile" as Section, label: t("settings.group.mobile"), icon: <Smartphone /> }]),
    // A finger has no keyboard shortcuts to look up.
    ...(touch ? [] : [{ id: "shortcuts" as Section, label: t("settings.shortcuts"), icon: <Keyboard /> }]),
    { id: "about", label: t("settings.group.about"), icon: <Info /> },
  ];
  const current = sections.find((s) => s.id === section) ?? sections[0];

  function onNavKey(e: KeyboardEvent<HTMLDivElement>) {
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (!step) return;
    e.preventDefault();
    const at = sections.findIndex((s) => s.id === section);
    const next = sections[(at + step + sections.length) % sections.length];
    setSection(next.id);
    e.currentTarget
      .querySelector<HTMLButtonElement>(`[data-section="${next.id}"]`)
      ?.focus();
  }

  const typeRows = (
    <>
      <SettingRow label={t("settings.tracking")} htmlFor="settings-tracking" className="is-metric">
        <TypeMetric
          id="settings-tracking"
          label={t("settings.tracking")}
          value={shownTrack}
          spec={TRACKING}
          unit="em"
          resettable={!web}
          onCommit={changeTracking}
        />
      </SettingRow>
      <SettingRow label={t("settings.leading")} htmlFor="settings-leading" className="is-metric">
        <TypeMetric
          id="settings-leading"
          label={t("settings.leading")}
          value={shownLead}
          spec={LEADING}
          unit={t("settings.leading.unit")}
          resettable={!web}
          onCommit={changeLeading}
        />
      </SettingRow>
      <SettingRow label={t("settings.weight")} htmlFor="settings-weight" className="is-metric">
        <TypeMetric
          id="settings-weight"
          label={t("settings.weight")}
          value={shownWeight}
          spec={WEIGHT}
          unit=""
          resettable={!web}
          onCommit={changeWeight}
        />
      </SettingRow>
    </>
  );

  return (
    <Modal
      open={open}
      title={t("settings.title")}
      onClose={onClose}
      className="settings-dialog"
    >
      <div className="settings-split">
        <div
          className="settings-nav"
          role="tablist"
          aria-orientation="vertical"
          onKeyDown={onNavKey}
        >
          {sections.map((s) => (
            <button
              key={s.id}
              type="button"
              role="tab"
              data-section={s.id}
              aria-label={s.label}
              title={s.label}
              aria-selected={s.id === section}
              tabIndex={s.id === section ? 0 : -1}
              className={s.id === section ? "on" : ""}
              onClick={() => setSection(s.id)}
            >
              {s.icon}
              <span>{s.label}</span>
            </button>
          ))}
        </div>
        <div className="settings-body" role="tabpanel" key={section}>
          <h4>{current.label}</h4>
          {section === "general" ? (
            <div className="set-page">
              <SettingsGroup>
                <SettingRow label={t("settings.language")} note={t("settings.language.note")}>
                  <Seg value={locale} options={LANGS} onChange={setLocale} />
                </SettingRow>
              </SettingsGroup>
              <SettingsGroup title={t("settings.section.alerts")}>
                <SettingSwitch
                  id="settings-notify"
                  label={t("settings.notifications")}
                  checked={notify}
                  title={notify ? t("common.on") : t("common.off")}
                  onChange={(e) => void changeNotify(e.target.checked)}
                  note={notify ? t("settings.notifications.note.on") : t("settings.notifications.note.off")}
                />
                <SettingSwitch
                  id="settings-lead-only"
                  label={t("settings.leadOnly")}
                  checked={leadOnly}
                  disabled={!notify}
                  title={leadOnly ? t("common.on") : t("common.off")}
                  onChange={(e) => void changeLeadOnlyNotify(e.target.checked)}
                  note={leadOnly ? t("settings.leadOnly.note.on") : t("settings.leadOnly.note.off")}
                />
                {/* The Mac's window has its own notifications; a browser adds its own. */}
                {web ? <WebPushSettings active={open && section === "general"} /> : null}
                <SettingSwitch
                  id="settings-push-skip-watching"
                  label={t("settings.pushSkipWatching")}
                  checked={pushSkipWatching}
                  disabled={!notify}
                  title={pushSkipWatching ? t("common.on") : t("common.off")}
                  onChange={(e) => void changePushSkipWatching(e.target.checked)}
                  note={
                    pushSkipWatching
                      ? t(
                          web
                            ? "settings.pushSkipWatching.note.on.web"
                            : win
                              ? "settings.pushSkipWatching.note.on.win"
                              : "settings.pushSkipWatching.note.on",
                        )
                      : t(
                          web
                            ? "settings.pushSkipWatching.note.off.web"
                            : win
                              ? "settings.pushSkipWatching.note.off.win"
                              : "settings.pushSkipWatching.note.off",
                        )
                  }
                />
                <SettingRow
                  label={t("settings.noticeKeep")}
                  note={noticeKeep === "keep" ? t("settings.noticeKeep.note.keep") : t("settings.noticeKeep.note.auto")}
                >
                  <Seg
                    value={noticeKeep}
                    options={[
                      { value: "auto", label: t("settings.noticeKeep.auto") },
                      { value: "keep", label: t("settings.noticeKeep.keep") },
                    ]}
                    onChange={changeNoticeKeep}
                  />
                </SettingRow>
              </SettingsGroup>
              <SettingsGroup title={t("settings.section.newBot")}>
                <SettingRow
                  wide
                  label={t("settings.botDefault")}
                  note={t(touch ? "settings.botDefault.noteTouch" : "settings.botDefault.note")}
                >
                  <AiList
                    list={aiList}
                    active={open && section === "general"}
                    onChange={changeAiList}
                    keys={aiKeys}
                    standings={aiStandings}
                    onNewKey={() => setSection("secrets")}
                  />
                </SettingRow>
              </SettingsGroup>
            </div>
          ) : section === "display" ? (
            <div className="set-page">
              {web ? <p className="apply-note">{t("settings.display.fromLaptop")}</p> : null}
              <SettingsGroup title={t("settings.section.profile")}>
                <SettingRow wide label={t("settings.userName")} htmlFor="settings-user-name" note={t("settings.userName.note")}>
                  <input
                    id="settings-user-name"
                    className="textin"
                    placeholder={t("settings.userName.placeholder")}
                    autoComplete="off"
                    spellCheck={false}
                    maxLength={80}
                    readOnly={web}
                    value={shownName}
                    onChange={(e) => setUserName(e.target.value)}
                  />
                </SettingRow>
              </SettingsGroup>
              <SettingsGroup title={t("settings.section.look")}>
                <SettingRow label={t("settings.appearance")} note={themeNote}>
                  <Seg value={theme} options={themes} onChange={onTheme} title={t("settings.appearance")} />
                </SettingRow>
                <SettingRow
                  label={t("settings.chatWidth")}
                  note={chatWidth === "narrow" ? t("settings.chatWidth.note.narrow") : t("settings.chatWidth.note.full")}
                >
                  <Seg
                    value={chatWidth}
                    options={[
                      { value: "full", label: t("settings.chatWidth.full") },
                      { value: "narrow", label: t("settings.chatWidth.narrow") },
                    ]}
                    onChange={onChatWidth}
                  />
                </SettingRow>
              </SettingsGroup>
              <SettingsGroup title={t("settings.section.fonts")}>
                <SettingRow
                  wide
                  label={t("settings.font")}
                  htmlFor="settings-font"
                  noteError={missing.length > 0}
                  note={
                    missing.length
                      ? t(win ? "settings.font.missing.win" : "settings.font.missing", {
                          names: missing.join(", "),
                        })
                      : t(web ? "settings.font.note.web" : win ? "settings.font.note.win" : "settings.font.note")
                  }
                >
                  <input
                    id="settings-font"
                    className="textin"
                    placeholder={t("settings.font.placeholder")}
                    autoComplete="off"
                    spellCheck={false}
                    readOnly={web}
                    value={shownFont}
                    onChange={(e) => {
                      setFont(e.target.value);
                      applyFont(e.target.value);
                      saveFont(e.target.value);
                      mirrorDisplayPrefs();
                    }}
                  />
                </SettingRow>
                <SettingRow
                  wide
                  label={t("settings.codeFont")}
                  htmlFor="settings-code-font"
                  noteError={missingCode.length > 0}
                  note={
                    missingCode.length
                      ? t(win ? "settings.font.missing.win" : "settings.font.missing", {
                          names: missingCode.join(", "),
                        })
                      : t(
                          web
                            ? "settings.codeFont.note.web"
                            : win
                              ? "settings.codeFont.note.win"
                              : "settings.codeFont.note",
                        )
                  }
                >
                  <input
                    id="settings-code-font"
                    className="textin"
                    placeholder={t("settings.codeFont.placeholder")}
                    autoComplete="off"
                    spellCheck={false}
                    readOnly={web}
                    value={shownCodeFont}
                    onChange={(e) => {
                      setCodeFont(e.target.value);
                      applyCodeFont(e.target.value);
                      saveCodeFont(e.target.value);
                      mirrorDisplayPrefs();
                    }}
                  />
                </SettingRow>
              </SettingsGroup>
              <SettingsGroup title={t("settings.section.text")}>
                {/* A real balloon: it takes the size, spacing, height, and weight as they change. */}
                <div className="type-sample">
                  <div className="row them">
                    <div className="bubble incoming">{t("settings.type.sample")}</div>
                  </div>
                </div>
                <SettingRow label={t("settings.fontSize")} htmlFor="settings-font-size" className="is-metric">
                  <TypeMetric
                    id="settings-font-size"
                    label={t("settings.fontSize")}
                    value={shownSize}
                    spec={FONT_PX}
                    unit="px"
                    resettable
                    onCommit={changeFontSize}
                  />
                </SettingRow>
                {web ? (
                  <div className={"answer-hold" + (deviceText.follow ? "" : " is-on")}>
                    <SettingSwitch
                      id="settings-follow-pc"
                      label={t("settings.type.follow")}
                      checked={deviceText.follow}
                      title={deviceText.follow ? t("common.on") : t("common.off")}
                      onChange={(e) => setFollowPc(e.target.checked)}
                      note={deviceText.follow ? t("settings.type.follow.note") : undefined}
                    />
                    <div className="answer-hold-fold" aria-hidden={deviceText.follow} inert={deviceText.follow}>
                      <div>
                        {typeRows}
                      </div>
                    </div>
                  </div>
                ) : (
                  typeRows
                )}
                <div className="set-row">
                  <p className="set-note">{t(web ? "settings.type.note.web" : "settings.type.note")}</p>
                </div>
              </SettingsGroup>
            </div>
          ) : section === "chat" ? (
            <div className="set-page">
              <SettingsGroup title={t("settings.section.sending")}>
                <SettingRow
                  label={t("settings.delivery")}
                  note={
                    delivery === "interrupt"
                      ? t("settings.delivery.note.interrupt")
                      : t(touch ? "settings.delivery.note.queueTouch" : "settings.delivery.note.queue")
                  }
                >
                  <Seg
                    value={delivery}
                    options={[
                      { value: "interrupt", label: t("settings.delivery.interrupt") },
                      { value: "queue", label: t("settings.delivery.queue") },
                    ]}
                    onChange={onDelivery}
                  />
                </SettingRow>
                <div className={"answer-hold" + (answerHold.enabled ? " is-on" : "")}>
                  <SettingSwitch
                    label={t("settings.answerHold")}
                    checked={answerHold.enabled}
                    title={answerHold.enabled ? t("common.on") : t("common.off")}
                    onChange={(e) => setAnswerHold({ ...answerHold, enabled: e.target.checked })}
                    note={
                      answerHold.enabled
                        ? t("settings.answerHold.note.on", { n: answerHold.secs })
                        : t("settings.answerHold.note.off")
                    }
                  />
                  <div className="answer-hold-fold" aria-hidden={!answerHold.enabled} inert={!answerHold.enabled}>
                    <div>
                      <SettingRow label={t("settings.answerHold.wait")}>
                        <Seg
                          value={String(answerHold.secs)}
                          options={ANSWER_HOLD_SECS.map((n) => ({
                            value: String(n),
                            label: t("settings.answerHold.secs", { n }),
                          }))}
                          onChange={(v) => setAnswerHold({ ...answerHold, secs: Number(v) })}
                        />
                      </SettingRow>
                    </div>
                  </div>
                </div>
                {web ? null : (
                  <SettingSwitch
                    id="settings-type-to-quote"
                    label={t("settings.typeToQuote")}
                    checked={typeToQuote}
                    title={typeToQuote ? t("common.on") : t("common.off")}
                    onChange={(e) => onTypeToQuote?.(e.target.checked)}
                    note={t("settings.typeToQuote.note")}
                  />
                )}
              </SettingsGroup>
              <SettingsGroup title={t("settings.section.input")}>
                <SettingSwitch
                  id="settings-suggest"
                  label={t("settings.suggest")}
                  checked={nextSuggest}
                  title={nextSuggest ? t("common.on") : t("common.off")}
                  onChange={(e) => setNextSuggest(e.target.checked)}
                  note={t("settings.suggest.note")}
                />
              </SettingsGroup>
              <SettingsGroup title={t("settings.section.chatView")}>
                <SettingSwitch
                  id="settings-tools"
                  label={t("settings.tools")}
                  checked={showTools}
                  title={showTools ? t("common.on") : t("common.off")}
                  onChange={(e) => onShowTools(e.target.checked)}
                  note={t("settings.tools.note")}
                />
              </SettingsGroup>
              <SettingsGroup>
                <SettingRow label={t("settings.skills")} note={t("settings.skills.note")}>
                  <button type="button" className="ghost settings-action" onClick={onOpenSkills}>
                    {t("settings.skillsOpen")}
                  </button>
                </SettingRow>
              </SettingsGroup>
            </div>
          ) : section === "storage" ? (
            <div className="set-page">
              <RetentionSetting active={open && section === "storage"} />
              <StorageSettings active={open && section === "storage"} />
            </div>
          ) : section === "memory" ? (
            <SharedMemorySettings active={open && section === "memory"} />
          ) : section === "secrets" ? (
            <SecretSettings agents={agents} groups={groups} />
          ) : section === "remote" ? (
            <RemoteSettings
              remotes={remotes}
              agents={agents}
              active={open && section === "remote"}
              onSet={onSetRemote}
              onLeave={onLeaveRemote}
              onAdd={onAddRemote}
            />
          ) : section === "mobile" ? (
            <MobileSettings active={open && section === "mobile"} />
          ) : section === "shortcuts" ? (
            <>
              <ShortcutList />
              <p className="apply-note">{t("shortcut.note")}</p>
            </>
          ) : isWeb() ? (
            <div className="set-page">
              <SettingsGroup>
                <SettingRow
                  label={t("settings.update")}
                  note={
                    <>
                      {versions.current ? (
                        <>
                          {t("settings.update.current", { version: versions.current })}
                          <br />
                        </>
                      ) : null}
                      {versions.stale ? (
                        <>
                          {t("settings.update.page", { version: versions.stale })}
                          <br />
                        </>
                      ) : null}
                      {t("settings.update.web")}
                    </>
                  }
                >
                  {null}
                </SettingRow>
              </SettingsGroup>
            </div>
          ) : (
            <div className="set-page">
              <SettingsGroup>
                <SettingRow
                  label={t("settings.update")}
                  noteError={!!updater.error}
                  note={
                    updater.error
                      ? updater.error
                      : updater.available
                        ? t("settings.update.available", { version: updater.available.version })
                        : updater.currentVersion
                          ? t("settings.update.current", { version: updater.currentVersion })
                          : t("settings.update.note")
                  }
                >
                  <div className="update-actions">
                    <button
                      type="button"
                      className="ghost settings-action"
                      disabled={updater.busy}
                      onClick={() => void updater.check(true)}
                    >
                      {updater.busy ? t("settings.update.checking") : t("settings.update.check")}
                    </button>
                    {updater.available ? (
                      <button
                        type="button"
                        className="primary settings-action"
                        disabled={updater.busy}
                        onClick={onInstallUpdate}
                      >
                        {updater.busy ? t("update.installing") : t("settings.update.install")}
                      </button>
                    ) : null}
                  </div>
                </SettingRow>
              </SettingsGroup>
            </div>
          )}
        </div>
      </div>
    </Modal>
  );
}

