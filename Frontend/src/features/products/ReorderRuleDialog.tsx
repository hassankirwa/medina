//! Set or remove one SKU's reorder level and maximum at one branch. Whole base
//! units only; one Idempotency-Key per intent; `expected_version` guards edits.

import { useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { TextField } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { fieldErrors } from "../../components/fieldErrors";
import { useIdempotencyKey } from "../../lib/idempotency";
import { formatQty } from "./labels";
import { useRemoveReorderRule, useSetReorderRule, type BranchStock } from "./stockApi";
import { parseWholeUnits } from "./stockLabels";

export function ReorderRuleDialog({
  open,
  onOpenChange,
  skuId,
  skuLabel,
  baseUnit,
  row,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  skuId: string;
  skuLabel: string;
  baseUnit: string;
  row: BranchStock;
}) {
  const rule = row.reorder_rule ?? null;
  const [reorderAt, setReorderAt] = useState(rule ? String(rule.reorder_at) : "");
  const [max, setMax] = useState(rule ? String(rule.max) : "");
  const [local, setLocal] = useState<Record<string, string>>({});
  const save = useSetReorderRule(skuId, row.branch_id);
  const remove = useRemoveReorderRule(skuId, row.branch_id);
  const saveKey = useIdempotencyKey();
  const removeKey = useIdempotencyKey();
  const busy = save.isPending || remove.isPending;
  const apiFields = save.error instanceof ApiError ? fieldErrors(save.error.fields) : {};
  const errors = { ...apiFields, ...local };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const at = parseWholeUnits(reorderAt);
    const top = parseWholeUnits(max);
    const next: Record<string, string> = {};
    if (at == null) next.reorder_at = "Enter a whole number of base units, 0 or more.";
    if (top == null) next.max = "Enter a whole number of base units.";
    else if (at != null && top <= at) next.max = "The maximum must be above the reorder level.";
    setLocal(next);
    if (at == null || top == null || Object.keys(next).length > 0) return;
    save.mutate(
      {
        body: { expected_version: rule?.version ?? 0, reorder_at: at, max: top },
        key: saveKey.key(),
      },
      {
        onSuccess: () => {
          saveKey.renew();
          onOpenChange(false);
        },
        onError: (err) => err.status >= 400 && err.status < 500 && saveKey.renew(),
      },
    );
  };

  const onRemove = () => {
    if (!rule) return;
    remove.mutate(
      { expectedVersion: rule.version, key: removeKey.key() },
      {
        onSuccess: () => {
          removeKey.renew();
          onOpenChange(false);
        },
        onError: (err) => err.status >= 400 && err.status < 500 && removeKey.renew(),
      },
    );
  };

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={`Reorder rule · ${row.branch_name}`}
      description={`${skuLabel}. Levels are in ${baseUnit}; ${formatQty(row.quantities.usable)} can be sold there now.`}
    >
      <form onSubmit={submit} className="flex flex-col gap-4" noValidate>
        <div className="grid gap-4 sm:grid-cols-2">
          <TextField
            label={`Reorder at (${baseUnit})`}
            value={reorderAt}
            onChange={setReorderAt}
            inputMode="numeric"
            hint="Sellable stock at or below this is low."
            error={errors.reorder_at}
            required
          />
          <TextField
            label={`Maximum (${baseUnit})`}
            value={max}
            onChange={setMax}
            inputMode="numeric"
            hint="The most to hold; above the reorder level."
            error={errors.max}
            required
          />
        </div>
        {save.error && save.error.code !== "VALIDATION_FAILED" && (
          <ErrorNotice error={save.error} />
        )}
        {remove.error && <ErrorNotice error={remove.error} />}
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-between">
          {rule ? (
            <button
              type="button"
              className="btn btn-danger-outline"
              disabled={busy}
              onClick={onRemove}
            >
              {remove.isPending && <Spinner className="size-4" />} Remove rule
            </button>
          ) : (
            <span />
          )}
          <button type="submit" className="btn btn-primary" disabled={busy}>
            {save.isPending && <Spinner className="size-4" />} Save rule
          </button>
        </div>
      </form>
    </Dialog>
  );
}
