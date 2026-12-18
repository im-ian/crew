import { useId, type InputHTMLAttributes, type ReactNode } from "react";

type Props = {
  label: ReactNode;
  htmlFor?: string;
  /** Note on this one field, kept tight under its input. */
  hint?: ReactNode;
  children: ReactNode;
};

export function Field({ label, htmlFor, hint, children }: Props) {
  return (
    <div className="field-block">
      <label className="field" htmlFor={htmlFor}>
        {label}
      </label>
      {children}
      {hint ? <p className="field-hint">{hint}</p> : null}
    </div>
  );
}

type SwitchRowProps = Omit<InputHTMLAttributes<HTMLInputElement>, "type" | "role" | "className"> & {
  label: ReactNode;
};

/** A setting that is on or off: its words on the left, the switch at the row's end. */
export function SwitchRow({ label, id, ...input }: SwitchRowProps) {
  const auto = useId();
  const key = id ?? auto;
  return (
    <div className="settings-notify">
      <label className="field" htmlFor={key}>
        {label}
      </label>
      <input {...input} id={key} type="checkbox" role="switch" className="switch" />
    </div>
  );
}

/**
 * A box of related settings, like iOS Settings: its title above, its rows
 * inside with a thin line between them. A box of one row whose name says it
 * all goes without a title. A `lede` says in a sentence what the box is for.
 */
export function SettingsGroup({ title, lede, children }: { title?: ReactNode; lede?: ReactNode; children: ReactNode }) {
  return (
    <section className="set-group">
      {title ? <h5 className="set-group-title">{title}</h5> : null}
      {lede ? <p className="set-group-lede">{lede}</p> : null}
      <div className="set-box">{children}</div>
    </section>
  );
}

type SettingRowProps = {
  label: ReactNode;
  /** The control the name labels, when it is one that takes focus. */
  htmlFor?: string;
  /** What the setting does, under the name across the row. */
  note?: ReactNode;
  noteError?: boolean;
  /**
   * A control too wide to sit beside the name (a text box, a list): it goes
   * under the name, then the note.
   */
  wide?: boolean;
  /** More under the note: a follow-up button, a small form. */
  after?: ReactNode;
  className?: string;
  children: ReactNode;
};

/**
 * One setting: its name on the left, its control at the row's end, its note
 * under them. On a narrow phone the control drops under the name only when
 * the two do not fit on one line.
 */
export function SettingRow({ label, htmlFor, note, noteError, wide, after, className, children }: SettingRowProps) {
  const name = htmlFor ? (
    <label className="set-name" htmlFor={htmlFor}>
      {label}
    </label>
  ) : (
    <span className="set-name">{label}</span>
  );
  return (
    <div className={"set-row" + (wide ? " is-wide" : "") + (className ? " " + className : "")}>
      <div className="set-head">
        {name}
        {wide ? null : <div className="set-ctl">{children}</div>}
      </div>
      {wide ? <div className="set-ctl">{children}</div> : null}
      {note ? <p className={"set-note" + (noteError ? " is-error" : "")}>{note}</p> : null}
      {after}
    </div>
  );
}

type SettingSwitchProps = Omit<InputHTMLAttributes<HTMLInputElement>, "type" | "role" | "className"> & {
  label: ReactNode;
  note?: ReactNode;
  after?: ReactNode;
};

/** A setting that is on or off, as a row: the whole name toggles it. */
export function SettingSwitch({ label, note, after, id, ...input }: SettingSwitchProps) {
  const auto = useId();
  const key = id ?? auto;
  return (
    <SettingRow label={label} htmlFor={key} note={note} after={after} className="is-switch">
      <input {...input} id={key} type="checkbox" role="switch" className="switch" />
    </SettingRow>
  );
}
