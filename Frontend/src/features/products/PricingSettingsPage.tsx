//! Products → Price lists → Pricing settings (/products/price-lists/settings).
//! The governed pricing setting (BD-04, ADR 0007): the version in force, the
//! one proposal under way with its four-eyes decision (pricing.approve, never
//! its maker), a proposal form for finance (pricing.manage), and the history.

import clsx from "clsx";
import { CheckCircle2, Pencil, Send, Undo2, XCircle } from "lucide-react";
import { useState } from "react";
import { Field, inputClass, SelectField, TextField } from "../../components/Form";
import { ErrorNotice } from "../../components/ErrorNotice";
import { fieldErrors } from "../../components/fieldErrors";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { formatDateTime } from "./labels";
import {
  usePricingHistory,
  usePricingSettings,
  useProposePricing,
  useStepPricingProposal,
  useUpdatePricingProposal,
  type PricingProposal,
  type PricingValues,
} from "./pricingApi";
import {
  BASIS_LABEL,
  BD04_DEFAULTS,
  CHANGE_STATUS_LABEL,
  CHANGE_STATUS_TONE,
  PRICING_ERROR,
  ROUNDING_LABEL,
  isMaker,
  minimumWord,
  proposalDecisionFor,
  usePricingAccess,
} from "./pricingLabels";
import { percentError } from "./pricingMath";
import { Facts, Loading, NoAccess, PhasePlaceholder, ProductsShell } from "./ProductsShell";

const CRUMBS = [
  { label: "Price lists", to: "/products/price-lists" },
  { label: "Pricing settings" },
];

export function PricingSettingsPage() {
  const access = usePricingAccess();
  const settings = usePricingSettings(access.changes);
  if (!access.changes) {
    return (
      <ProductsShell tab="prices" crumbs={CRUMBS}>
        <NoAccess what="pricing settings" />
      </ProductsShell>
    );
  }
  return (
    <ProductsShell tab="prices" crumbs={CRUMBS}>
      <div className="mx-auto flex max-w-5xl flex-col gap-6">
        <header>
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Pricing settings</h1>
          <p className="mt-1">
            Minimum markups, the margin flag and price rounding. They change only through a proposal
            that someone else approves, and every version is kept.
          </p>
        </header>
        {settings.isPending ? (
          <Loading />
        ) : settings.error ? (
          <ErrorNotice error={settings.error} friendly={PRICING_ERROR} />
        ) : (
          <>
            <InForce proposal={settings.data.effective ?? null} />
            {settings.data.pending.map((p) => (
              <Pending key={p.id} proposal={p} />
            ))}
            {access.manage && settings.data.pending.length === 0 && (
              <ProposalForm base={settings.data.effective?.value ?? null} />
            )}
          </>
        )}
        <History />
      </div>
    </ProductsShell>
  );
}

function valueRows(v: PricingValues): Array<[string, string]> {
  const word = minimumWord(v.markup_basis);
  return [
    ["Minimum basis", BASIS_LABEL[v.markup_basis]],
    [`Minimum ${word}, main → branch`, `${v.min_markup_main_to_branch}%`],
    [`Minimum ${word}, branch selling`, `${v.min_markup_branch_selling}%`],
    ["Flag a gross margin under", `${v.margin_flag_below}%`],
    ["Price rounding", ROUNDING_LABEL[v.rounding]],
  ];
}

function InForce({ proposal: p }: { proposal: PricingProposal | null }) {
  return (
    <section
      aria-labelledby="in-force-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="in-force-heading" className="text-xl font-bold">
        In force
      </h2>
      {!p ? (
        <PhasePlaceholder
          title="No pricing settings approved yet"
          note="Prices can't be proposed or approved until a first version is approved. Finance proposes it; someone else with pricing approval approves it."
        />
      ) : (
        <>
          <Facts rows={valueRows(p.value)} />
          <p className="text-sm text-ink-subtle">
            Version {p.number}
            {p.effective_from ? `, in force since ${formatDateTime(p.effective_from)}` : ""}
            {p.decided_by_name ? `, approved by ${p.decided_by_name}` : ""}. “{p.comment}”
          </p>
        </>
      )}
    </section>
  );
}

