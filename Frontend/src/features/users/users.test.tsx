import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";
import { server } from "../../test/setup";

// Everyone here is made up (src/mocks/users.ts).

function signInAs(persona: string, path = "/users") {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

const row = async (name: RegExp) => (await screen.findAllByRole("row", { name }))[0]!;

describe("users", () => {
  it("shows access and how each email went, and finds people", async () => {
    signInAs("superadmin", "/m/user-admin");
    expect(await screen.findByRole("heading", { level: 1, name: "Users" })).toBeVisible();
    expect(await row(/Synthetic Invited/)).toHaveTextContent(
      /Not signed in yet.*Invitation emailed/,
    );
    expect(await row(/Synthetic Bounced/)).toHaveTextContent(
      "Invitation not sent: the login server could not send the email",
    );
    expect(await row(/Neema Wambui/)).toHaveTextContent("All branches");

    await userEvent.type(screen.getByRole("searchbox"), "bounced@");
    expect(screen.queryByRole("row", { name: /Synthetic Invited/ })).toBeNull();
    expect(await row(/Synthetic Bounced/)).toBeVisible();
    await userEvent.clear(screen.getByRole("searchbox"));
    await userEvent.selectOptions(screen.getByLabelText("Status"), "Suspended");
    const suspended = await row(/Synthetic Suspended/);
    expect(within(suspended).queryByRole("button")).toBeNull();
  });

  it("resends an invitation and resets a password after asking", async () => {
    signInAs("superadmin");
    await userEvent.click(
      await screen.findByRole("button", { name: "Resend invitation: Synthetic Bounced" }),
    );
    let dialog = await screen.findByRole("dialog", { name: "Resend invitation?" });
    expect(dialog).toHaveTextContent("bounced@example.test");
    await userEvent.click(within(dialog).getByRole("button", { name: "Send the email" }));
    await waitFor(async () =>
      expect(await row(/Synthetic Bounced/)).toHaveTextContent("Invitation is being sent"),
    );
    expect(
      screen.getByRole("button", { name: "Resend invitation: Synthetic Bounced" }),
    ).toBeDisabled();

    await userEvent.click(screen.getByRole("button", { name: "Reset password: Amina Yusuf" }));
    dialog = await screen.findByRole("dialog", { name: "Reset password?" });
    expect(dialog).toHaveTextContent("You never see it");
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(await row(/Amina Yusuf/)).not.toHaveTextContent("Password link");
  });

  it("keeps the dialog open and says why when the email is refused", async () => {
    server.use(
      http.post("*/api/v1/users/:id/login-email", () =>
        HttpResponse.json(
          {
            code: "INVALID_STATE",
            message: "an email to this person is already on its way",
            request_id: "mock",
            details: { fields: [] },
          },
          { status: 409 },
        ),
      ),
    );
    signInAs("superadmin");
    await userEvent.click(
      await screen.findByRole("button", { name: "Reset password: Amina Yusuf" }),
    );
    const dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Send the email" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("already on its way");
  });

  it("lets a reader look but not send", async () => {
    signInAs("director");
    await row(/Synthetic Invited/);
    expect(screen.queryByRole("button", { name: /Reset password|invitation/i })).toBeNull();
    expect(screen.queryByRole("link", { name: "Import employees" })).toBeNull();
  });
});
