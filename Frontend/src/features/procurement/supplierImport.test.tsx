import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";
import { personas } from "../../mocks/personas";
import { procurementAccess } from "./access";

// Every supplier here is made up. Seeded: SUP-SYN1 Synthetic Supplies Ltd.

const HEADER =
  "Supplier code,Supplier name,Contact person,Contact's job,Phone,Email,Days to pay,Still buying from them?";
const FILE = [
  HEADER,
  "EXAMPLE,Example Supplier Ltd,John Example,,,,90,Yes",
  "SYN-20,Synthetic Twenty,A Person,,0700 000 301,,30,Yes",
  ",Synthetic Without Code,,,,,,No",
  "SUP-SYN1,Another Name,,,,,,",
  "SYN-21,Synthetic Supplies,,,,,,",
  "SYN-22,Synthetic Late Payer,,,,,soon,",
].join("\n");

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

async function check(name: string) {
  await userEvent.upload(
    await screen.findByLabelText("Supplier list file"),
    new File([FILE], name, { type: "text/csv" }),
  );
  await userEvent.click(screen.getByRole("button", { name: "Check file" }));
  await screen.findByRole("heading", { level: 2, name });
}

describe("supplier import", () => {
  it("checks a list, confirms a duplicate and applies it once", async () => {
    signInAs("superadmin", "/procurement/suppliers");
    await userEvent.click(await screen.findByRole("link", { name: "Import" }));
    expect(
      await screen.findByRole("heading", { level: 1, name: "Import suppliers" }),
    ).toBeVisible();
    await check("suppliers.csv");

    const example = screen.getByRole("listitem", { name: /Row 2: Example Supplier/ });
    expect(example).toHaveTextContent("this is the example row");
    const known = screen.getByRole("listitem", { name: /Row 5/ });
    expect(known).toHaveTextContent("Code SUP-SYN1 is already Synthetic Supplies Ltd");
    const twin = screen.getByRole("listitem", { name: /Row 6/ });
    expect(within(twin).getByRole("link", { name: /SUP-SYN1/ })).toBeVisible();
    expect(screen.getByRole("listitem", { name: /Row 7/ })).toHaveTextContent("number of days");

    expect(screen.getByRole("button", { name: "Create 2 suppliers" })).toBeEnabled();
    await userEvent.click(within(twin).getByLabelText("A different supplier: create it"));
    await userEvent.click(screen.getByRole("button", { name: "Create 3 suppliers" }));
    expect(await screen.findByText("3 suppliers created, 3 rows left out.")).toBeVisible();
    expect(screen.getByRole("link", { name: "Created SUP-0001" })).toBeVisible();

    // The same file again: codes are known, the row without one is caught by its name, and
    // forcing it is refused.
    await check("again.csv");
    expect(screen.getByRole("button", { name: "Already in Medina 3" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Create 0 suppliers" })).toBeDisabled();
    await userEvent.click(screen.getByLabelText("A different supplier: create it"));
    await userEvent.click(screen.getByRole("button", { name: "Create 1 supplier" }));
    expect(await screen.findByText(/This file was already imported/)).toBeVisible();
  }, 20_000);

  it("lets the buyer check a file but not apply it", async () => {
    signInAs("buyer", "/procurement/suppliers/import");
    await check("suppliers.csv");
    expect(screen.getByText("Someone with import approval applies this check.")).toBeVisible();
    expect(screen.queryByRole("button", { name: /^Create/ })).toBeNull();
    expect(screen.queryByLabelText(/A different supplier/)).toBeNull();
  });

  it("opens for an approver without Procurement, and for nobody else", async () => {
    const view = signInAs("head", "/procurement/suppliers/import");
    expect(await screen.findByRole("heading", { name: "Past imports" })).toBeVisible();
    expect(screen.queryByLabelText("Supplier list file")).toBeNull();
    view.unmount();
    signInAs("finance", "/procurement/suppliers/import");
    await waitFor(() =>
      expect(screen.getByRole("heading", { name: "No access to Supplier import" })).toBeVisible(),
    );
  });

  it("follows the import permissions", () => {
    const access = (id: string) => {
      const me = personas.find((p) => p.id === id)!.me;
      if ("error" in me) throw new Error("not provisioned");
      const { importStage, importApply } = procurementAccess(me);
      return [importStage, importApply];
    };
    expect(access("buyer")).toEqual([true, false]);
    // A head stages other files, but does not keep suppliers.
    expect(access("head")).toEqual([false, true]);
    expect(access("superadmin")).toEqual([true, true]);
    expect(access("agent")).toEqual([false, false]);
  });
});
