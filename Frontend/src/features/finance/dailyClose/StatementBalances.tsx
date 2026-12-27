//! Month end: what each till and Gulf statement says the account held at the month's end,
//! against the ledger (plan `finance-revision` F5).

import { useState } from "react";
import { Dialog } from "../../../components/Dialog";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { TextField } from "../../../components/Form";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { Loading } from "../../products/ProductsShell";
import { amount } from "../finance";
import {
  BALANCE_STATE,
  DAY_ERROR,
  useRecordBalance,
  useStatementBalances,
  type StatementBalance,
} from "./api";
import { Area, Badge, Problem } from "./parts";
import { useProblems } from "./problems";

export function StatementBalances({ month, manage }: { month: string; manage: boolean }) {
  const list = useStatementBalances(month);
  const [row, setRow] = useState<StatementBalance | null>(null);
  return (
    <div>
      <h3 className="text-lg font-bold">Statement closing balances</h3>
      {list.isPending ? (
        <Loading />
      ) : list.error ? (
        <ErrorNotice error={list.error} friendly={DAY_ERROR} />
      ) : list.data.length === 0 ? (
        <p className="mt-1 text-sm text-ink-subtle">No till or Gulf account moved this month.</p>
      ) : (
        <ul className="mt-2 divide-y divide-line rounded-card border border-line bg-white text-sm">
          {list.data.map((b) => (
            <li
              key={b.journal_id}
              className="flex flex-wrap items-center justify-between gap-2 px-4 py-3"
            >
              <div>
                <p className="font-semibold">{b.journal_name}</p>
                <p className="text-ink-subtle">
                  Ledger KES {amount(b.ledger_balance)}
                  {b.closing_balance != null && ` · statement KES ${amount(b.closing_balance)}`}
                  {b.explanation && ` · ${b.explanation}`}
                </p>
              </div>
              <div className="flex items-center gap-2">
                <Badge of={BALANCE_STATE} value={b.state} />
                {manage && (
                  <button
                    type="button"
                    className="btn btn-outline"
                    aria-label={`Enter the closing balance of ${b.journal_name}`}
                    onClick={() => setRow(b)}
                  >
                    {b.closing_balance == null ? "Enter" : "Change"}
                  </button>
                )}
              </div>
            </li>
          ))}
        </ul>
      )}
      {row && <BalanceDialog row={row} month={month} onClose={() => setRow(null)} />}
    </div>
  );
}

function BalanceDialog({
  row,
  month,
  onClose,
}: {
  row: StatementBalance;
  month: string;
  onClose: () => void;
}) {
  const save = useRecordBalance();
  const idem = useIdempotencyKey();
  const [closing, setClosing] = useState(row.closing_balance ?? "");
  const [why, setWhy] = useState(row.explanation ?? "");
  const { fields } = useProblems(save.error);
  const typed = Number(closing.replace(/,/g, ""));
  const differs = closing.trim() !== "" && typed !== Number(row.ledger_balance);
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={row.journal_name}
      description={`The ledger has KES ${amount(row.ledger_balance)} at the end of the month.`}
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate(
            {
              body: {
                journal_id: row.journal_id,
                month,
                closing_balance: closing.replace(/,/g, "").trim(),
                explanation: differs ? why.trim() || null : null,
              },
              idem: idem.key(),
            },
            { onSuccess: onClose, onSettled: idem.renew },
          );
        }}
      >
        <TextField
          label="Closing balance on the statement, KES"
          value={closing}
          onChange={setClosing}
          inputMode="decimal"
          error={fields.closing_balance}
        />
        {differs && (
          <Area
            label="Why is it different?"
            value={why}
            onChange={setWhy}
            error={fields.explanation}
          />
        )}
        <Problem error={save.error} shown={["closing_balance", "explanation"]} />
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={save.isPending || !closing.trim() || (differs && !why.trim())}
          >
            Save
          </button>
        </div>
      </form>
    </Dialog>
  );
}
