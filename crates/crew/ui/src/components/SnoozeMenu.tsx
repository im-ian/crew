import { useState, type RefObject } from "react";
import { today } from "../answerKinds";
import { Calendar as CalendarIcon, ChevronLeft, ChevronRight, Clock, Moon, Sun } from "../icons";
import { useLocale, useT } from "../LocaleContext";
import { snoozeAt, snoozeChoices, snoozeWords } from "../snooze";
import { Calendar } from "./Calendar";
import { PickerLayer } from "./PickerLayer";
import { TimeColumns } from "./TimeColumns";

/**
 * 나중에 답하기: an hour from now, this evening, tomorrow morning, or a day
 * and time picked on the same calendar and time columns a card's fields use.
 * A popover under the button on a desktop, the BottomSheet on a phone.
 */
export function SnoozeMenu({
  anchor,
  onPick,
  onClose,
}: {
  anchor: RefObject<HTMLElement | null>;
  onPick: (until: number, when: string) => void;
  onClose: () => void;
}) {
  const t = useT();
  const { locale } = useLocale();
  const [now] = useState(() => new Date());
  const [own, setOwn] = useState(false);
  const [day, setDay] = useState(() => today());
  const [time, setTime] = useState("10:00");
  const icon = { hour: <Clock size={15} />, evening: <Moon size={15} />, morning: <Sun size={15} /> };
  const label = { hour: t("snooze.hour"), evening: t("snooze.evening"), morning: t("snooze.morning") };
  const picked = snoozeAt(day, time);
  const ahead = picked.getTime() > Date.now();
  return (
    <PickerLayer anchor={anchor} title={t("snooze.title")} wide={own} onClose={onClose}>
      {own ? (
        <div className="snooze-own">
          <button type="button" className="snooze-back" onClick={() => setOwn(false)}>
            <ChevronLeft size={14} />
            {t("snooze.back2")}
          </button>
          <div className="picker-both">
            <Calendar value={day} min={today()} onPick={(p) => "day" in p && setDay(p.day)} />
            <TimeColumns value={time} step={15} onPick={setTime} />
          </div>
          <div className="picker-foot">
            <button
              type="button"
              className="primary sm"
              disabled={!ahead}
              onClick={() => onPick(picked.getTime(), snoozeWords(picked, now, locale))}
            >
              {t("snooze.setOwn")}
            </button>
          </div>
        </div>
      ) : (
        <div className="snooze-rows" role="menu">
          {snoozeChoices(now, locale).map((c) => (
            <button type="button" role="menuitem" key={c.key} className="snooze-row" onClick={() => onPick(c.until, c.when)}>
              <span className="snooze-ico">{icon[c.key]}</span>
              {label[c.key]}
              <span className="snooze-at">{c.at}</span>
            </button>
          ))}
          <div className="snooze-sep" />
          <button type="button" role="menuitem" className="snooze-row" onClick={() => setOwn(true)}>
            <span className="snooze-ico">
              <CalendarIcon size={15} />
            </span>
            {t("snooze.own")}
            <span className="snooze-at">
              <ChevronRight size={14} />
            </span>
          </button>
        </div>
      )}
    </PickerLayer>
  );
}
