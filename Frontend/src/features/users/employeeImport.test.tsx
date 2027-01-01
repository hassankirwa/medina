import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";

// Everyone in the file is made up. agent.a@medina.test is a demo user with access.

const FILE = [
  "Full name,Email,Phone,Department,Job title,Branch,Role in the system,Joining the January training?,,Role (guide)",
  "EXAMPLE: Jane Example,jane@example.test,,,,Nairobi HQ,Telesales agent,Yes,,Director",
  "Synthetic Clerk,clerk@example.test,,Sales,Clerk,Nairobi HQ,Sales clerk,Yes,,",
  "Synthetic Director,director@example.test,,,,All branches,Director,No,,",
  "Synthetic Finance,finance@example.test,,,,Nairobi HQ,Finance officer,No,,",
  "Synthetic Cleaner,,,,,Nairobi HQ,Does not use the system,No,,",
  "Synthetic Lost,lost@example.test,,,,Atlantis,Sales clerk,Yes,,",
].join("\n");

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

async function check(name: string) {
  await userEvent.upload(
    await screen.findByLabelText("Employee list file"),
    new File([FILE], name, { type: "text/csv" }),
  );
  await userEvent.click(screen.getByRole("button", { name: "Check file" }));
  await screen.findByRole("heading", { level: 2, name });
}

describe("employee import", () => {
  it("invites the ready rows and only the wide access that was ticked", async () => {
    signInAs("superadmin", "/m/user-admin");
    await userEvent.click(await screen.findByRole("link", { name: "Import employees" }));
    await check("people.csv");

    expect(screen.getByRole("listitem", { name: /Row 2/ })).toHaveTextContent("example row");
    expect(screen.getByRole("listitem", { name: /Row 6/ })).toHaveTextContent(
      "Left out: does not use the system",
    );
    expect(screen.getByRole("listitem", { name: /Row 7/ })).toHaveTextContent("Atlantis");
    const director = screen.getByRole("listitem", { name: /Row 4/ });
    expect(director).toHaveTextContent("Director reaches the whole company");
    expect(director).toHaveTextContent("every branch, including ones opened later");

    // The training filter narrows what is shown, not what is invited.
    const training = screen.getByLabelText("Joining the January training (3)");
    await userEvent.click(training);
    expect(screen.queryByRole("listitem", { name: /Row 4/ })).toBeNull();
    expect(screen.getByRole("button", { name: "Invite 1 person" })).toBeEnabled();
    await userEvent.click(training);

    await userEvent.click(
      within(screen.getByRole("listitem", { name: /Row 4/ })).getByLabelText(
        "This is right: invite",
      ),
    );
    await userEvent.click(screen.getByRole("button", { name: "Invite 2 people" }));
    expect(await screen.findByText("2 people invited, 4 rows left out.")).toBeVisible();
    expect(screen.getByRole("listitem", { name: /Row 5/ })).toHaveTextContent(
      "not confirmed: Finance officer reaches the whole company",
    );

    await check("again.csv");
    expect(screen.getByRole("listitem", { name: /Row 3/ })).toHaveTextContent(
      "Synthetic Clerk already has access; it is not changed",
    );
  }, 20_000);

  it("is only for those who manage users", async () => {
    // A director reads User Administration, but invites nobody.
    const view = signInAs("director", "/m/user-admin");
    expect(await screen.findByRole("heading", { level: 1, name: "Users" })).toBeVisible();
    expect(screen.queryByRole("link", { name: "Import employees" })).toBeNull();
    view.unmount();
    signInAs("head", "/users/import");
    await waitFor(() =>
      expect(screen.getByRole("heading", { name: "No access to Employee import" })).toBeVisible(),
    );
    expect(screen.queryByLabelText("Employee list file")).toBeNull();
  });
});
