//! New price agreement and amendment (plan `sales-customers` phase 3, BD-52). A new agreement
//! is one customer at one selling site for a period, with its prices; saving drafts the
//! agreement and its first price change request. An amendment proposes new prices from a date
//! inside the period (the period never changes). Each row's units and the site's list price
//! come from what the customer pays today. One Idempotency-Key per intent.

import { Link, useNavigate } from "@tanstack/react-router";
import { Plus, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass, SelectField } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { SkuSearch, type PickedSku } from "../procurement/SkuPicker";
import { usePriceList } from "../products/pricingApi";
import { formatMoney } from "../products/pricingMath";
import { Loading, NoAccess } from "../products/ProductsShell";
import { formatDate, localToday } from "../products/stockLabels";
import { useCustomer, useCustomers } from "./api";
import { CustomersShell } from "./CustomersShell";
import {
  AGREEMENT_ERROR,
  agreementAccess,
  agreementBody,
  amendmentBody,
  apiAgreementErrors,
  checkAgreement,
  checkAmendment,
  hasErrors,
  type Agreement,
  type AgreementErrors,
  type AgreementLineForm,
} from "./agreements";
import {
  useAgreement,
  useAmendAgreement,
  useCreateAgreement,
  useCustomerPrices,
} from "./agreementsApi";

let rowSeq = 0;
const newRow = (sku: PickedSku | { id: string; label: string }, unit = "", price = "") => ({
  key: `row-${++rowSeq}`,
  sku_id: sku.id,
  sku_label: sku.label,
  unit_code: unit,
  price,
});

// ---------------------------------------------------------------- new agreement

export function NewAgreementPage({ customer }: { customer?: string }) {
  const access = agreementAccess(useCurrentMe());
  return (
    <CustomersShell
      tab="agreements"
      crumbs={[
        { label: "Price agreements", to: "/customers/agreements" },
        { label: "New agreement" },
      ]}
    >
      {access.manage ? (
        <NewAgreementForm presetCustomer={customer} />
      ) : (
        <NoAccess what="new price agreements" />
      )}
    </CustomersShell>
  );
}

function NewAgreementForm({ presetCustomer }: { presetCustomer?: string }) {
  const navigate = useNavigate();
  const today = localToday();
  const create = useCreateAgreement();
  const idem = useIdempotencyKey();
  const sites = usePriceList({ limit: 1 }).data?.sites ?? [];
  const [customerId, setCustomerId] = useState(presetCustomer ?? "");
  const [branchId, setBranchId] = useState("");
  const [validFrom, setValidFrom] = useState(today);
  const [validTo, setValidTo] = useState("");
  const [reason, setReason] = useState("");
  const [lines, setLines] = useState<AgreementLineForm[]>([]);
  const [errors, setErrors] = useState<AgreementErrors>({});

  const save = () => {
    const form = {
      customer_id: customerId,
      branch_id: branchId,
      valid_from: validFrom,
      valid_to: validTo,
      reason,
      lines,
    };
    const found = checkAgreement(form, today);
    setErrors(found);
    if (hasErrors(found)) return;
    create.mutate(
      { body: agreementBody(form), key: idem.key() },
      {
        onSuccess: (change) => {
          idem.renew();
          if (change.agreement)
            void navigate({
              to: "/customers/agreements/$agreementId",
              params: { agreementId: change.agreement.id },
            });
        },
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) idem.renew();
          setErrors(apiAgreementErrors(err.fields, lines));
        },
      },
    );
  };

  return (
    <form
      className="mx-auto flex max-w-4xl flex-col gap-5"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        save();
      }}
    >
      <header>
        <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">New price agreement</h1>
        <p className="mt-1 text-ink-subtle">
          Prices for one customer at one selling site for a period. They apply whatever the
          customer&apos;s price level, once an approver approves them.
        </p>
      </header>

      <section
        aria-label="Customer and period"
        className="glass grid gap-4 px-5 py-5 sm:grid-cols-2 sm:px-7"
      >
        <CustomerChoice
          value={customerId}
          locked={!!presetCustomer}
          error={errors.customer_id}
          onChange={(id, home) => {
            setCustomerId(id);
            if (!branchId && home) setBranchId(home);
          }}
        />
        <SelectField
          label="Selling site"
          value={branchId}
          onChange={setBranchId}
          placeholder="Choose…"
          options={sites.map((s) => ({ value: s.branch_id, label: s.name }))}
          error={errors.branch_id}
          hint="Orders sold from this site get the agreed prices."
        />
        <Field label="First day" error={errors.valid_from}>
          {(p) => (
            <input
              {...p}
              type="date"
              className={inputClass}
              value={validFrom}
              min={today}
              onChange={(e) => setValidFrom(e.target.value)}
            />
          )}
        </Field>
        <Field label="Last day" error={errors.valid_to} hint="The period can't change later.">
          {(p) => (
            <input
              {...p}
              type="date"
              className={inputClass}
              value={validTo}
              min={validFrom || today}
              onChange={(e) => setValidTo(e.target.value)}
            />
          )}
        </Field>
        <ReasonField
          value={reason}
          onChange={setReason}
          error={errors.reason}
          className="sm:col-span-2"
        />
      </section>

      <LinesEditor
        customerId={customerId}
        branchId={branchId}
        lines={lines}
        onChange={setLines}
        errors={errors}
      />

      <ErrorNotice error={create.error} friendly={AGREEMENT_ERROR} />
      <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
        <Link to="/customers/agreements" className="btn btn-outline">
          Cancel
        </Link>
        <button type="submit" className="btn btn-primary" disabled={create.isPending}>
          {create.isPending && <Spinner className="size-5" />}
          Save draft
        </button>
      </div>
    </form>
  );
}

