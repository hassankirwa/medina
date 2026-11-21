import * as Menu from "@radix-ui/react-dropdown-menu";
import { ChevronDown, LogOut } from "lucide-react";
import { useAuth } from "../../auth/useAuth";
import { useCurrentMe } from "./MeContext";
import { initials, roleLabel, rolesLabel } from "./access";

/** Avatar, name and role; opens account details and sign-out. */
export function UserMenu() {
  const me = useCurrentMe();
  const { signOut } = useAuth();

  return (
    <Menu.Root>
      <Menu.Trigger
        className="flex min-h-11 items-center gap-3 rounded-full pr-1 text-left lg:pr-2"
        aria-label={`Account: ${me.display_name}`}
      >
        <span className="grid size-11 shrink-0 place-items-center rounded-full bg-gradient-to-b from-brand-500 to-brand-700 font-bold text-white">
          {initials(me.display_name)}
        </span>
        <span className="hidden min-w-0 lg:block">
          <span className="block truncate font-bold text-ink">{me.display_name}</span>
          <span className="block truncate text-sm">{rolesLabel(me)}</span>
        </span>
        <ChevronDown aria-hidden className="hidden size-4 lg:block" />
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content
          align="end"
          sideOffset={8}
          className="z-50 w-72 rounded-2xl border border-line bg-white p-2 shadow-card"
        >
          <div className="px-3 py-2">
            <p className="font-bold text-ink">{me.display_name}</p>
            <p className="truncate text-sm">{me.email}</p>
            <p className="mt-2 text-xs text-ink-subtle">{me.organization.name}</p>
            <ul className="mt-2 flex flex-wrap gap-1.5">
              {me.roles.map((r) => (
                <li key={r} className="chip bg-brand-50 px-2.5 py-0.5 text-xs text-brand-700">
                  {roleLabel(r)}
                </li>
              ))}
            </ul>
          </div>
          <Menu.Separator className="my-1 h-px bg-line" />
          <Menu.Item
            onSelect={() => void signOut()}
            className="flex min-h-11 cursor-pointer items-center gap-3 rounded-xl px-3 font-semibold text-danger outline-none data-[highlighted]:bg-danger-50"
          >
            <LogOut aria-hidden className="size-5" /> Sign out
          </Menu.Item>
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  );
}
