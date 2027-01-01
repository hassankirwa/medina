//! Dosage-form mappings (Appendix A.5 "Import: mapping"): what rows with one
//! dosage-form wording are. One person proposes, another approves; reading a
//! file uses approved mappings only.

import clsx from "clsx";
import { CheckCheck, CheckCircle2, ListPlus, Plus } from "lucide-react";
import { useState, type FormEvent } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { fieldErrors } from "../../components/fieldErrors";
import { SelectField, TextField } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { useCatalogueAccess } from "./access";
import { DOSAGE_FORMS, enumOptions, RELEASE_TYPES, ROUTES } from "./formState";
import {
  useApproveMappings,
  useFormMappings,
  useProposeMapping,
  useProposeMappings,
  useReviewMapping,
  type FormMapping,
} from "./importApi";
import { formatDateTime, humanize } from "./labels";
import { Loading, NoAccess, ProductsShell } from "./ProductsShell";
import { missingTemplateForms } from "./templateForms";

const OUTCOMES = [
  { value: "medicine", label: "Medicine (choose form, route, release)" },
  { value: "device", label: "Device" },
  { value: "other", label: "Other goods" },
  { value: "review", label: "Too vague: every row needs a person" },
];

export function MappingsPage({ wording }: { wording?: string }) {
  const access = useCatalogueAccess();
  return (
    <ProductsShell
      tab="import"
      crumbs={[{ label: "Import", to: "/products/import" }, { label: "Dosage-form mappings" }]}
    >
      {access.importStage || access.importApprove ? (
        <div className="mx-auto max-w-5xl space-y-6">
          <div>
            <h1 className="text-3xl font-extrabold tracking-tight">Dosage-form mappings</h1>
            <p className="mt-1">
              Say what a file&apos;s dosage-form wording means, once. One person proposes; a second
              approves; then “Read again” on a run uses it.
            </p>
          </div>
          {access.importStage && <TemplateForms />}
          {access.importStage && <ProposeForm key={wording} wording={wording ?? ""} />}
          <MappingList />
        </div>
      ) : (
        <NoAccess what="catalogue import" />
      )}
    </ProductsShell>
  );
}

/** The product template's own form list, proposed in one go. */
function TemplateForms() {
  const mappings = useFormMappings();
  const propose = useProposeMappings();
  const missing = missingTemplateForms(mappings.data ?? []);
  if (!mappings.data || (missing.length === 0 && !propose.isSuccess)) return null;
  return (
    <section aria-labelledby="template-forms" className="glass px-5 py-6 sm:px-8">
      <h2 id="template-forms" className="text-xl font-bold">
        Forms in the product template
      </h2>
      {missing.length === 0 ? (
        <p role="status" className="mt-2 flex items-center gap-2 text-success">
          <CheckCircle2 aria-hidden className="size-5" /> All proposed. Someone else approves them
          below.
        </p>
      ) : (
        <div className="mt-2 flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
          <p className="text-sm">
            {missing.length} of the template&apos;s forms {missing.length === 1 ? "has" : "have"} no
            mapping yet. Propose them together; vague ones such as “Powder” are proposed as needing
            a person.
          </p>
          <button
            type="button"
            className="btn btn-primary shrink-0"
            disabled={propose.isPending}
            onClick={() => propose.mutate(missing)}
          >
            {propose.isPending ? (
              <Spinner className="size-5" />
            ) : (
              <ListPlus aria-hidden className="size-5" />
            )}
            Propose {missing.length === 1 ? "it" : `all ${missing.length}`}
          </button>
        </div>
      )}
      {propose.error && <ErrorNotice error={propose.error} className="mt-4" />}
    </section>
  );
}

function ProposeForm({ wording: initial }: { wording: string }) {
  const propose = useProposeMapping();
  const idem = useIdempotencyKey();
  const [wording, setWording] = useState(initial);
  const [outcome, setOutcome] = useState("medicine");
  const [form, setForm] = useState("tablet");
  const [route, setRoute] = useState("oral");
  const [release, setRelease] = useState("immediate");
  const [saved, setSaved] = useState<string | null>(null);
  const errors = propose.error ? fieldErrors(propose.error.fields) : {};
  const medicine = outcome === "medicine";

  const submit = (e: FormEvent) => {
    e.preventDefault();
    propose.mutate(
      {
        body: {
          wording: wording.trim(),
          outcome,
          dosage_form: medicine ? form : null,
          route: medicine ? route : null,
          release_type: medicine ? release : null,
        },
        key: idem.key(),
      },
      {
        onSuccess: (m) => {
          idem.renew();
          setSaved(m.wording);
          setWording("");
        },
        onError: (err) => err.status >= 400 && err.status < 500 && idem.renew(),
      },
    );
  };

  return (
    <form onSubmit={submit} noValidate className="glass px-5 py-6 sm:px-8">
      <h2 className="text-xl font-bold">Propose a mapping</h2>
      <div className="mt-4 grid gap-4 sm:grid-cols-2">
        <TextField
          label="Wording in the file"
          value={wording}
          onChange={setWording}
          error={errors.wording}
          placeholder="Tabs"
          hint="Case, spaces and punctuation are ignored."
        />
        <SelectField
          label="Rows with it are"
          value={outcome}
          onChange={setOutcome}
          options={OUTCOMES}
          error={errors.outcome}
        />
      </div>
      {medicine && (
        <div className="mt-4 grid gap-4 sm:grid-cols-3">
          <SelectField
            label="Dosage form"
            value={form}
            onChange={setForm}
            options={enumOptions(DOSAGE_FORMS)}
            error={errors.dosage_form}
          />
          <SelectField
            label="Route"
            value={route}
            onChange={setRoute}
            options={enumOptions(ROUTES)}
            error={errors.route}
          />
          <SelectField
            label="Release"
            value={release}
            onChange={setRelease}
            options={enumOptions(RELEASE_TYPES)}
            error={errors.release_type}
          />
        </div>
      )}
      {propose.error && <ErrorNotice error={propose.error} className="mt-4" />}
      {saved && !propose.error && (
        <p role="status" className="mt-4 flex items-center gap-2 text-success">
          <CheckCircle2 aria-hidden className="size-5" /> “{saved}” proposed. Someone else approves
          it below.
        </p>
      )}
      <div className="mt-5 flex justify-end">
        <button
          type="submit"
          className="btn btn-primary"
          disabled={!wording.trim() || propose.isPending}
        >
          {propose.isPending ? (
            <Spinner className="size-5" />
          ) : (
            <Plus aria-hidden className="size-5" />
          )}
          Propose
        </button>
      </div>
    </form>
  );
}