function Pending({ proposal: p }: { proposal: PricingProposal }) {
  const me = useCurrentMe();
  const access = usePricingAccess();
  const step = useStepPricingProposal();
  const keys = {
    submit: useIdempotencyKey(),
    withdraw: useIdempotencyKey(),
    approve: useIdempotencyKey(),
    reject: useIdempotencyKey(),
  };
  const [comment, setComment] = useState("");
  const [commentError, setCommentError] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const decision = proposalDecisionFor(p, me.user_id);
  const mine = isMaker(p, me.user_id);

  const run = (s: keyof typeof keys) => {
    if (s === "reject" && !comment.trim()) {
      setCommentError("Say why you reject it.");
      return;
    }
    setCommentError(null);
    const k = keys[s];
    step.mutate(
      {
        id: p.id,
        step: s,
        expected_version: p.version,
        comment: s === "approve" || s === "reject" ? comment.trim() : undefined,
        key: k.key(),
      },
      {
        onSuccess: () => k.renew(),
        onError: (err) => err.status >= 400 && err.status < 500 && k.renew(),
      },
    );
  };
  const busy = (s: string) => step.isPending && step.variables?.step === s;

  if (editing) return <ProposalForm base={p.value} draft={p} onDone={() => setEditing(false)} />;

  return (
    <section
      aria-labelledby="pending-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <div className="flex flex-wrap items-center gap-2">
        <h2 id="pending-heading" className="text-xl font-bold">
          Proposed change
        </h2>
        <span className={clsx("chip px-2.5 py-0.5 text-xs", CHANGE_STATUS_TONE[p.status])}>
          {CHANGE_STATUS_LABEL[p.status]}
        </span>
      </div>
      <Facts rows={valueRows(p.value)} />
      <p className="text-sm">
        Proposed by {mine && p.created_by === me.user_id ? "you" : p.created_by_name},{" "}
        {formatDateTime(p.created_at)}
        {p.submitted_at && p.submitted_by_name
          ? `; submitted by ${p.submitted_by === me.user_id ? "you" : p.submitted_by_name}, ${formatDateTime(p.submitted_at)}`
          : ""}
        . “{p.comment}”
      </p>

      {access.manage && (p.status === "draft" || p.status === "submitted") && (
        <div className="flex flex-col gap-2 sm:flex-row sm:flex-wrap">
          {p.status === "draft" && (
            <>
              <button type="button" className="btn btn-outline" onClick={() => setEditing(true)}>
                <Pencil aria-hidden className="size-5" /> Edit draft
              </button>
              <button
                type="button"
                className="btn btn-primary"
                disabled={step.isPending}
                onClick={() => run("submit")}
              >
                {busy("submit") ? (
                  <Spinner className="size-5" />
                ) : (
                  <Send aria-hidden className="size-5" />
                )}
                Submit for approval
              </button>
            </>
          )}
          <button
            type="button"
            className="btn btn-danger-outline"
            disabled={step.isPending}
            onClick={() => run("withdraw")}
          >
            {busy("withdraw") ? (
              <Spinner className="size-5" />
            ) : (
              <XCircle aria-hidden className="size-5" />
            )}
            Withdraw
          </button>
        </div>
      )}

      {access.approve && p.status === "submitted" && (
        <div className="flex flex-col gap-3 border-t border-line pt-4">
          <Field
            label="Approver comment"
            hint="Required to reject."
            error={commentError ?? undefined}
          >
            {(f) => (
              <textarea
                {...f}
                maxLength={1000}
                disabled={!decision.allowed}
                className={`${inputClass} min-h-20 py-2`}
                value={comment}
                onChange={(e) => setComment(e.target.value)}
              />
            )}
          </Field>
          <div className="flex flex-col gap-2 sm:flex-row">
            <button
              type="button"
              className="btn btn-primary"
              disabled={!decision.allowed || step.isPending}
              aria-describedby={!decision.allowed ? "proposal-why" : undefined}
              onClick={() => run("approve")}
            >
              {busy("approve") ? (
                <Spinner className="size-5" />
              ) : (
                <CheckCircle2 aria-hidden className="size-5" />
              )}
              Approve settings
            </button>
            <button
              type="button"
              className="btn btn-danger-outline"
              disabled={!decision.allowed || step.isPending}
              aria-describedby={!decision.allowed ? "proposal-why" : undefined}
              onClick={() => run("reject")}
            >
              {busy("reject") ? (
                <Spinner className="size-5" />
              ) : (
                <Undo2 aria-hidden className="size-5" />
              )}
              Reject
            </button>
          </div>
          {!decision.allowed && (
            <p
              id="proposal-why"
              className="rounded-control bg-warning-50 px-3 py-2 text-sm text-warning"
            >
              {decision.reason}
            </p>
          )}
        </div>
      )}
      <ErrorNotice error={step.error} friendly={PRICING_ERROR} />
    </section>
  );
}