function CustomerChoice({
  value,
  locked,
  error,
  onChange,
}: {
  value: string;
  locked: boolean;
  error?: string;
  onChange: (id: string, homeBranch: string | null) => void;
}) {
  const [q, setQ] = useState("");
  const list = useCustomers({ q: q.trim() || undefined, limit: 20 });
  if (locked) return <PresetCustomer id={value} onHome={(home) => onChange(value, home)} />;
  const items = list.data?.items ?? [];
  return (
    <div className="flex flex-col gap-2">
      <Field label="Find the customer">
        {(p) => (
          <input
            {...p}
            type="search"
            className={inputClass}
            placeholder="Name or customer code"
            value={q}
            onChange={(e) => setQ(e.target.value)}
          />
        )}
      </Field>
      <SelectField
        label="Customer"
        value={value}
        placeholder="Choose…"
        error={error}
        options={items.map((c) => ({ value: c.id, label: `${c.name} (${c.code})` }))}
        onChange={(id) => onChange(id, items.find((c) => c.id === id)?.home_branch_id ?? null)}
      />
    </div>
  );
}

/** The customer from `?customer=`; its home branch becomes the first selling site offered. */
function PresetCustomer({ id, onHome }: { id: string; onHome: (home: string | null) => void }) {
  const customer = useCustomer(id);
  const home = customer.data?.home_branch_id ?? null;
  const loaded = !!customer.data;
  const offered = useRef(false);
  useEffect(() => {
    if (!loaded || offered.current) return;
    offered.current = true;
    onHome(home);
  }, [loaded, home, onHome]);
  return (
    <div className="flex flex-col gap-1.5">
      <span className="text-sm font-semibold text-ink">Customer</span>
      {customer.data ? (
        <p className="min-h-11 content-center font-semibold">
          {customer.data.name}{" "}
          <span className="font-normal text-ink-subtle">({customer.data.code})</span>
        </p>
      ) : customer.error ? (
        <ErrorNotice error={customer.error} />
      ) : (
        <Spinner className="size-5" />
      )}
    </div>
  );
}

// ---------------------------------------------------------------- amendment

export function AmendAgreementPage({ id }: { id: string }) {
  const access = agreementAccess(useCurrentMe());
  const agreement = useAgreement(id, access.manage);
  const crumbs = [
    { label: "Price agreements", to: "/customers/agreements" },
    { label: agreement.data?.number ?? "Agreement", to: `/customers/agreements/${id}` },
    { label: "Amend" },
  ];
  return (
    <CustomersShell tab="agreements" crumbs={crumbs}>
      {!access.manage ? (
        <NoAccess what="price agreement amendments" />
      ) : agreement.isPending ? (
        <Loading />
      ) : agreement.error ? (
        <ErrorNotice error={agreement.error} friendly={AGREEMENT_ERROR} />
      ) : (
        <AmendForm agreement={agreement.data} />
      )}
    </CustomersShell>
  );
}

