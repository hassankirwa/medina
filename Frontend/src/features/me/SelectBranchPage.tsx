import { useNavigate } from "@tanstack/react-router";
import { safeReturnTo } from "../../auth/session";
import { AuthLayout } from "../../layout/AuthLayout";
import { BranchList } from "./BranchList";
import { useSelectWorkingBranch } from "./api";
import { useCurrentMe } from "./MeContext";
import { selectableBranches } from "./access";

/** After sign-in, a user with several branches picks where they're working (`PUT /me/working-branch`). */
export function SelectBranchPage({ redirect }: { redirect?: string }) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const select = useSelectWorkingBranch();

  return (
    <AuthLayout>
      <div className="text-center">
        <h1 className="text-2xl font-extrabold tracking-tight sm:text-[1.75rem]">
          Where are you working today?
        </h1>
        <p className="mt-1">
          Hi {me.display_name.split(" ")[0]}. Stock, orders and approvals follow the branch you
          choose. You can switch at any time.
        </p>
      </div>
      <div className="mt-6">
        <BranchList
          branches={selectableBranches(me)}
          selectedId={me.working_branch_id}
          pendingId={select.isPending ? (select.variables ?? null) : null}
          onSelect={(id) =>
            select.mutate(id, {
              onSuccess: () => void navigate({ to: safeReturnTo(redirect), replace: true }),
            })
          }
        />
      </div>
      {select.error && (
        <p role="alert" className="mt-4 rounded-control bg-danger-50 px-4 py-3 text-sm text-danger">
          {select.error.message}
        </p>
      )}
    </AuthLayout>
  );
}
