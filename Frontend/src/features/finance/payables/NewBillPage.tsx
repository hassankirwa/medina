//! Finance → Bills → Enter a bill (design P2, first step; plan `finance` phase 4.2): choose the
//! supplier, tick its posted receipts not yet billed (one site per bill), and give the
//! supplier's invoice number, date and tax code. The lines arrive prefilled with what was
//! received at the received price; the match is done on the bill itself.

import { useNavigate } from "@tanstack/react-router";
import { FilePlus2 } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, SelectField, TextField, inputClass } from "../../../components/Form";
import { fieldErrors } from "../../../components/fieldErrors";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { useSuppliers } from "../../procurement/api";
import { orderNumber, receiptNumber } from "../../procurement/labels";
import { Loading, NoAccess } from "../../products/ProductsShell";
import { formatDate, localToday } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { useFinanceSettings } from "../settings/api";
import { useCreateBill, useUnbilledReceipts } from "./api";
import { BILL_ERROR, billAccess } from "./bills";

const DATE = /^\d{4}-\d{2}-\d{2}$/;

export function NewBillPage() {
  const access = billAccess(useCurrentMe());
  const navigate = useNavigate();
  const suppliers = useSuppliers({ limit: 200, active: true }, access.manage);
  const tax = useFinanceSettings("tax", access.manage);
  const [supplier, setSupplier] = useState("");
  const receipts = useUnbilledReceipts(supplier || null);
  const [picked, setPicked] = useState<string[]>([]);
  const [invoice, setInvoice] = useState("");
  const [billDate, setBillDate] = useState(localToday());
  const [dueDate, setDueDate] = useState("");
  const [taxCode, setTaxCode] = useState("");
  const [errors, setErrors] = useState<Record<string, string>>({});
  const create = useCreateBill();
  const key = useIdempotencyKey();

  const crumbs = [{ label: "Bills", to: "/finance/bills" }, { label: "Enter a bill" }];
  if (!access.manage)
    return (
      <FinanceShell tab="bills" crumbs={crumbs}>
        <NoAccess what="entering bills" />
      </FinanceShell>
    );

  const codes = (tax.data?.effective?.value.codes ?? []).filter(
    (c) => c.kind !== "withholding_vat",
  );
  const chosenTax = taxCode || codes.find((c) => c.kind === "vat_standard")?.code || "";
  const open = receipts.data ?? [];
  const site = open.find((r) => picked.includes(r.goods_receipt_id))?.branch_id;

  const submit = () => {
    const e: Record<string, string> = {};
    if (!supplier) e.supplier_id = "Choose the supplier.";
    if (picked.length === 0) e.receipt_ids = "Tick at least one receipt.";
    if (!invoice.trim()) e.supplier_invoice = "Type the supplier's invoice number.";
    if (!DATE.test(billDate)) e.bill_date = "A date such as 2026-12-08.";
    if (dueDate && !DATE.test(dueDate))
      e.due_date = "A date such as 2026-12-31, or leave it empty.";
    if (!chosenTax) e.tax_code = "Choose a tax code.";
    setErrors(e);
    if (Object.keys(e).length) return;
    create.mutate(
      {
        key: key.key(),
        supplier_id: supplier,
        receipt_ids: picked,
        tax_code: chosenTax,
        supplier_invoice: invoice.trim(),
        bill_date: billDate,
        due_date: dueDate || null,
      },
      {
        onSuccess: (bill) => {
          key.renew();
          void navigate({ to: "/finance/bills/$billId", params: { billId: bill.id } });
        },
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) key.renew();
          if (err.code === "VALIDATION_FAILED") setErrors(fieldErrors(err.fields));
        },
      },
    );
  };

  return (
    <FinanceShell tab="bills" crumbs={crumbs}>
      <div className="mx-auto flex max-w-4xl flex-col gap-5">
        <header>
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Enter a bill</h1>
          <p className="mt-1 text-ink-subtle">
            Choose the supplier and the goods receipts the invoice is for. Each line starts with
            what was received at the received price; you then correct it to the invoice.
          </p>
        </header>

        <section
          aria-labelledby="supplier-heading"
          className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
        >
          <h2 id="supplier-heading" className="text-xl font-bold">
            Supplier and receipts
          </h2>
          <SelectField
            label="Supplier"
            value={supplier}
            placeholder="Choose…"
            options={(suppliers.data?.items ?? []).map((s) => ({ value: s.id, label: s.name }))}
            onChange={(v) => {
              setSupplier(v);
              setPicked([]);
            }}
            error={errors.supplier_id}
          />
          {supplier &&
            (receipts.isPending ? (
              <Loading label="Loading receipts…" />
            ) : receipts.error ? (
              <ErrorNotice error={receipts.error} friendly={BILL_ERROR} />
            ) : open.length === 0 ? (
              <p>Every posted receipt of this supplier is already billed.</p>
            ) : (
              <fieldset className="flex flex-col gap-2">
                <legend className="mb-1 text-sm font-semibold text-ink">
                  Posted receipts not yet billed
                </legend>
                {errors.receipt_ids && (
                  <p role="alert" className="text-sm text-danger">
                    {errors.receipt_ids}
                  </p>
                )}
                {open.map((r) => {
                  const other = !!site && site !== r.branch_id;
                  return (
                    <label
                      key={r.goods_receipt_id}
                      className="flex items-start gap-3 rounded-control border border-line p-3"
                    >
                      <input
                        type="checkbox"
                        className="mt-1 size-5"
                        disabled={other}
                        checked={picked.includes(r.goods_receipt_id)}
                        onChange={(e) =>
                          setPicked(
                            e.target.checked
                              ? [...picked, r.goods_receipt_id]
                              : picked.filter((p) => p !== r.goods_receipt_id),
                          )
                        }
                      />
                      <span className="min-w-0">
                        <span className="font-semibold">{receiptNumber(r.receipt_number)}</span> for{" "}
                        {orderNumber(r.order_number)} · {r.branch_name} · received{" "}
                        {formatDate(r.received_on)} · delivery note {r.supplier_document}
                        <span className="block text-sm text-ink-subtle">
                          {r.lines
                            .map(
                              (l) =>
                                `${l.received_quantity} ${l.unit_code} ${l.sku_name}${l.receipt_price ? ` at ${amount(l.receipt_price)}` : ""}${l.bonus_quantity ? ` (+${l.bonus_quantity} free)` : ""}`,
                            )
                            .join("; ")}
                        </span>
                        {other && (
                          <span className="block text-sm text-ink-subtle">
                            Another site: enter a separate bill.
                          </span>
                        )}
                      </span>
                    </label>
                  );
                })}
              </fieldset>
            ))}
        </section>

        <section
          aria-labelledby="invoice-heading"
          className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
        >
          <h2 id="invoice-heading" className="text-xl font-bold">
            The supplier&apos;s invoice
          </h2>
          <div className="grid gap-4 sm:grid-cols-2">
            <TextField
              label="Invoice number"
              value={invoice}
              onChange={setInvoice}
              error={errors.supplier_invoice}
            />
            <SelectField
              label="Tax code for every line"
              value={chosenTax}
              placeholder={codes.length ? undefined : "No tax codes approved"}
              options={codes.map((c) => ({ value: c.code, label: `${c.code} · ${c.name}` }))}
              onChange={setTaxCode}
              error={errors.tax_code}
              hint="You can change it per line on the bill."
            />
            <Field label="Invoice date" error={errors.bill_date}>
              {(p) => (
                <input
                  {...p}
                  type="date"
                  className={inputClass}
                  value={billDate}
                  onChange={(e) => setBillDate(e.target.value)}
                />
              )}
            </Field>
            <Field
              label="Due date"
              error={errors.due_date}
              hint="Leave empty to use the supplier's payment terms."
            >
              {(p) => (
                <input
                  {...p}
                  type="date"
                  className={inputClass}
                  value={dueDate}
                  onChange={(e) => setDueDate(e.target.value)}
                />
              )}
            </Field>
          </div>
          <ErrorNotice
            error={create.error?.code === "VALIDATION_FAILED" ? null : create.error}
            friendly={BILL_ERROR}
          />
          <div className="flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
            <button
              type="button"
              className="btn btn-outline"
              onClick={() => void navigate({ to: "/finance/bills" })}
            >
              Cancel
            </button>
            <button
              type="button"
              className="btn btn-primary"
              disabled={create.isPending}
              onClick={submit}
            >
              {create.isPending ? (
                <Spinner className="size-5" />
              ) : (
                <FilePlus2 aria-hidden className="size-5" />
              )}
              Match the lines
            </button>
          </div>
        </section>
      </div>
    </FinanceShell>
  );
}
