//! Settings → Documents (plan purchase-order-documents E.3; was Finance → Settings → Document
//! details, plan `finance` phase 7.8; BD-58): the logo, registered address, phone, email,
//! website, brand colour and watermark that branded documents (purchase orders, invoices,
//! order confirmations, delivery notes) carry. Plain documents never show them. Governed like
//! the finance settings: finance proposes (finance.manage), someone else approves
//! (finance.approve); finance.read reads. A live preview shows a purchase order with the
//! proposed values.

import { useRef, useState } from "react";
import { TextField } from "../../components/Form";
import { contrast, DEFAULT_BRAND_COLOR, isHex, textOn, titleOn } from "../../lib/color";
import { financeSettingsAccess } from "../finance/finance";
import type { DocumentsValue } from "../finance/settings/api";
import {
  GovernedSetting,
  type Errors,
  type SettingScreen,
  type ValueEditor,
} from "../finance/settings/GovernedSetting";
import { useCurrentMe } from "../me/MeContext";
import { NoAccess } from "../products/ProductsShell";
import { contactLine } from "../sales/documentDetails";
import { DocumentsPreview } from "./DocumentsPreview";
import { SettingsShell } from "./SettingsShell";

export const MAX_LOGO_BYTES = 500 * 1024;
export const MAX_LOGO_PIXELS = 2000;
const EMAIL = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;
/** As the server checks it: up to 40 of digits, spaces and + ( ) - /, so several numbers fit. */
const PHONE = /^[0-9 +()\-/]{1,40}$/;
/** Planned Settings sections, not built yet. */
const COMING_LATER = ["Branches and locations", "Branch sync status"];

/** A stored value from before brand colour and watermark reads with their defaults. */
function withDefaults(v: DocumentsValue): DocumentsValue {
  return {
    ...v,
    brand_color: v.brand_color?.trim() ? v.brand_color : DEFAULT_BRAND_COLOR,
    watermark: v.watermark ?? true,
  };
}

function DocumentsView({ value }: { value: DocumentsValue }) {
  const me = useCurrentMe();
  const v = withDefaults(value);
  return (
    <div className="flex flex-col gap-4 text-sm" data-testid="document-details">
      <div className="flex items-start gap-4">
        {v.logo && <img src={v.logo} alt="Logo" className="h-14 w-auto max-w-40 object-contain" />}
        <div>
          <p>{v.registered_address || "No address"}</p>
          <p>{contactLine(v) || "No contacts"}</p>
          <p className="mt-1 flex items-center gap-2">
            <span
              aria-hidden
              className="inline-block size-4 rounded border border-line"
              style={{ backgroundColor: v.brand_color }}
            />
            Brand colour {v.brand_color} · watermark {v.watermark ? "on" : "off"}
          </p>
        </div>
      </div>
      <DocumentsPreview name={me.organization.name} value={v} />
    </div>
  );
}

function ContrastNote({ color }: { color: string }) {
  if (!isHex(color)) return null;
  const on = textOn(color);
  const ratio = contrast(color, on);
  const title = titleOn(color);
  return (
    <p data-testid="brand-contrast" className="text-xs text-ink-muted" aria-live="polite">
      <span
        className="mr-2 inline-block rounded px-2 py-0.5 font-semibold"
        style={{ backgroundColor: color, color: on }}
      >
        Aa
      </span>
      Text on the band: {on === "#ffffff" ? "white" : "dark"}, contrast {ratio.toFixed(1)}:1 (
      {ratio >= 4.5 ? "passes" : "fails"} WCAG AA).{" "}
      {title === color
        ? "Titles use the brand colour."
        : "Too light for titles on white: they print dark."}
    </p>
  );
}