function AmendForm({ agreement: a }: { agreement: Agreement }) {
  const navigate = useNavigate();
  const today = localToday();
  const amend = useAmendAgreement(a.id);
  const idem = useIdempotencyKey();
  const [from, setFrom] = useState(today > a.valid_from ? today : a.valid_from);
  const [reason, setReason] = useState("");
  const [lines, setLines] = useState<AgreementLineForm[]>([]);
  const [errors, setErrors] = useState<AgreementErrors>({});
  const chosen = new Set(lines.map((l) => `${l.sku_id}:${l.unit_code}`));

  const save = () => {
    const form = { effective_from: from, reason, lines };
    const found = checkAmendment(form, a, today);
    setErrors(found);
    if (hasErrors(found)) return;
    amend.mutate(
      { body: amendmentBody(form), key: idem.key() },
      {
        onSuccess: () => {
          idem.renew();
          void navigate({
            to: "/customers/agreements/$agreementId",
            params: { agreementId: a.id },
          });
        },
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) idem.renew();
          setErrors(apiAgreementErrors(err.fields, lines));
        },
      },
    );
  };

  if (a.open_change_id) {
    return (
      <div className="glass mx-auto max-w-xl space-y-4 px-6 py-6">
        <h1 className="text-xl font-bold">A request is already open</h1>
        <p>{AGREEMENT_ERROR.INVALID_STATE}</p>
        <Link
          to="/customers/agreements/$agreementId"
          params={{ agreementId: a.id }}
          className="btn btn-outline"
        >
          Back to {a.number}
        </Link>
      </div>
    );
  }

  return (
    <form
      className="mx-auto flex max-w-4xl flex-col gap-5"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        save();
      }}
    >
      <header>
        <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
          Amend {a.number} · {a.customer_name}
        </h1>
        <p className="mt-1 text-ink-subtle">
          Sold at {a.branch.name} · {formatDate(a.valid_from)} – {formatDate(a.valid_to)}. New
          prices start on a date inside this period; the period stays.
        </p>
      </header>

      <section
        aria-label="When and why"
        className="glass grid gap-4 px-5 py-5 sm:grid-cols-2 sm:px-7"
      >
        <Field label="New prices from" error={errors.valid_from}>
          {(p) => (
            <input
              {...p}
              type="date"
              className={inputClass}
              value={from}
              min={today > a.valid_from ? today : a.valid_from}
              max={a.valid_to}
              onChange={(e) => setFrom(e.target.value)}
            />
          )}
        </Field>
        <ReasonField
          value={reason}
          onChange={setReason}
          error={errors.reason}
          className="sm:col-span-2"
        />
      </section>

      {a.lines.length > 0 && (
        <section aria-labelledby="current-heading" className="glass px-5 py-5 sm:px-7">
          <h2 id="current-heading" className="text-lg font-bold">
            Agreed now
          </h2>
          <ul className="mt-2 flex flex-col divide-y divide-line">
            {a.lines.map((l) => {
              const k = `${l.sku.sku_id}:${l.unit_code}`;
              return (
                <li key={k} className="flex flex-wrap items-center justify-between gap-2 py-2">
                  <span>
                    <span className="font-semibold">{l.sku.sku_label}</span> · {l.unit_code} · KES{" "}
                    {formatMoney(l.agreed_price)}
                  </span>
                  <button
                    type="button"
                    className="btn btn-outline"
                    disabled={chosen.has(k)}
                    aria-label={`Change ${l.sku.sku_label} ${l.unit_code}`}
                    onClick={() =>
                      setLines([
                        ...lines,
                        newRow(
                          { id: l.sku.sku_id, label: l.sku.sku_label },
                          l.unit_code,
                          l.agreed_price,
                        ),
                      ])
                    }
                  >
                    Change
                  </button>
                </li>
              );
            })}
          </ul>
        </section>
      )}

      <LinesEditor
        customerId={a.customer_id}
        branchId={a.branch.branch_id}
        lines={lines}
        onChange={setLines}
        errors={errors}
        heading="New prices"
      />

      <ErrorNotice error={amend.error} friendly={AGREEMENT_ERROR} />
      <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
        <Link
          to="/customers/agreements/$agreementId"
          params={{ agreementId: a.id }}
          className="btn btn-outline"
        >
          Cancel
        </Link>
        <button type="submit" className="btn btn-primary" disabled={amend.isPending}>
          {amend.isPending && <Spinner className="size-5" />}
          Save draft
        </button>
      </div>
    </form>
  );
}

// ---------------------------------------------------------------- shared parts