interface ValuesForm {
  markup_basis: PricingValues["markup_basis"];
  min_markup_main_to_branch: string;
  min_markup_branch_selling: string;
  margin_flag_below: string;
  rounding: PricingValues["rounding"];
  comment: string;
}

function validateValues(f: ValuesForm): Record<string, string> {
  const e: Record<string, string> = {};
  const main = percentError(f.min_markup_main_to_branch, "1000");
  const sell = percentError(f.min_markup_branch_selling, "1000");
  const flag = percentError(f.margin_flag_below, "100", false);
  if (main) e["value.min_markup_main_to_branch"] = main;
  if (sell) e["value.min_markup_branch_selling"] = sell;
  if (flag) e["value.margin_flag_below"] = flag;
  if (!f.comment.trim()) e.comment = "Say why the settings change.";
  return e;
}

function ProposalForm({
  base,
  draft,
  onDone,
}: {
  base: PricingValues | null;
  draft?: PricingProposal;
  onDone?: () => void;
}) {
  const start = base ?? BD04_DEFAULTS;
  const [f, setF] = useState<ValuesForm>({
    ...start,
    comment: draft?.comment ?? "",
  });
  const [errors, setErrors] = useState<Record<string, string>>({});
  const propose = useProposePricing();
  const update = useUpdatePricingProposal();
  const submit = useStepPricingProposal();
  const proposeKey = useIdempotencyKey();
  const submitKey = useIdempotencyKey();
  const pending = propose.isPending || update.isPending || submit.isPending;
  const error = propose.error ?? update.error ?? submit.error;

  const send = (andSubmit: boolean) => {
    const found = validateValues(f);
    setErrors(found);
    if (Object.keys(found).length) return;
    const value: PricingValues = {
      markup_basis: f.markup_basis,
      min_markup_main_to_branch: f.min_markup_main_to_branch.trim(),
      min_markup_branch_selling: f.min_markup_branch_selling.trim(),
      margin_flag_below: f.margin_flag_below.trim(),
      rounding: f.rounding,
    };
    const onError = (err: { code: string; fields: Array<{ field: string; message: string }> }) => {
      if (err.code === "VALIDATION_FAILED") setErrors(fieldErrors(err.fields));
    };
    const then = (p: PricingProposal) => {
      if (!andSubmit) return onDone?.();
      submit.mutate(
        { id: p.id, step: "submit", expected_version: p.version, key: submitKey.key() },
        {
          onSuccess: () => {
            submitKey.renew();
            onDone?.();
          },
          onError: (err) => err.status >= 400 && err.status < 500 && submitKey.renew(),
        },
      );
    };
    if (draft) {
      update.mutate(
        { id: draft.id, expected_version: draft.version, value, comment: f.comment.trim() },
        { onSuccess: then, onError },
      );
    } else {
      propose.mutate(
        { value, comment: f.comment.trim(), key: proposeKey.key() },
        {
          onSuccess: (p) => {
            proposeKey.renew();
            then(p);
          },
          onError: (err) => {
            if (err.status >= 400 && err.status < 500) proposeKey.renew();
            onError(err);
          },
        },
      );
    }
  };

  const word = minimumWord(f.markup_basis);
  return (
    <section
      aria-labelledby="propose-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <div>
        <h2 id="propose-heading" className="text-xl font-bold">
          {draft ? "Edit proposal" : "Propose a change"}
        </h2>
        <p className="mt-1 text-sm">
          {base
            ? "Starts from the settings in force."
            : "Starts from BD-04's proposed opening values: 2% main → branch, 10% branch selling, flag margins under 15%, whole shillings. Change them to what the business agrees."}{" "}
          A price under cost × (1 + minimum) needs the approver&apos;s override with a reason.
        </p>
      </div>
      <div className="grid gap-4 sm:grid-cols-2">
        <SelectField
          label="Minimum basis"
          value={f.markup_basis}
          options={[
            { value: "markup", label: BASIS_LABEL.markup },
            { value: "margin", label: BASIS_LABEL.margin },
          ]}
          onChange={(v) => setF({ ...f, markup_basis: v as PricingValues["markup_basis"] })}
          hint="Markup: price ≥ cost × (1 + m). Margin: price ≥ cost ÷ (1 − m)."
        />
        <SelectField
          label="Price rounding"
          value={f.rounding}
          options={[
            { value: "half_up_whole_shilling", label: ROUNDING_LABEL.half_up_whole_shilling },
            { value: "half_up_cent", label: ROUNDING_LABEL.half_up_cent },
          ]}
          onChange={(v) => setF({ ...f, rounding: v as PricingValues["rounding"] })}
        />
        <TextField
          label={`Minimum ${word}, main → branch (%)`}
          inputMode="decimal"
          value={f.min_markup_main_to_branch}
          onChange={(v) => setF({ ...f, min_markup_main_to_branch: v })}
          error={errors["value.min_markup_main_to_branch"]}
          hint="Transfer prices from the main store. 0 to 1,000."
        />
        <TextField
          label={`Minimum ${word}, branch selling (%)`}
          inputMode="decimal"
          value={f.min_markup_branch_selling}
          onChange={(v) => setF({ ...f, min_markup_branch_selling: v })}
          error={errors["value.min_markup_branch_selling"]}
          hint="Wholesale and retail prices. 0 to 1,000."
        />
        <TextField
          label="Flag a gross margin under (%)"
          inputMode="decimal"
          value={f.margin_flag_below}
          onChange={(v) => setF({ ...f, margin_flag_below: v })}
          error={errors["value.margin_flag_below"]}
          hint="Shown on prices, never refused. 0 to below 100."
        />
      </div>
      <Field label="Comment" error={errors.comment} hint="Why, for the approver and the history.">
        {(p) => (
          <textarea
            {...p}
            maxLength={1000}
            className={`${inputClass} min-h-20 py-2`}
            value={f.comment}
            onChange={(e) => setF({ ...f, comment: e.target.value })}
          />
        )}
      </Field>
      <ErrorNotice
        error={error?.code === "VALIDATION_FAILED" ? null : error}
        friendly={PRICING_ERROR}
      />
      <div className="flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
        {onDone && (
          <button type="button" className="btn btn-outline" onClick={onDone}>
            Cancel
          </button>
        )}
        <button
          type="button"
          className="btn btn-outline"
          disabled={pending}
          onClick={() => send(false)}
        >
          {draft ? "Save draft" : "Save as draft"}
        </button>
        <button
          type="button"
          className="btn btn-primary"
          disabled={pending}
          onClick={() => send(true)}
        >
          {pending ? <Spinner className="size-5" /> : <Send aria-hidden className="size-5" />}
          Submit for approval
        </button>
      </div>
    </section>
  );
}

