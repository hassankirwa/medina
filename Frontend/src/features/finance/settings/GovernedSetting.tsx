//! The governed-setting frame both finance settings screens share (ADR 0007, the flow pricing
//! settings use): the version in force, the one proposal under way with its four-eyes decision
//! (finance.approve, never a maker), the proposal form for finance (finance.manage), and the
//! history. Each screen supplies how its value reads and how it is edited.

import clsx from "clsx";
import { CheckCircle2, Pencil, Send, TriangleAlert, Undo2, XCircle } from "lucide-react";
import { useState, type ReactNode } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass } from "../../../components/Form";
import { fieldErrors } from "../../../components/fieldErrors";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { CHANGE_STATUS_LABEL, CHANGE_STATUS_TONE, isMaker } from "../../products/pricingLabels";
import { Loading, PhasePlaceholder } from "../../products/ProductsShell";
import { FINANCE_ERROR, financeSettingsAccess } from "../finance";
import {
  useFinanceSettings,
  useFinanceSettingsHistory,
  useProposeFinanceSetting,
  useStepFinanceProposal,
  useUpdateFinanceProposal,
  type Proposal,
  type SettingKind,
  type ValueOf,
} from "./api";

export type Errors = Record<string, string>;

export interface ValueEditor<K extends SettingKind> {
  value: ValueOf<K>;
  onChange: (v: ValueOf<K>) => void;
  /** Keyed like the API's fields: `value.codes[0].name`. */
  errors: Errors;
}

export interface SettingScreen<K extends SettingKind> {
  kind: K;
  /** "account mapping", "tax settings". */
  what: string;
  /** The in-force and proposal views. */
  View: (props: { value: ValueOf<K> }) => ReactNode;
  /** One line for the history. */
  summary: (v: ValueOf<K>) => string;
  Editor: (props: ValueEditor<K>) => ReactNode;
  /** The first proposal's starting point. */
  start: ValueOf<K>;
  /** Checks the form before sending; the API checks again. */
  validate: (v: ValueOf<K>) => Errors;
  /** Shown when nothing is approved yet. */
  noneYet: string;
}

/** Bd-05 is open: every value shown is a sample until the accountant confirms it. */
export function SampleBanner() {
  return (
    <p
      role="note"
      className="flex items-start gap-2 rounded-control bg-warning-50 px-4 py-3 text-sm text-warning"
    >
      <TriangleAlert aria-hidden className="mt-0.5 size-4 shrink-0" />
      <span>
        <strong>Sample, to be confirmed by the accountant.</strong> Tax rates, withholding VAT and
        eTIMS wait for the accountant&apos;s answers (BD-05). Nothing here is in force until someone
        with finance approval approves it.
      </span>
    </p>
  );
}

export function GovernedSetting<K extends SettingKind>({ screen }: { screen: SettingScreen<K> }) {
  const access = financeSettingsAccess(useCurrentMe());
  const settings = useFinanceSettings(screen.kind);
  return (
    <>
      {settings.isPending ? (
        <Loading />
      ) : settings.error ? (
        <ErrorNotice error={settings.error} friendly={FINANCE_ERROR} />
      ) : (
        <>
          <InForce screen={screen} proposal={settings.data.effective ?? null} />
          {settings.data.pending.map((p) => (
            <Pending key={p.id} screen={screen} proposal={p} />
          ))}
          {access.manage && settings.data.pending.length === 0 && (
            <ProposalForm
              screen={screen}
              base={(settings.data.effective?.value as ValueOf<K> | undefined) ?? null}
            />
          )}
        </>
      )}
      <History screen={screen} />
    </>
  );
}

