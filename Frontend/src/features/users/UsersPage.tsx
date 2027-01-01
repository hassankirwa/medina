//! User Administration → Users (/users): who has access, in which roles and branches, whether
//! they have signed in, and a button to email them a link to choose a password. No design
//! exists for this screen yet (FRONTEND_PLAN A.15): it follows the customer list. Changing
//! access and suspending have an API but no screen.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { FileUp, KeyRound, Mail, Search, UserCog } from "lucide-react";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { inputClass } from "../../components/Form";
import { AppShell } from "../../layout/AppShell";
import { useIsPhone } from "../../lib/useMediaQuery";
import { effectivePermissions } from "../me/access";
import { useCurrentMe } from "../me/MeContext";
import { Loading, NoAccess } from "../products/ProductsShell";
import { useMembers, useRoles, useSendLoginEmail, type Member } from "./usersApi";

const SEND_ERRORS = {
  LOGIN_EMAIL_NOT_SET_UP: "Medina can't send login emails here yet. Ask whoever runs the server.",
};

const day = (iso: string) =>
  new Date(iso).toLocaleString("en-GB", {
    day: "numeric",
    month: "short",
    hour: "2-digit",
    minute: "2-digit",
  });

type Access = "suspended" | "invited" | "active";
const access = (m: Member): Access =>
  m.membership_status === "suspended" || m.user_status === "disabled"
    ? "suspended"
    : m.linked
      ? "active"
      : "invited";

const ACCESS: Record<Access, { label: string; tone: string }> = {
  active: { label: "Active", tone: "bg-success-50 text-success" },
  invited: { label: "Not signed in yet", tone: "bg-warning-50 text-warning" },
  suspended: { label: "Suspended", tone: "bg-danger-50 text-danger" },
};

/** What happened to the newest email, in words. */
function emailWords(m: Member): string | null {
  const e = m.login_email;
  if (!e) return null;
  const what = e.purpose === "invitation" ? "Invitation" : "Password link";
  if (e.status === "pending") return `${what} is being sent…`;
  if (e.status === "sent") return `${what} emailed ${day(e.finished_at ?? e.requested_at)}`;
  return `${what} not sent: ${e.error ?? "unknown reason"}`;
}

export function UsersPage() {
  const perms = effectivePermissions(useCurrentMe());
  const may = perms.has("identity.user.read");
  const manages = perms.has("identity.user.manage");
  const members = useMembers(may);
  const roles = useRoles(may);
  const [q, setQ] = useState("");
  const [show, setShow] = useState<Access | "">("");
  const [asked, setAsked] = useState<{ member: Member; key: string } | null>(null);
  const phone = useIsPhone();

  const roleNames = new Map(roles.data?.map((r) => [r.code, r.name]));
  const words = q.trim().toLowerCase();
  const all = members.data?.items ?? [];
  const items = all
    .filter(
      (m) =>
        (!show || access(m) === show) &&
        (!words || `${m.display_name} ${m.email}`.toLowerCase().includes(words)),
    )
    .sort((a, b) => a.display_name.localeCompare(b.display_name));
  const emails = members.data?.emails ?? false;
  const row = {
    roleNames,
    ask:
      manages && emails
        ? (member: Member) => setAsked({ member, key: crypto.randomUUID() })
        : undefined,
  };

  return (
    <AppShell crumbs={[{ label: "Workspace", to: "/workspace" }, { label: "User Administration" }]}>
      {may ? (
        <div className="mx-auto max-w-6xl space-y-5">
          <header className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
            <div className="min-w-0">
              <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Users</h1>
              <p className="mt-1">Who can use Medina, in which roles and at which branches.</p>
            </div>
            {manages && (
              <Link to="/users/import" className="btn btn-primary">
                <FileUp aria-hidden className="size-4" /> Import employees
              </Link>
            )}
          </header>

          <form
            role="search"
            className="flex flex-col gap-3 sm:flex-row"
            onSubmit={(e) => e.preventDefault()}
          >
            <label className="relative min-w-0 flex-1">
              <span className="sr-only">Search by name or email</span>
              <Search
                aria-hidden
                className="pointer-events-none absolute top-1/2 left-3 size-5 -translate-y-1/2 text-ink-subtle"
              />
              <input
                type="search"
                className={clsx(inputClass, "pl-10")}
                placeholder="Name or email"
                value={q}
                onChange={(e) => setQ(e.target.value)}
              />
            </label>
            <select
              aria-label="Status"
              className="min-h-11 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200"
              value={show}
              onChange={(e) => setShow(e.target.value as Access | "")}
            >
              <option value="">Everyone</option>
              {(Object.keys(ACCESS) as Access[]).map((a) => (
                <option key={a} value={a}>
                  {ACCESS[a].label}
                </option>
              ))}
            </select>
          </form>

          {manages && members.data && !emails && (
            <p className="rounded-control bg-warning-50 px-4 py-3 text-sm text-warning">
              Sending login emails is not set up here, so nobody is emailed when they are invited.
            </p>
          )}

          <section aria-labelledby="users-heading" className="glass px-5 py-5 sm:px-7">
            <h2 id="users-heading" className="flex items-center gap-2 text-xl font-bold">
              <UserCog aria-hidden className="size-5 text-brand-600" /> People
            </h2>
            {members.isPending ? (
              <Loading />
            ) : members.error ? (
              <ErrorNotice error={members.error} className="mt-3" />
            ) : items.length === 0 ? (
              <p className="mt-3">Nobody matches.</p>
            ) : (
              <>
                {phone ? (
                  <UserCards items={items} {...row} />
                ) : (
                  <UserTable items={items} {...row} />
                )}
                <p className="mt-3 text-sm text-ink-subtle">
                  {items.length} of {all.length} {all.length === 1 ? "person" : "people"}
                </p>
              </>
            )}
          </section>
          {asked && (
            <SendDialog
              key={asked.key}
              member={asked.member}
              intent={asked.key}
              close={() => setAsked(null)}
            />
          )}
        </div>
      ) : (
        <NoAccess what="User Administration" />
      )}
    </AppShell>
  );
}

