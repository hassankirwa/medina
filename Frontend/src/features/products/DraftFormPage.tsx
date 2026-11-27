//! Draft forms (Appendix A.5, F2.3): new drafts and edits of a draft. A new
//! draft sends one Idempotency-Key per intent; an edit sends `expected_version`.

import { Link, useNavigate } from "@tanstack/react-router";
import { useState, type FormEvent } from "react";
import type { ApiError } from "../../api/client";
import { ErrorNotice } from "../../components/ErrorNotice";
import { fieldErrors } from "../../components/fieldErrors";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import {
  useCreateRecord,
  useRecord,
  useReplaceDraft,
  type CatalogueRecord,
  type Collection,
  type ReplaceBody,
} from "./api";
import { RecordFields } from "./forms";
import { emptyForm, formFromRecord, toBody, type FormState } from "./formState";
import { collectionInfo, recordTitle } from "./labels";
import { Loading, NoAccess, ProductsShell } from "./ProductsShell";
import { useCatalogueAccess } from "./access";

export function NewDraftPage({
  collection,
  prefill,
}: {
  collection: Collection;
  prefill: Partial<FormState>;
}) {
  const access = useCatalogueAccess();
  const info = collectionInfo(collection)!;
  const navigate = useNavigate();
  const create = useCreateRecord(collection);
  const idem = useIdempotencyKey();
  const [form, setForm] = useState(() => emptyForm(prefill));

  const submit = (e: FormEvent) => {
    e.preventDefault();
    create.mutate(
      { body: toBody(collection, form), key: idem.key() },
      {
        onSuccess: (record) => {
          idem.renew();
          void navigate({
            to: "/products/catalogue/$collection/$recordId",
            params: { collection, recordId: record.id },
          });
        },
        // A refused draft is a different intent once it's corrected.
        onError: (err) => err.status >= 400 && err.status < 500 && idem.renew(),
      },
    );
  };

  return (
    <ProductsShell
      tab="catalogue"
      crumbs={[
        { label: "Catalogue", to: "/products/catalogue" },
        { label: `New ${info.singular}` },
      ]}
    >
      {!access.draft ? (
        <NoAccess what="drafting" />
      ) : (
        <FormFrame
          title={`New ${info.singular}`}
          subtitle="Saved as a draft. Submit it for review when it's complete; another steward approves it."
          collection={collection}
          form={form}
          setForm={setForm}
          error={create.error}
          pending={create.isPending}
          onSubmit={submit}
          submitLabel="Save draft"
          editing={false}
        />
      )}
    </ProductsShell>
  );
}

export function EditDraftPage({
  collection,
  recordId,
}: {
  collection: Collection;
  recordId: string;
}) {
  const access = useCatalogueAccess();
  const record = useRecord(collection, recordId);
  const info = collectionInfo(collection)!;
  const crumbs = [
    { label: "Catalogue", to: "/products/catalogue" },
    { label: record.data ? recordTitle(record.data) : info.singular },
    { label: "Edit" },
  ];
  return (
    <ProductsShell tab="catalogue" crumbs={crumbs}>
      {!access.draft ? (
        <NoAccess what="drafting" />
      ) : record.isPending ? (
        <Loading />
      ) : record.error ? (
        <ErrorNotice error={record.error} className="mx-auto max-w-xl" />
      ) : record.data.status !== "draft" ? (
        <div className="glass mx-auto max-w-xl px-6 py-6">
          <p className="font-semibold text-ink">Only drafts can be edited.</p>
          <p className="mt-1">
            Records in review are frozen, and approved identity is never rewritten.
          </p>
          <Link
            to="/products/catalogue/$collection/$recordId"
            params={{ collection, recordId }}
            className="btn btn-outline mt-4"
          >
            Back to the record
          </Link>
        </div>
      ) : (
        <EditForm collection={collection} record={record.data} />
      )}
    </ProductsShell>
  );
}

function EditForm({ collection, record }: { collection: Collection; record: CatalogueRecord }) {
  const navigate = useNavigate();
  const replace = useReplaceDraft(collection, record.id);
  const [form, setForm] = useState(() => formFromRecord(record));
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const body = { ...toBody(collection, form), expected_version: record.version } as ReplaceBody;
    replace.mutate(body, {
      onSuccess: () =>
        void navigate({
          to: "/products/catalogue/$collection/$recordId",
          params: { collection, recordId: record.id },
        }),
    });
  };
  return (
    <FormFrame
      title={`Edit ${recordTitle(record)}`}
      subtitle={`Draft, version ${record.version}.`}
      collection={collection}
      form={form}
      setForm={setForm}
      error={replace.error}
      pending={replace.isPending}
      onSubmit={submit}
      submitLabel="Save changes"
      editing
      cancel={{ collection, recordId: record.id }}
    />
  );
}

function FormFrame({
  title,
  subtitle,
  collection,
  form,
  setForm,
  error,
  pending,
  onSubmit,
  submitLabel,
  editing,
  cancel,
}: {
  title: string;
  subtitle: string;
  collection: Collection;
  form: FormState;
  setForm: React.Dispatch<React.SetStateAction<FormState>>;
  error: ApiError | null;
  pending: boolean;
  onSubmit: (e: FormEvent) => void;
  submitLabel: string;
  editing: boolean;
  cancel?: { collection: Collection; recordId: string };
}) {
  const errors = error ? fieldErrors(error.fields) : {};
  return (
    <form
      onSubmit={onSubmit}
      noValidate
      className="glass mx-auto max-w-3xl px-5 py-6 sm:px-8 sm:py-8"
    >
      <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">{title}</h1>
      <p className="mt-1">{subtitle}</p>
      <div className="mt-6">
        <RecordFields
          collection={collection}
          form={form}
          setForm={setForm}
          errors={errors}
          editing={editing}
        />
      </div>
      {error && (
        <div className="mt-6 space-y-2">
          <ErrorNotice error={error} />
          {error.code === "VERSION_CONFLICT" && (
            <button
              type="button"
              className="btn btn-outline"
              onClick={() => window.location.reload()}
            >
              Reload the latest (your changes are lost)
            </button>
          )}
        </div>
      )}
      <div className="mt-8 flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
        {cancel ? (
          <Link
            to="/products/catalogue/$collection/$recordId"
            params={cancel}
            className="btn btn-outline"
          >
            Cancel
          </Link>
        ) : (
          <Link to="/products/catalogue" search={{ collection }} className="btn btn-outline">
            Cancel
          </Link>
        )}
        <button type="submit" className="btn btn-primary" disabled={pending}>
          {pending && <Spinner className="size-5" />} {submitLabel}
        </button>
      </div>
    </form>
  );
}
