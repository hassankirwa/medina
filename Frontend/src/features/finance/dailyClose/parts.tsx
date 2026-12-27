//! Small pieces the daily closing screens share.

import clsx from "clsx";
import { useState, type ReactNode } from "react";
import type { ApiError } from "../../../api/client";
import { Dialog } from "../../../components/Dialog";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass } from "../../../components/Form";
import { DAY_ERROR } from "./api";
import { useProblems } from "./problems";

export function Badge({
  of,
  value,
}: {
  of: Record<string, { label: string; tone: string }>;
  value: string;
}) {
  const b = of[value] ?? { label: value, tone: "bg-line text-ink-subtle" };
  return (
    <span
      className={clsx("rounded-full px-2 py-0.5 text-xs font-semibold whitespace-nowrap", b.tone)}
    >
      {b.label}
    </span>
  );
}

export function Problem({
  error,
  shown = [],
  friendly = DAY_ERROR,
}: {
  error: ApiError | null;
  shown?: string[];
  friendly?: Record<string, string>;
}) {
  const { fields, invalid } = useProblems(error);
  if (!error || (invalid && Object.keys(fields).every((f) => shown.includes(f)))) return null;
  return <ErrorNotice error={error} friendly={friendly} />;
}

export function Area({
  label,
  value,
  onChange,
  error,
  hint,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  error?: string;
  hint?: string;
}) {
  return (
    <Field label={label} hint={hint} error={error}>
      {(p) => (
        <textarea
          {...p}
          rows={2}
          maxLength={500}
          className={clsx(inputClass, "py-2")}
          value={value}
          onChange={(e) => onChange(e.target.value)}
        />
      )}
    </Field>
  );
}

/** Asks for a reason, then does it. Closes itself when `onSave` calls back. */
export function ReasonDialog({
  title,
  description,
  action,
  label = "Reason",
  field = "reason",
  friendly,
  pending,
  error,
  onSave,
  onClose,
  children,
}: {
  title: string;
  description?: string;
  action: string;
  label?: string;
  /** The API's name for what is typed. */
  field?: string;
  friendly?: Record<string, string>;
  pending: boolean;
  error: ApiError | null;
  onSave: (reason: string) => void;
  onClose: () => void;
  children?: ReactNode;
}) {
  const [reason, setReason] = useState("");
  const { fields } = useProblems(error);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={title} description={description}>
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          onSave(reason.trim());
        }}
      >
        {children}
        <Area
          label={label}
          value={reason}
          onChange={setReason}
          error={fields[field]}
          hint="Up to 500 characters"
        />
        <Problem error={error} shown={[field]} friendly={friendly} />
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={pending || reason.trim() === ""}
          >
            {action}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