function DocumentsEditor({ value, onChange, errors }: ValueEditor<"documents">) {
  const me = useCurrentMe();
  const v = withDefaults(value);
  const file = useRef<HTMLInputElement>(null);
  const [logoError, setLogoError] = useState<string | null>(null);
  const [hex, setHex] = useState(v.brand_color ?? DEFAULT_BRAND_COLOR);
  const set = (next: Partial<DocumentsValue>) => onChange({ ...v, ...next });
  const pick = (f: File | undefined) => {
    setLogoError(null);
    if (!f) return;
    if (f.type !== "image/png" && f.type !== "image/jpeg")
      return setLogoError("Choose a PNG or JPEG image.");
    if (f.size > MAX_LOGO_BYTES) return setLogoError("The logo must be 500 KB or smaller.");
    const reader = new FileReader();
    reader.onload = () => {
      const url = String(reader.result);
      const img = new Image();
      img.onload = () => {
        if (img.naturalWidth > MAX_LOGO_PIXELS || img.naturalHeight > MAX_LOGO_PIXELS)
          return setLogoError(
            `The logo must be at most ${MAX_LOGO_PIXELS} × ${MAX_LOGO_PIXELS} pixels.`,
          );
        set({ logo: url });
      };
      img.onerror = () => setLogoError("Choose a PNG or JPEG image.");
      img.src = url;
    };
    reader.readAsDataURL(f);
  };
  const setColor = (c: string) => {
    setHex(c);
    if (isHex(c)) set({ brand_color: c.toLowerCase() });
  };
  const colorError =
    (!isHex(hex) ? "Give # and six hex digits, like #0b4fd1." : undefined) ??
    errors["value.brand_color"];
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
            className="max-w-full min-w-0 text-sm"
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
      <div className="grid gap-4 sm:grid-cols-2">
        <div className="flex flex-col gap-1.5">
          <label htmlFor="brand-color-hex" className="text-sm font-semibold">
            Brand colour
          </label>
          <div className="flex items-center gap-3">
            <input
              type="color"
              aria-label="Pick the brand colour"
              className="h-11 w-14 cursor-pointer rounded-control border border-line bg-white p-1"
              value={isHex(hex) ? hex.toLowerCase() : (v.brand_color ?? DEFAULT_BRAND_COLOR)}
              onChange={(e) => setColor(e.target.value)}
            />
            <input
              id="brand-color-hex"
              className="min-h-11 w-32 rounded-control border border-line bg-white px-3 font-mono text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200 aria-[invalid=true]:border-danger"
              value={hex}
              maxLength={7}
              aria-invalid={colorError ? true : undefined}
              aria-describedby={colorError ? "brand-color-error" : undefined}
              onChange={(e) => setColor(e.target.value.trim())}
            />
          </div>
          {colorError ? (
            <p id="brand-color-error" role="alert" className="text-sm text-danger">
              {colorError}
            </p>
          ) : (
            <ContrastNote color={hex} />
          )}
        </div>
        <label className="flex min-h-11 cursor-pointer items-start gap-3 self-start pt-7">
          <input
            type="checkbox"
            role="switch"
            className="mt-0.5 size-5 accent-brand-600"
            checked={v.watermark ?? true}
            onChange={(e) => set({ watermark: e.target.checked })}
          />
          <span>
            <span className="font-semibold">Watermark</span>
            <span className="block text-xs text-ink-muted">
              A faint copy of the logo in the middle of every page. Needs a logo.
            </span>
          </span>
        </label>
      </div>
      <DocumentsPreview name={me.organization.name} value={v} />
    </div>
  );
}

function validate(v: DocumentsValue): Errors {
  const e: Errors = {};
  if (v.phone?.trim() && !PHONE.test(v.phone.trim()))
    e["value.phone"] = "Digits, spaces and + ( ) - / only, at most 40 characters.";
  if (v.email?.trim() && !EMAIL.test(v.email.trim())) e["value.email"] = "Give a valid email.";
  if (v.brand_color?.trim() && !isHex(v.brand_color))
    e["value.brand_color"] = "Give # and six hex digits, like #0b4fd1.";
  return e;
}

const SCREEN: SettingScreen<"documents"> = {
  kind: "documents",
  what: "document details",
  View: DocumentsView,
  summary: (v) =>
    [
      v.registered_address,
      contactLine(v),
      v.logo ? "logo" : "",
      v.brand_color ?? DEFAULT_BRAND_COLOR,
      v.watermark === false ? "no watermark" : "",
    ]
      .filter(Boolean)
      .join(" · ") || "Blank",
  Editor: DocumentsEditor,
  start: {
    registered_address: "",
    phone: "",
    email: "",
    website: "",
    logo: null,
    brand_color: DEFAULT_BRAND_COLOR,
    watermark: true,
  },
  validate,
  noneYet:
    "Branded documents show the organization's name in the default colour until these are approved. Plain documents never show them.",
};

export function DocumentsSettingsPage() {
  const access = financeSettingsAccess(useCurrentMe());
  return (
    <SettingsShell section="documents" crumbs={[{ label: "Documents" }]}>
      <div className="mx-auto flex max-w-5xl flex-col gap-6">
        <header>
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Documents</h1>
          <p className="mt-1">
            The logo, address, contacts, brand colour and watermark on branded purchase orders,
            invoices, order confirmations and delivery notes. Plain documents never show them. They
            change only through a proposal someone else with finance approval approves.
          </p>
        </header>
        {access.read ? <GovernedSetting screen={SCREEN} /> : <NoAccess what="document settings" />}
        <section aria-labelledby="coming-heading" className="text-sm text-ink-muted">
          <h2 id="coming-heading" className="font-semibold text-ink">
            Coming later in Settings
          </h2>
          <ul className="mt-1 list-inside list-disc">
            {COMING_LATER.map((c) => (
              <li key={c}>{c}</li>
            ))}
          </ul>
        </section>
      </div>
    </SettingsShell>
  );
}