interface RowsProps {
  items: Member[];
  roleNames: Map<string, string>;
  /** Opens the confirmation; absent when this person can't send emails. */
  ask?: (m: Member) => void;
}

function UserTable({ items, roleNames, ask }: RowsProps) {
  return (
    <div className="mt-3 overflow-x-auto">
      <table className="w-full min-w-[52rem] text-left">
        <thead className="border-b border-line text-sm text-ink-subtle">
          <tr>
            <th className="py-2 pr-4 font-semibold">Person</th>
            <th className="py-2 pr-4 font-semibold">Role</th>
            <th className="py-2 pr-4 font-semibold">Branches</th>
            <th className="py-2 pr-4 font-semibold">Status</th>
            {ask && (
              <th className="py-2 font-semibold">
                <span className="sr-only">Actions</span>
              </th>
            )}
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {items.map((m) => (
            <tr key={m.user_id} className="align-top">
              <td className="py-3 pr-4">
                <span className="block font-semibold text-ink">{m.display_name}</span>
                <span className="block text-sm text-ink-subtle">{m.email}</span>
              </td>
              <td className="py-3 pr-4">
                <Roles m={m} names={roleNames} />
              </td>
              <td className="py-3 pr-4">
                <Branches m={m} />
              </td>
              <td className="py-3 pr-4">
                <Status m={m} />
              </td>
              {ask && (
                <td className="py-3 text-right">
                  <SendButton m={m} ask={ask} />
                </td>
              )}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function UserCards({ items, roleNames, ask }: RowsProps) {
  return (
    <ul className="mt-3 space-y-3">
      {items.map((m) => (
        <li key={m.user_id} className="rounded-2xl border border-line bg-white/70 px-4 py-3">
          <p className="font-semibold text-ink">{m.display_name}</p>
          <p className="text-sm break-all text-ink-subtle">{m.email}</p>
          <p className="mt-1 text-sm">
            <Roles m={m} names={roleNames} /> · <Branches m={m} />
          </p>
          <div className="mt-2">
            <Status m={m} />
          </div>
          {ask && (
            <div className="mt-3">
              <SendButton m={m} ask={ask} />
            </div>
          )}
        </li>
      ))}
    </ul>
  );
}

function Roles({ m, names }: { m: Member; names: Map<string, string> }) {
  return <span>{m.roles.map((r) => names.get(r) ?? r).join(", ") || "No role"}</span>;
}

function Branches({ m }: { m: Member }) {
  const known = new Map(useCurrentMe().branches.map((b) => [b.branch.id, b.branch.name]));
  if (m.all_branches) return <span>All branches</span>;
  const named = m.branch_ids.map((id) => known.get(id)).filter((n) => n !== undefined);
  // A branch outside the reader's own scope has no name here.
  const others = m.branch_ids.length - named.length;
  return (
    <span>
      {[...named, ...(others ? [`${others} other${others === 1 ? "" : "s"}`] : [])].join(", ") ||
        "No branch"}
    </span>
  );
}

function Status({ m }: { m: Member }) {
  const a = ACCESS[access(m)];
  const email = emailWords(m);
  return (
    <>
      <span className={clsx("chip px-2.5 py-0.5 text-xs", a.tone)}>{a.label}</span>
      {email && (
        <span
          className={clsx(
            "mt-1 block text-sm",
            m.login_email?.status === "failed" ? "text-danger" : "text-ink-subtle",
          )}
        >
          {email}
        </span>
      )}
    </>
  );
}

const sendLabel = (m: Member) =>
  m.linked ? "Reset password" : m.login_email ? "Resend invitation" : "Send invitation";

function SendButton({ m, ask }: { m: Member; ask: (m: Member) => void }) {
  if (access(m) === "suspended") return null;
  const Icon = m.linked ? KeyRound : Mail;
  return (
    <button
      type="button"
      className="btn btn-outline whitespace-nowrap"
      aria-label={`${sendLabel(m)}: ${m.display_name}`}
      disabled={m.login_email?.status === "pending"}
      onClick={() => ask(m)}
    >
      <Icon aria-hidden className="size-4" /> {sendLabel(m)}
    </button>
  );
}

function SendDialog({
  member,
  intent,
  close,
}: {
  member: Member;
  intent: string;
  close: () => void;
}) {
  const send = useSendLoginEmail();
  return (
    <Dialog
      open
      onOpenChange={(open) => !open && close()}
      title={`${sendLabel(member)}?`}
      description={`We email ${member.display_name} a link to choose ${
        member.linked ? "a new" : "a"
      } password. You never see it.`}
    >
      <p className="font-semibold break-all text-ink">{member.email}</p>
      <p className="mt-2 text-sm text-ink-subtle">
        {member.linked
          ? "The link works for 1 day. Their current password keeps working until they choose a new one."
          : "The link works for 3 days."}
      </p>
      <ErrorNotice error={send.error} className="mt-4" friendly={SEND_ERRORS} />
      <div className="mt-6 flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
        <button type="button" className="btn btn-outline" onClick={close}>
          Cancel
        </button>
        <button
          type="button"
          className="btn btn-primary"
          disabled={send.isPending}
          onClick={() => send.mutate({ id: member.user_id, key: intent }, { onSuccess: close })}
        >
          {send.isPending ? "Sending…" : "Send the email"}
        </button>
      </div>
    </Dialog>
  );
}
