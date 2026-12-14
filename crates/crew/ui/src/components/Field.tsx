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