function MappingList() {
  const mappings = useFormMappings();
  const me = useCurrentMe();
  const access = useCatalogueAccess();
  const approve = useApproveMappings();
  if (mappings.isPending) return <Loading />;
  if (mappings.error) return <ErrorNotice error={mappings.error} />;
  const by = (s: FormMapping["status"]) => mappings.data.filter((m) => m.status === s);
  // Never one's own: those need someone else.
  const approvable = access.importApprove
    ? by("proposed").filter((m) => m.created_by !== me.user_id)
    : [];
  return (
    <>
      {(approvable.length > 1 || approve.isPending) && (
        <div className="glass flex flex-col gap-3 px-5 py-4 sm:flex-row sm:items-center sm:justify-between sm:px-8">
          <p className="text-sm">
            Check the meanings below, then approve them one by one or together.
          </p>
          <button
            type="button"
            className="btn btn-primary shrink-0"
            disabled={approve.isPending}
            onClick={() => approve.mutate(approvable)}
          >
            {approve.isPending ? (
              <Spinner className="size-5" />
            ) : (
              <CheckCheck aria-hidden className="size-5" />
            )}
            Approve all {approvable.length}
          </button>
        </div>
      )}
      {approve.error && <ErrorNotice error={approve.error} />}
      <MappingGroup title="Waiting for approval" items={by("proposed")} empty="Nothing waiting." />
      <MappingGroup title="Approved" items={by("approved")} empty="None approved yet." />
      {by("retired").length > 0 && <MappingGroup title="Retired" items={by("retired")} />}
    </>
  );
}

function MappingGroup({
  title,
  items,
  empty,
}: {
  title: string;
  items: FormMapping[];
  empty?: string;
}) {
  return (
    <section>
      <h2 className="mb-3 text-xl font-bold">
        {title} ({items.length})
      </h2>
      {items.length === 0 ? (
        <p className="text-sm text-ink-subtle">{empty}</p>
      ) : (
        <ul aria-label={title} className="glass divide-y divide-line overflow-hidden">
          {items.map((m) => (
            <MappingRow key={m.id} mapping={m} />
          ))}
        </ul>
      )}
    </section>
  );
}

function MappingRow({ mapping: m }: { mapping: FormMapping }) {
  const me = useCurrentMe();
  const access = useCatalogueAccess();
  const review = useReviewMapping();
  const mine = m.created_by === me.user_id;
  const meaning =
    m.outcome === "medicine"
      ? [m.dosage_form, m.route, m.release_type]
          .filter(Boolean)
          .map((x) => humanize(x!))
          .join(" · ")
      : m.outcome === "review"
        ? "Too vague: rows need a person"
        : humanize(m.outcome);
  return (
    <li className="flex flex-col gap-3 px-4 py-3 sm:flex-row sm:items-center sm:justify-between sm:px-5">
      <div className="min-w-0">
        <p className="font-semibold text-ink">“{m.wording}”</p>
        <p className="text-sm">
          {meaning} · proposed {formatDateTime(m.created_at)} by {mine ? "you" : "someone else"}
        </p>
      </div>
      {access.importApprove && m.status !== "retired" && (
        <div className="flex flex-col items-stretch gap-2 sm:flex-row sm:items-center">
          {m.status === "proposed" &&
            (mine ? (
              <span className="text-sm text-warning">Someone else must approve it.</span>
            ) : (
              <button
                type="button"
                className="btn btn-primary min-h-10"
                disabled={review.isPending}
                onClick={() => review.mutate({ mapping: m, step: "approve" })}
              >
                Approve
              </button>
            ))}
          <button
            type="button"
            className={clsx("btn btn-danger-outline min-h-10")}
            disabled={review.isPending}
            onClick={() => review.mutate({ mapping: m, step: "retire" })}
          >
            Retire
          </button>
        </div>
      )}
      {review.error && <ErrorNotice error={review.error} className="sm:basis-full" />}
    </li>
  );
}
