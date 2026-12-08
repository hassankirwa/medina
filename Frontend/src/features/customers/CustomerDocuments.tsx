//! A customer's Documents tab (plan `customer-hub` H1): licence scans and signed agreements
//! kept with the customer. Staff who keep the customer upload PDF, JPEG or PNG files up to
//! 10 MiB; whoever reads customers downloads them; only the uploader or a super administrator
//! removes one.

import { Download, FileText, Trash2, Upload } from "lucide-react";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass, SelectField, TextField } from "../../components/Form";
import { formatDateTime } from "../products/labels";
import { Loading } from "../products/ProductsShell";
import type { Customer } from "./api";
import { DOCUMENT_KIND_LABEL, DOCUMENT_KINDS, MAX_DOCUMENT_BYTES, sizeLabel } from "./hub";
import {
  useCustomerDocuments,
  useDownloadDocument,
  useRemoveDocument,
  useUploadDocument,
  type CustomerDocument,
  type DocumentKind,
} from "./hubApi";

const DOCUMENT_ERROR: Record<string, string> = {
  DUPLICATE_DOCUMENT: "This customer already has this file.",
  PAYLOAD_TOO_LARGE: "The file is over 10 MB.",
};

export function CustomerDocuments({
  customer: c,
  canUpload,
}: {
  customer: Customer;
  canUpload: boolean;
}) {
  const docs = useCustomerDocuments(c.id);
  const download = useDownloadDocument(c.id);
  const [uploading, setUploading] = useState(false);
  const [removing, setRemoving] = useState<CustomerDocument | null>(null);
  const items = docs.data?.items ?? [];
  return (
    <section aria-labelledby="documents-title" className="glass px-5 py-5 sm:px-7">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <h2 id="documents-title" className="flex items-center gap-2 text-xl font-bold">
          <FileText aria-hidden className="size-5 text-brand-600" /> Documents
        </h2>
        {canUpload && (
          <button type="button" className="btn btn-outline" onClick={() => setUploading(true)}>
            <Upload aria-hidden className="size-4" /> Upload document
          </button>
        )}
      </div>
      {docs.isPending ? (
        <Loading />
      ) : docs.error ? (
        <ErrorNotice error={docs.error} />
      ) : items.length === 0 ? (
        <p className="text-sm text-ink-subtle">
          No documents yet. Keep the pharmacy licence and signed agreements here.
        </p>
      ) : (
        <ul aria-label="Documents" className="divide-y divide-line">
          {items.map((d) => (
            <li
              key={d.id}
              className="flex flex-col gap-2 py-3 sm:flex-row sm:items-center sm:justify-between"
            >
              <div className="min-w-0">
                <p className="font-semibold break-words text-ink">
                  {d.file_name}
                  <span className="chip ml-2 bg-brand-50 px-2 py-0.5 text-xs text-brand-700">
                    {DOCUMENT_KIND_LABEL[d.kind]}
                  </span>
                </p>
                <p className="text-sm text-ink-subtle">
                  {sizeLabel(d.size_bytes)} · {formatDateTime(d.uploaded_at)} ·{" "}
                  {d.uploaded_by_name ?? "another user"}
                </p>
                {d.note && <p className="text-sm italic">{d.note}</p>}
              </div>
              <div className="flex shrink-0 gap-2">
                <button
                  type="button"
                  className="btn btn-outline"
                  aria-label={`Download ${d.file_name}`}
                  disabled={download.isPending}
                  onClick={() => download.mutate(d)}
                >
                  <Download aria-hidden className="size-4" /> Download
                </button>
                {d.can_remove && (
                  <button
                    type="button"
                    className="btn btn-ghost text-danger"
                    aria-label={`Remove ${d.file_name}`}
                    onClick={() => setRemoving(d)}
                  >
                    <Trash2 aria-hidden className="size-4" />
                  </button>
                )}
              </div>
            </li>
          ))}
        </ul>
      )}
      <ErrorNotice error={download.error} />
      {uploading && <UploadDialog customer={c} onClose={() => setUploading(false)} />}
      {removing && (
        <RemoveDialog customerId={c.id} document={removing} onClose={() => setRemoving(null)} />
      )}
    </section>
  );
}

function UploadDialog({ customer: c, onClose }: { customer: Customer; onClose: () => void }) {
  const upload = useUploadDocument(c.id);
  const [file, setFile] = useState<File | null>(null);
  const [kind, setKind] = useState<DocumentKind>("licence");
  const [note, setNote] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const fileError =
    problem ?? upload.error?.fields.find((f) => f.field === "file")?.message ?? undefined;
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Upload document"
      description={`${c.name}: a PDF, JPEG or PNG file up to 10 MB.`}
    >
      <form
        className="space-y-4"
        onSubmit={(e) => {
          e.preventDefault();
          if (!file) {
            setProblem("Choose a file.");
            return;
          }
          if (file.size > MAX_DOCUMENT_BYTES) {
            setProblem("The file is over 10 MB.");
            return;
          }
          upload.mutate({ file, kind, note }, { onSuccess: onClose });
        }}
      >
        <Field label="File" error={fileError}>
          {(p) => (
            <input
              {...p}
              type="file"
              accept="application/pdf,image/jpeg,image/png,.pdf,.jpg,.jpeg,.png"
              className={inputClass}
              onChange={(e) => {
                setFile(e.target.files?.[0] ?? null);
                setProblem(null);
              }}
            />
          )}
        </Field>
        <SelectField
          label="Kind"
          value={kind}
          options={DOCUMENT_KINDS.map((k) => ({ value: k, label: DOCUMENT_KIND_LABEL[k] }))}
          onChange={(v) => setKind(v as DocumentKind)}
        />
        <TextField label="Note (optional)" value={note} onChange={setNote} />
        {!fileError && <ErrorNotice error={upload.error} friendly={DOCUMENT_ERROR} />}
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={upload.isPending}>
            {upload.isPending ? "Uploading…" : "Upload"}
          </button>
        </div>
      </form>
    </Dialog>
  );
}

function RemoveDialog({
  customerId,
  document: d,
  onClose,
}: {
  customerId: string;
  document: CustomerDocument;
  onClose: () => void;
}) {
  const remove = useRemoveDocument(customerId);
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`Remove ${d.file_name}?`}
      description="The customer's history keeps a record that it was removed."
    >
      <div className="space-y-4">
        <ErrorNotice error={remove.error} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button
            type="button"
            className="btn btn-danger-outline"
            disabled={remove.isPending}
            onClick={() => remove.mutate(d.id, { onSuccess: onClose })}
          >
            {remove.isPending ? "Removing…" : "Remove document"}
          </button>
        </div>
      </div>
    </Dialog>
  );
}