function InForce<K extends SettingKind>({
  screen,
  proposal: p,
}: {
  screen: SettingScreen<K>;
  proposal: Proposal<K> | null;
}) {
  const { View } = screen;
  return (
    <section
      aria-labelledby="in-force-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="in-force-heading" className="text-xl font-bold">
        In force
      </h2>
      {!p ? (
        <PhasePlaceholder title={`No ${screen.what} approved yet`} note={screen.noneYet} />
      ) : (
        <>
          <View value={p.value as ValueOf<K>} />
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

function decisionFor(p: Proposal<SettingKind>, userId: string, what: string) {
  if (p.status !== "submitted")
    return { allowed: false, reason: `Only a submitted ${what} proposal can be decided.` };
  return isMaker(p, userId)
    ? {
        allowed: false,
        reason: `You drafted, edited or submitted this proposal. Someone else with finance approval must decide it.`,
      }
    : { allowed: true, reason: "" };
}

function Pending<K extends SettingKind>({
  screen,
  proposal: p,
}: {
  screen: SettingScreen<K>;
  proposal: Proposal<K>;
}) {
  const me = useCurrentMe();
  const access = financeSettingsAccess(me);
  const step = useStepFinanceProposal(screen.kind);
  const keys = {
    submit: useIdempotencyKey(),
    withdraw: useIdempotencyKey(),
    approve: useIdempotencyKey(),
    reject: useIdempotencyKey(),
  };
  const [comment, setComment] = useState("");
  const [commentError, setCommentError] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const decision = decisionFor(p, me.user_id, screen.what);
  const { View } = screen;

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

  if (editing)
    return (
      <ProposalForm
        screen={screen}
        base={p.value as ValueOf<K>}
        draft={p}
        onDone={() => setEditing(false)}
      />
    );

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
      <View value={p.value as ValueOf<K>} />
      <p className="text-sm">
        Proposed by {p.created_by === me.user_id ? "you" : p.created_by_name},{" "}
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
              Approve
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
      <ErrorNotice error={step.error} friendly={FINANCE_ERROR} />
    </section>
  );
}

function ProposalForm<K extends SettingKind>({
  screen,
  base,
  draft,
  onDone,
}: {
  screen: SettingScreen<K>;
  base: ValueOf<K> | null;
  draft?: Proposal<K>;
  onDone?: () => void;
}) {
  const [value, setValue] = useState<ValueOf<K>>(base ?? screen.start);
  const [comment, setComment] = useState(draft?.comment ?? "");
  const [errors, setErrors] = useState<Errors>({});
  const propose = useProposeFinanceSetting(screen.kind);
  const update = useUpdateFinanceProposal(screen.kind);
  const submit = useStepFinanceProposal(screen.kind);
  const proposeKey = useIdempotencyKey();
  const submitKey = useIdempotencyKey();
  const pending = propose.isPending || update.isPending || submit.isPending;
  const error = propose.error ?? update.error ?? submit.error;
  const { Editor } = screen;

  const send = (andSubmit: boolean) => {
    const found = screen.validate(value);
    if (!comment.trim()) found.comment = "Say why the settings change.";
    setErrors(found);
    if (Object.keys(found).length) return;
    const onError = (err: { code: string; fields: Array<{ field: string; message: string }> }) => {
      if (err.code === "VALIDATION_FAILED") setErrors(fieldErrors(err.fields));
    };
    const then = (p: Proposal<K>) => {
      if (!andSubmit) return onDone?.();
      submit.mutate(
        { id: p.id, step: "submit", key: submitKey.key() },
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
        { id: draft.id, expected_version: draft.version, value, comment: comment.trim() },
        { onSuccess: then, onError },
      );
    } else {
      propose.mutate(
        { value, comment: comment.trim(), key: proposeKey.key() },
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
          {base ? "Starts from the version in force." : "Starts from sample values."} Someone else
          with finance approval decides it; it takes effect when approved.
        </p>
      </div>
      <Editor value={value} onChange={setValue} errors={errors} />
      <Field label="Comment" error={errors.comment} hint="Why, for the approver and the history.">
        {(p) => (
          <textarea
            {...p}
            maxLength={1000}
            className={`${inputClass} min-h-20 py-2`}
            value={comment}
            onChange={(e) => setComment(e.target.value)}
          />
        )}
      </Field>
      {Object.keys(errors).some((k) => k !== "comment") && (
        <p role="alert" className="text-sm text-danger">
          Some values need fixing. They are marked above.
        </p>
      )}
      <ErrorNotice
        error={error?.code === "VALIDATION_FAILED" ? null : error}
        friendly={FINANCE_ERROR}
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

function History<K extends SettingKind>({ screen }: { screen: SettingScreen<K> }) {
  const [limit, setLimit] = useState(HISTORY_PAGE);
  const history = useFinanceSettingsHistory(screen.kind, limit);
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
        <ErrorNotice error={history.error} friendly={FINANCE_ERROR} />
      ) : items.length === 0 ? (
        <p>No proposals yet.</p>
      ) : (
        <ul aria-label={`${screen.what} history`} className="flex flex-col divide-y divide-line">
          {items.map((p) => (
            <li key={p.id} className="flex flex-col gap-1 py-3">
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-bold text-ink">Version {p.number}</span>
                <span className={clsx("chip px-2.5 py-0.5 text-xs", CHANGE_STATUS_TONE[p.status])}>
                  {CHANGE_STATUS_LABEL[p.status]}
                </span>
              </div>
              <p className="text-sm text-ink">{screen.summary(p.value as ValueOf<K>)}</p>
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