const HISTORY_PAGE = 10;

function History() {
  const [limit, setLimit] = useState(HISTORY_PAGE);
  const history = usePricingHistory(limit);
  const items = history.data?.items ?? [];
  return (
    <section
      aria-labelledby="settings-history-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
    >
      <h2 id="settings-history-heading" className="text-xl font-bold">
        History
      </h2>
      {history.isPending ? (
        <Loading />
      ) : history.error ? (
        <ErrorNotice error={history.error} />
      ) : items.length === 0 ? (
        <p>No proposals yet.</p>
      ) : (
        <ul aria-label="Pricing settings history" className="flex flex-col divide-y divide-line">
          {items.map((p) => (
            <li key={p.id} className="flex flex-col gap-1 py-3">
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-bold text-ink">Version {p.number}</span>
                <span className={clsx("chip px-2.5 py-0.5 text-xs", CHANGE_STATUS_TONE[p.status])}>
                  {CHANGE_STATUS_LABEL[p.status]}
                </span>
              </div>
              <p className="text-sm text-ink">
                {BASIS_LABEL[p.value.markup_basis]}: {p.value.min_markup_main_to_branch}% main →
                branch, {p.value.min_markup_branch_selling}% branch selling; flag under{" "}
                {p.value.margin_flag_below}%; {ROUNDING_LABEL[p.value.rounding].toLowerCase()}
              </p>
              <p className="text-xs text-ink-subtle">
                Proposed by {p.created_by_name}, {formatDateTime(p.created_at)}
                {p.decided_by_name && p.decided_at
                  ? ` · ${CHANGE_STATUS_LABEL[p.status].toLowerCase()} by ${p.decided_by_name}, ${formatDateTime(p.decided_at)}`
                  : ""}
              </p>
              <p className="text-sm">“{p.comment}”</p>
              {p.decision_comment && (
                <p className="text-sm text-ink-subtle">Decision: “{p.decision_comment}”</p>
              )}
            </li>
          ))}
        </ul>
      )}
      {history.data?.next_before != null && limit < 200 && (
        <button
          type="button"
          className="btn btn-outline w-full sm:w-auto"
          disabled={history.isFetching}
          onClick={() => setLimit((l) => Math.min(200, l + HISTORY_PAGE))}
        >
          {history.isFetching ? "Loading…" : "Show older"}
        </button>
      )}
    </section>
  );
}