function ReasonField({
  value,
  onChange,
  error,
  className,
}: {
  value: string;
  onChange: (v: string) => void;
  error?: string;
  className?: string;
}) {
  return (
    <Field
      label="Reason (required)"
      error={error}
      hint="The approver reads this."
      className={className}
    >
      {(p) => (
        <textarea
          {...p}
          maxLength={1000}
          className={`${inputClass} min-h-20 py-2`}
          value={value}
          onChange={(e) => onChange(e.target.value)}
        />
      )}
    </Field>
  );
}

function LinesEditor({
  customerId,
  branchId,
  lines,
  onChange,
  errors,
  heading = "Prices",
}: {
  customerId: string;
  branchId: string;
  lines: AgreementLineForm[];
  onChange: (lines: AgreementLineForm[]) => void;
  errors: AgreementErrors;
  heading?: string;
}) {
  const [picking, setPicking] = useState(false);
  const ready = !!customerId && !!branchId;
  const update = (key: string, patch: Partial<AgreementLineForm>) =>
    onChange(lines.map((l) => (l.key === key ? { ...l, ...patch } : l)));
  return (
    <section
      aria-labelledby="lines-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 id="lines-heading" className="text-lg font-bold">
          {heading}
        </h2>
        {!picking && (
          <button
            type="button"
            className="btn btn-outline"
            disabled={!ready}
            onClick={() => setPicking(true)}
          >
            <Plus aria-hidden className="size-5" /> Add a price
          </button>
        )}
      </div>
      {!ready && (
        <p className="text-sm text-ink-subtle">Choose the customer and the selling site first.</p>
      )}
      {picking && (
        <div className="rounded-control border border-line bg-white/60 p-3">
          <SkuSearch
            onPick={(sku) => {
              onChange([...lines, newRow(sku)]);
              setPicking(false);
            }}
          />
          <button type="button" className="btn btn-outline mt-2" onClick={() => setPicking(false)}>
            Cancel
          </button>
        </div>
      )}
      {errors.lines && (
        <p role="alert" className="text-sm text-danger">
          {errors.lines}
        </p>
      )}
      {lines.length > 0 && (
        <ul aria-label={heading} className="flex flex-col divide-y divide-line">
          {lines.map((l) => (
            <LineRow
              key={l.key}
              line={l}
              customerId={customerId}
              branchId={branchId}
              error={errors.line?.[l.key]}
              onChange={(patch) => update(l.key, patch)}
              onRemove={() => onChange(lines.filter((x) => x.key !== l.key))}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

function LineRow({
  line: l,
  customerId,
  branchId,
  error,
  onChange,
  onRemove,
}: {
  line: AgreementLineForm;
  customerId: string;
  branchId: string;
  error?: string;
  onChange: (patch: Partial<AgreementLineForm>) => void;
  onRemove: () => void;
}) {
  const prices = useCustomerPrices(customerId, l.sku_id, branchId);
  const units = prices.data?.units ?? [];
  const unit = units.find((u) => u.unit_code === l.unit_code);
  const only = units.length === 1 ? units[0]?.unit_code : undefined;
  useEffect(() => {
    if (!l.unit_code && only) onChange({ unit_code: only });
  }, [l.unit_code, only, onChange]);
  return (
    <li className="grid items-start gap-3 py-3 sm:grid-cols-[1fr_11rem_10rem_auto]">
      <div className="min-w-0 pt-1">
        <p className="font-semibold break-words">{l.sku_label}</p>
        {unit && (
          <p className="text-xs text-ink-subtle">
            Pays now KES {formatMoney(unit.price)} · {unit.source_label ?? "no price"}
          </p>
        )}
        {error && (
          <p role="alert" className="text-sm text-danger">
            {error}
          </p>
        )}
      </div>
      <SelectField
        label={`Unit for ${l.sku_label}`}
        value={l.unit_code}
        placeholder={prices.isPending ? "Loading…" : "Choose…"}
        options={units.map((u) => ({ value: u.unit_code, label: u.unit_name }))}
        onChange={(v) => onChange({ unit_code: v })}
      />
      <Field label={`Agreed price for ${l.sku_label} (KES)`}>
        {(p) => (
          <input
            {...p}
            inputMode="decimal"
            className={inputClass}
            value={l.price}
            aria-invalid={error ? true : undefined}
            onChange={(e) => onChange({ price: e.target.value })}
          />
        )}
      </Field>
      <button
        type="button"
        className="btn btn-outline sm:mt-7"
        aria-label={`Remove ${l.sku_label}`}
        onClick={onRemove}
      >
        <Trash2 aria-hidden className="size-5" />
      </button>
    </li>
  );
}
