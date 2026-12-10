//! Finance → Settings → Document details (plan `finance` phase 7.8; BD-58): the registered
//! address, phone, email, website and logo printed under the organization's name on branded
//! documents (order confirmations, delivery notes, invoices). Plain documents never show them.
//! Governed like the other finance settings. The logo is a PNG or JPEG of at most 500 KB; it
//! shows on the print pages (the invoice PDF prints the text only).

import { useRef, useState } from "react";
import { TextField } from "../../../components/Form";
import { contactLine } from "../../sales/documentDetails";
import type { DocumentsValue } from "./api";
import {
  GovernedSetting,
  type Errors,
  type SettingScreen,
  type ValueEditor,
} from "./GovernedSetting";
import { SettingsFrame } from "./SettingsFrame";

export const MAX_LOGO_BYTES = 500 * 1024;
const EMAIL = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;
const PHONE = /^\+?[0-9 ()-]{7,20}$/;

function DocumentsView({ value: v }: { value: DocumentsValue }) {
  return (
    <div className="flex items-start gap-4 text-sm" data-testid="document-details">
      {v.logo && <img src={v.logo} alt="Logo" className="h-14 w-auto max-w-40 object-contain" />}
      <div>
        <p>{v.registered_address || "No address"}</p>
        <p>{contactLine(v) || "No contacts"}</p>
      </div>
    </div>
  );
}

function DocumentsEditor({ value: v, onChange, errors }: ValueEditor<"documents">) {
  const file = useRef<HTMLInputElement>(null);
  const [logoError, setLogoError] = useState<string | null>(null);
  const set = (next: Partial<DocumentsValue>) => onChange({ ...v, ...next });
  const pick = (f: File | undefined) => {
    setLogoError(null);
    if (!f) return;
    if (f.type !== "image/png" && f.type !== "image/jpeg")
      return setLogoError("Choose a PNG or JPEG image.");
    if (f.size > MAX_LOGO_BYTES) return setLogoError("The logo must be 500 KB or smaller.");
    const reader = new FileReader();
    reader.onload = () => set({ logo: String(reader.result) });
    reader.readAsDataURL(f);
  };
  return (
    <div className="flex flex-col gap-4">
      <TextField
        label="Registered address"
        value={v.registered_address ?? ""}
        onChange={(x) => set({ registered_address: x })}
        error={errors["value.registered_address"]}
        placeholder="P.O. Box, street, town"
      />
      <div className="grid gap-4 sm:grid-cols-3">
        <TextField
          label="Phone"
          value={v.phone ?? ""}
          onChange={(x) => set({ phone: x })}
          error={errors["value.phone"]}
        />
        <TextField
          label="Email"
          value={v.email ?? ""}
          onChange={(x) => set({ email: x })}
          error={errors["value.email"]}
        />
        <TextField
          label="Website"
          value={v.website ?? ""}
          onChange={(x) => set({ website: x })}
          error={errors["value.website"]}
        />
      </div>
      <div className="flex flex-col gap-2">
        <label htmlFor="logo-file" className="text-sm font-semibold">
          Logo (PNG or JPEG, up to 500 KB)
        </label>
        <div className="flex flex-wrap items-center gap-3">
          {v.logo && (
            <img src={v.logo} alt="Logo" className="h-12 w-auto max-w-32 object-contain" />
          )}
          <input
            id="logo-file"
            ref={file}
            type="file"
            accept="image/png,image/jpeg"
            aria-describedby={logoError || errors["value.logo"] ? "logo-error" : undefined}
            onChange={(e) => pick(e.target.files?.[0])}
          />
          {v.logo && (
            <button
              type="button"
              className="btn btn-ghost"
              onClick={() => {
                set({ logo: null });
                if (file.current) file.current.value = "";
              }}
            >
              Remove logo
            </button>
          )}
        </div>
        {(logoError || errors["value.logo"]) && (
          <p id="logo-error" role="alert" className="text-sm text-danger">
            {logoError ?? errors["value.logo"]}
          </p>
        )}
      </div>
    </div>
  );
}

function validate(v: DocumentsValue): Errors {
  const e: Errors = {};
  if (v.phone?.trim() && !PHONE.test(v.phone.trim())) e["value.phone"] = "Digits, spaces and +.";
  if (v.email?.trim() && !EMAIL.test(v.email.trim())) e["value.email"] = "Give a valid email.";
  return e;
}

const SCREEN: SettingScreen<"documents"> = {
  kind: "documents",
  what: "document details",
  View: DocumentsView,
  summary: (v) =>
    [v.registered_address, contactLine(v), v.logo ? "logo" : ""].filter(Boolean).join(" · ") ||
    "Blank",
  Editor: DocumentsEditor,
  start: { registered_address: "", phone: "", email: "", website: "", logo: null },
  validate,
  noneYet:
    "Branded documents show the organization's name only until these are approved. Plain documents never show them.",
};

export function DocumentDetailsPage() {
  return (
    <SettingsFrame
      page="documents"
      title="Document details"
      sample={false}
      intro="What branded order confirmations, delivery notes and invoices print under the organization's name. Plain documents never show them. They change only through a proposal someone else approves."
    >
      <GovernedSetting screen={SCREEN} />
    </SettingsFrame>
  );
}
