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
  it("searches approved products and shows stock at the working branch", async () => {
    signInAs("director", "/products?q=amox");
    const results = await screen.findByRole("region", { name: "Search results" });
    expect(
      within(results).getByRole("heading", { name: /Amoxicillin \(synthetic\) 500 mg capsule/ }),
    ).toBeVisible();
    expect(within(results).getByText(/stock at/)).toHaveTextContent("Nairobi HQ");
    expect(within(results).getAllByText("1,200")).toHaveLength(2); // product total and its SKU
    expect(within(results).getByText("Starts with: name")).toBeVisible();
  });

  it("opens the product page with packs, units, barcodes and stock by batch", async () => {
    signInAs("director", "/products?q=amox");
    await userEvent.click(
      await screen.findByRole("link", { name: /Amoxicillin \(synthetic\) 500 mg capsule/ }),
    );
    expect(
      await screen.findByRole("heading", {
        level: 1,
        name: /Amoxicillin \(synthetic\) 500 mg capsule/,
      }),
    ).toBeVisible();
    expect(await screen.findByText("4006381333931")).toBeVisible();
    expect(screen.getByText(/1 pack/)).toBeVisible();
    const table = await screen.findByRole("table", { name: "Stock by location and batch" });
    expect(within(table).getByText("SYN-LOT-1")).toBeVisible();
    expect(within(table).getByText("Quarantine")).toBeVisible();
  });

  it("explains a search that finds nothing", async () => {
    signInAs("director", "/products?q=zzzz");
    expect(await screen.findByText("No approved product matches")).toBeVisible();
  });

  it("keeps catalogue management from readers", async () => {
    signInAs("head", "/products/catalogue");
    expect(
      await screen.findByRole("heading", { name: "No access to catalogue management" }),
    ).toBeVisible();
    // A head of branch keeps the Adjustments tab, but no catalogue management.
    expect(screen.queryByRole("link", { name: "Catalogue" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Review queue" })).toBeNull();
  });
});

describe("catalogue maker–checker", () => {
  it("drafts and submits an ingredient, then refuses the maker's own approval", async () => {
    signInAs("steward", "/products/catalogue/ingredients/new");
    await userEvent.type(await screen.findByLabelText("Name"), "Testocillin (synthetic)");
    await userEvent.click(screen.getByRole("button", { name: "Save draft" }));

    expect(
      await screen.findByRole("heading", { level: 1, name: "Testocillin (synthetic)" }),
    ).toBeVisible();
    expect(screen.getByText(/Draft: edit it until/)).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Submit for review" }));

    expect(await screen.findByText(/Waiting for another steward/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Approve" })).toBeDisabled();
    expect(screen.getByText(/You drafted, edited or submitted this record/)).toBeVisible();
  });

  it("lets a second steward approve from the review queue", async () => {
    signInAs("steward2", "/products/review");
    const waiting = await screen.findByRole("list", { name: /Waiting for you/ });
    await userEvent.click(within(waiting).getByRole("link", { name: /Cetirizine/ }));
    await userEvent.click(await screen.findByRole("button", { name: "Approve" }));
    expect(await screen.findByText(/Approved: in use/)).toBeVisible();
    // Their own submission is listed apart and can't be approved by them.
    signInAs("steward2", "/products/review");
    expect(await screen.findAllByRole("list", { name: /Your submissions/ })).not.toHaveLength(0);
  });

  it("needs a comment to reject, and sends the record back as a draft", async () => {
    signInAs("steward2", "/products/review");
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
    signInAs("steward", "/products/catalogue/formulations/new");
    await screen.findByRole("heading", { name: "New formulation" });
    await userEvent.type(screen.getByRole("combobox", { name: "Ingredient 1" }), "amox");
    await userEvent.click(await screen.findByRole("option", { name: /Amoxicillin \(synthetic\)/ }));
    await userEvent.type(screen.getByLabelText("Strength"), "five");
    await userEvent.click(screen.getByRole("button", { name: "Save draft" }));
    expect(await screen.findByText(/amount must be a plain decimal number/)).toBeVisible();
    expect(screen.getByLabelText("Strength")).toHaveAttribute("aria-invalid", "true");
  });

  it("answers a duplicate flag before approval", async () => {
    signInAs("steward", "/products/catalogue?collection=brands");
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
    signInAs("steward", "/products/catalogue?collection=ingredients");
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
    signInAs("steward", "/products/catalogue/formulations/new");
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
    signInAs("steward", "/products/catalogue/formulations/new");
    await userEvent.type(await screen.findByRole("combobox", { name: "Ingredient 1" }), "moxi");
    expect(await screen.findByText("Nothing starts with “moxi”.")).toBeVisible();
  });

  it("clears an optional choice", async () => {
    signInAs("steward", "/products/catalogue/brands/new");
    const box = await screen.findByRole("combobox", { name: "Manufacturer" });
    await userEvent.type(box, "synth");
    await userEvent.click(await screen.findByRole("option", { name: /Synthetic Pharma Ltd/ }));
    expect(box).toHaveValue("Synthetic Pharma Ltd");
    await userEvent.click(screen.getByRole("button", { name: "Clear Manufacturer" }));
    expect(box).toHaveValue("");
  });
});
