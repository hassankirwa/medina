import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

describe("product browser", () => {
  it("keeps catalogue management from readers", async () => {
    signInAs("director", "/products/catalogue");
    expect(
      await screen.findByRole("heading", { name: "No access to catalogue management" }),
    ).toBeVisible();
    expect(screen.queryByRole("navigation", { name: "Catalogue tools" })).toBeNull();
  });
});

describe("catalogue maker–checker", () => {
  it("drafts and submits an ingredient, then refuses the maker's own approval", async () => {
    // The head of main may approve catalogue records, but never their own.
    signInAs("headmain", "/products/catalogue/ingredients/new");
    await userEvent.type(await screen.findByLabelText("Name"), "Testocillin (synthetic)");
    await userEvent.click(screen.getByRole("button", { name: "Save draft" }));

    expect(
      await screen.findByRole("heading", { level: 1, name: "Testocillin (synthetic)" }),
    ).toBeVisible();
    expect(screen.getByText(/Draft: edit it until/)).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Submit for review" }));

    expect(await screen.findByText(/Waiting for someone else/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Approve" })).toBeDisabled();
    expect(screen.getByText(/You drafted, edited or submitted this record/)).toBeVisible();
  });

  it("lets the head of main approve from the review queue", async () => {
    signInAs("headmain", "/products/review");
    const waiting = await screen.findByRole("list", { name: /Waiting for you/ });
    await userEvent.click(within(waiting).getByRole("link", { name: /Cetirizine/ }));
    await userEvent.click(await screen.findByRole("button", { name: "Approve" }));
    expect(await screen.findByText(/Approved: in use/)).toBeVisible();
    // Their own submission is listed apart and can't be approved by them.
    signInAs("headmain", "/products/review");
    expect(await screen.findAllByRole("list", { name: /Your submissions/ })).not.toHaveLength(0);
  });

  it("needs a comment to reject, and sends the record back as a draft", async () => {
    signInAs("headmain", "/products/review");
    await userEvent.click(await screen.findByRole("link", { name: /Cetirizine/ }));
    await userEvent.click(await screen.findByRole("button", { name: "Reject" }));
    const dialog = await screen.findByRole("dialog", { name: "Reject this record" });
    const confirm = within(dialog).getByRole("button", { name: "Reject" });
    expect(confirm).toBeDisabled();
    await userEvent.type(
      within(dialog).getByLabelText(/Comment/),
      "Spelling differs from the leaflet",
    );
    await userEvent.click(confirm);
    expect(await screen.findByText(/Draft: edit it until/)).toBeVisible();
  });

  it("shows the API's field errors under the right field", async () => {
    signInAs("buyer", "/products/catalogue/formulations/new");
    await screen.findByRole("heading", { name: "New formulation" });
    await userEvent.type(screen.getByRole("combobox", { name: "Ingredient 1" }), "amox");
    await userEvent.click(await screen.findByRole("option", { name: /Amoxicillin \(synthetic\)/ }));
    await userEvent.type(screen.getByLabelText("Strength"), "five");
    await userEvent.click(screen.getByRole("button", { name: "Save draft" }));
    expect(await screen.findByText(/amount must be a plain decimal number/)).toBeVisible();
    expect(screen.getByLabelText("Strength")).toHaveAttribute("aria-invalid", "true");
  });

  it("answers a duplicate flag before approval", async () => {
    // Submitted by the head of main; another head of branch approves it.
    signInAs("head", "/products/catalogue?collection=brands");
    await userEvent.click(await screen.findByRole("link", { name: /Synthamol Plus/ }));
    expect(await screen.findByRole("heading", { name: "Possible duplicates" })).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Approve" }));
    expect(await screen.findByText(/open duplicate flag must be answered/)).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Not a duplicate" }));
    expect(await screen.findByText(/Answered: Not duplicate/)).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Approve" }));
    expect(await screen.findByText(/Approved: in use/)).toBeVisible();
  });

  it("filters the catalogue by status", async () => {
    signInAs("buyer", "/products/catalogue?collection=ingredients");
    const list = await screen.findByRole("list", { name: "Records" });
    await waitFor(() => expect(within(list).getAllByRole("link")).toHaveLength(4));
    await userEvent.click(screen.getByRole("radio", { name: "In review" }));
    await waitFor(() =>
      expect(
        within(screen.getByRole("list", { name: "Records" })).getAllByRole("link"),
      ).toHaveLength(2),
    );
  });
});

describe("record picker (search as you type)", () => {
  it("asks the server for matches from the start of a word, and picks with the keyboard", async () => {
    signInAs("buyer", "/products/catalogue/formulations/new");
    const box = await screen.findByRole("combobox", { name: "Ingredient 1" });
    await userEvent.type(box, "cet");
    const list = await screen.findByRole("listbox", { name: "Ingredient 1" });
    await waitFor(() =>
      expect(
        within(list)
          .getAllByRole("option")
          .map((o) => o.textContent),
      ).toEqual(["Cetirizine (synthetic)In review"]),
    );
    await userEvent.keyboard("{Enter}");
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(box).toHaveValue("Cetirizine (synthetic)");
    // Enter chose the option; it didn't submit the form.
    expect(screen.getByRole("heading", { name: "New formulation" })).toBeVisible();
  });

  it("says when nothing matches, and never matches the middle of a word", async () => {
    signInAs("buyer", "/products/catalogue/formulations/new");
    await userEvent.type(await screen.findByRole("combobox", { name: "Ingredient 1" }), "moxi");
    expect(await screen.findByText("Nothing starts with “moxi”.")).toBeVisible();
  });

  it("clears an optional choice", async () => {
    signInAs("buyer", "/products/catalogue/brands/new");
    const box = await screen.findByRole("combobox", { name: "Manufacturer" });
    await userEvent.type(box, "synth");
    await userEvent.click(await screen.findByRole("option", { name: /Synthetic Pharma Ltd/ }));
    expect(box).toHaveValue("Synthetic Pharma Ltd");
    await userEvent.click(screen.getByRole("button", { name: "Clear Manufacturer" }));
    expect(box).toHaveValue("");
  });
});
