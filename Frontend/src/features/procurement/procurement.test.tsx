import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";
import { branches } from "../../mocks/personas";
import { enableMockReceivingQa } from "../../mocks/procurement";
import { whatsappRecipients, type OrderDocument } from "./api";
import { ISSUE_METHOD_LABEL } from "./labels";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

describe("purchase orders", () => {
  it("drafts an order from the supplier's items and submits it for approval", async () => {
    signInAs("buyer", "/procurement/orders/new");
    await userEvent.selectOptions(
      await screen.findByLabelText("Supplier"),
      await screen.findByRole("option", { name: /Synthetic Supplies Ltd/ }),
    );
    // Blocked suppliers are not offered.
    expect(screen.queryByRole("option", { name: /Blocked Pharma/ })).toBeNull();
    await userEvent.type(await screen.findByRole("combobox", { name: "Item 1" }), "amox");
    await userEvent.click(await screen.findByRole("option", { name: /Amoxicillin/ }));
    await userEvent.type(screen.getByLabelText(/Quantity/), "8");
    await userEvent.type(screen.getByLabelText("Unit price (KES)"), "1200");
    await userEvent.click(screen.getByRole("button", { name: "Save draft" }));

    expect(await screen.findByRole("heading", { level: 1, name: "PO-00005" })).toBeVisible();
    expect(screen.getAllByText("KES 9,600.00")).toHaveLength(2); // order total and its line
    await userEvent.click(screen.getByRole("button", { name: "Submit for approval" }));
    expect(await screen.findByText("Awaiting approval")).toBeVisible();
    // The buyer cannot approve.
    expect(screen.queryByRole("button", { name: "Approve" })).toBeNull();
  });

  it("switches a new order to the supplier that sells the item, asking first", async () => {
    signInAs("buyer", "/procurement/orders/new");
    const supplier = await screen.findByLabelText("Supplier");
    await userEvent.selectOptions(
      supplier,
      await screen.findByRole("option", { name: /Synthetic Supplies Ltd/ }),
    );
    const box = await screen.findByRole("combobox", { name: "Item 1" });
    await userEvent.type(box, "amox{Enter}");
    await userEvent.click(screen.getByRole("button", { name: "Add item" }));
    const second = screen.getByRole("combobox", { name: "Item 2" });
    const find = async () => {
      await userEvent.clear(second);
      await userEvent.type(second, "sku-901");
      await userEvent.click(await screen.findByRole("option", { name: /Switch supplier/ }));
      return screen.findByRole("dialog");
    };
    let dialog = await find();
    expect(dialog).toHaveTextContent("the item already chosen will be removed");
    await userEvent.click(within(dialog).getByRole("button", { name: "Keep this supplier" }));
    expect((box as HTMLInputElement).value).toMatch(/Amoxicillin/);

    dialog = await find();
    await userEvent.click(within(dialog).getByRole("button", { name: "Switch supplier" }));
    expect(await screen.findByText("Supplier changed to Other Medical (synthetic).")).toBeVisible();
    expect(supplier).toHaveDisplayValue(/Other Medical/);
    const only = await screen.findByRole<HTMLInputElement>("combobox", { name: "Item 1" });
    expect(only.value).toMatch(/Cetirizine/);
    expect(screen.queryByRole("combobox", { name: "Item 2" })).toBeNull();
    await userEvent.type(screen.getByLabelText(/Quantity/), "3");
    await userEvent.click(screen.getByRole("button", { name: "Save draft" }));
    expect(await screen.findByRole("heading", { level: 1, name: "PO-00005" })).toBeVisible();
  });

  it("lets the director approve, then record the order as sent", async () => {
    signInAs("director", "/procurement?status=submitted");
    const list = await screen.findByRole("list", { name: "Purchase orders" });
    await userEvent.click(await within(list).findByRole("link", { name: /PO-00002/ }));
    await userEvent.click(await screen.findByRole("button", { name: "Approve" }));
    expect(await screen.findByText("Approved", { selector: ".chip" })).toBeVisible();
    // Recording it as sent is procurement's step, not the director's.
    expect(screen.queryByRole("button", { name: /Record as sent/ })).toBeNull();
  });

  it("offers an approved order's document, PDF and WhatsApp chat", async () => {
    signInAs("director", "/procurement?status=submitted");
    const list = await screen.findByRole("list", { name: "Purchase orders" });
    await userEvent.click(await within(list).findByRole("link", { name: /PO-00002/ }));
    await userEvent.click(await screen.findByRole("button", { name: "Approve" }));
    const whatsapp = await screen.findByRole("link", { name: "WhatsApp" });
    expect(whatsapp.getAttribute("href")).toMatch(/^https:\/\/wa\.me\/254700000000\?text=Dear%20/);
    expect(whatsapp.getAttribute("target")).toBe("_blank");
    expect(screen.getByRole("button", { name: "Download PDF" })).toBeEnabled();
    // A director approves but does not send: the Email screen is procurement's.
    expect(screen.queryByRole("link", { name: "Email" })).toBeNull();
    expect(screen.queryByRole("button", { name: /Send by email or WhatsApp/ })).toBeNull();

    await userEvent.click(screen.getByRole("link", { name: "View document" }));
    expect(await screen.findByRole("heading", { level: 1, name: "PURCHASE ORDER" })).toBeVisible();
    expect(screen.getByTestId("po-number")).toHaveTextContent("PO-00002");
    expect(screen.getByTestId("po-total")).toHaveTextContent("KES 12,500.00");
    expect(screen.getByTestId("po-deliver-to")).toHaveTextContent("Nairobi HQ");
  });

  it("has no document before approval", async () => {
    signInAs("buyer", "/procurement?q=PO-00001");
    await userEvent.click(await screen.findByRole("link", { name: /PO-00001/ }));
    expect(await screen.findByRole("heading", { level: 1, name: "PO-00001" })).toBeVisible();
    expect(screen.queryByRole("link", { name: "View document" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Download PDF" })).toBeNull();
  });

  it("finds an order by the number as shown", async () => {
    signInAs("buyer", "/procurement?q=PO-00003");
    const list = await screen.findByRole("list", { name: "Purchase orders" });
    expect(await within(list).findByRole("link", { name: /PO-00003/ })).toBeVisible();
    expect(within(list).getAllByRole("link")).toHaveLength(1);
  });

  it("asks for a reason to return an order", async () => {
    signInAs("director", "/procurement?status=submitted");
    await userEvent.click(await screen.findByRole("link", { name: /PO-00002/ }));
    await userEvent.click(await screen.findByRole("button", { name: "Return for changes" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByRole("button", { name: "Return order" })).toBeDisabled();
    await userEvent.type(within(dialog).getByLabelText("What should change?"), "Wrong quantity");
    await userEvent.click(within(dialog).getByRole("button", { name: "Return order" }));
    expect(await screen.findByText(/Returned for changes/)).toBeVisible();
    expect(screen.getByText("Draft", { selector: ".chip" })).toBeVisible();
  });

  it("shows coming-later screens as labelled, not clickable", async () => {
    signInAs("buyer", "/procurement");
    const nav = await screen.findByRole("navigation", { name: "Procurement" });
    expect(within(nav).getByText("Planning").closest("[aria-disabled]")).not.toBeNull();
    expect(within(nav).queryByRole("link", { name: /Planning/ })).toBeNull();
    expect(within(nav).getByRole("link", { name: "Suppliers" })).toBeVisible();
  });

  it("keeps procurement from people without it", async () => {
    signInAs("head", "/procurement");
    expect(await screen.findByRole("heading", { name: "No access to Procurement" })).toBeVisible();
  });
});

describe("suppliers", () => {
  it("creates a supplier and opens its page", async () => {
    signInAs("buyer", "/procurement/suppliers");
    await userEvent.click(await screen.findByRole("button", { name: "New supplier" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText(/^Code/), "SUP-NEW");
    await userEvent.type(within(dialog).getByLabelText(/^Name$/), "New Wholesale (synthetic)");
    await userEvent.click(within(dialog).getByRole("button", { name: "Create supplier" }));
    expect(
      await screen.findByRole("heading", { level: 1, name: "New Wholesale (synthetic)" }),
    ).toBeVisible();
    expect(await screen.findByText("No items yet.")).toBeVisible();
  });

  it("filters to blocked suppliers and shows why", async () => {
    signInAs("buyer", "/procurement/suppliers?view=blocked");
    const list = await screen.findByRole("list", { name: "Suppliers" });
    await userEvent.click(await within(list).findByRole("link", { name: /Blocked Pharma/ }));
    expect(await screen.findByText(/Licence expired/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Unblock" })).toBeVisible();
  });
});

describe("receiving and quality release", () => {
  it("receives an order in three steps and posts it to quarantine", async () => {
    signInAs("warehouse", "/procurement/receipts");
    const expected = await screen.findByRole("list", { name: "Orders to receive" });
    const row = (await within(expected).findByRole("link", { name: /PO-00003/ })).closest("li")!;
    await userEvent.click(within(row).getByRole("link", { name: /Receive/ }));

    expect(
      await screen.findByRole("heading", { level: 1, name: "Receive PO-00003" }),
    ).toBeVisible();
    await userEvent.type(screen.getByLabelText("Delivery note or invoice number"), "DN-77");
    await userEvent.type(screen.getByLabelText(/^Received \(/), "20");
    await userEvent.click(screen.getByRole("button", { name: "Review" }));
    // More than is still to come is caught before anything is sent.
    expect(await screen.findByText(/only 12 pack are still to come/)).toBeVisible();

    await userEvent.clear(screen.getByLabelText(/^Received \(/));
    await userEvent.type(screen.getByLabelText(/^Received \(/), "12");
    await userEvent.type(screen.getByLabelText("Lot number"), "SYN-LOT-9");
    await userEvent.selectOptions(screen.getByLabelText("Expiry month"), "Sep");
    await userEvent.selectOptions(screen.getByLabelText("Expiry year"), "2028");
    await userEvent.click(screen.getByRole("button", { name: "Review" }));

    const table = await screen.findByRole("table", { name: "What arrived" });
    expect(within(table).getByText("SYN-LOT-9")).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText(/1,200 base units/)).toBeVisible(); // 12 packs of 100
    await userEvent.click(screen.getByRole("button", { name: "Post to quarantine" }));

    expect(await screen.findByRole("heading", { level: 1, name: "GRN-00002" })).toBeVisible();
    expect(screen.getByText("Posted", { selector: ".chip" })).toBeVisible();
    expect(screen.getByText(/1,200 base units are in quarantine/)).toBeVisible();
  });

  it("lets a verifier release a quarantined batch", async () => {
    signInAs("verifier", "/procurement/quarantine");
    const receipt = await screen.findByRole("region", { name: "GRN-00001" });
    expect(within(receipt).getByText("SYN-LOT-7", { exact: false })).toBeVisible();
    await userEvent.click(await within(receipt).findByRole("button", { name: "Release all" }));
    expect(await screen.findByText("Nothing in quarantine")).toBeVisible();
  });

  it("asks for a reason to hold stock", async () => {
    signInAs("verifier", "/procurement/quarantine");
    const receipt = await screen.findByRole("region", { name: "GRN-00001" });
    await userEvent.click(await within(receipt).findByRole("button", { name: "Hold" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText("Quantity"), "1");
    expect(within(dialog).getByRole("button", { name: "Hold" })).toBeDisabled();
    await userEvent.type(within(dialog).getByLabelText("Reason"), "Crushed carton");
    await userEvent.click(within(dialog).getByRole("button", { name: "Hold" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(await within(receipt).findByText("3 pack")).toBeVisible();
  });
});

describe("two-person QA release (warehouse Phase 4)", () => {
  it("has one person sign the release and another confirm it", async () => {
    enableMockReceivingQa(branches.main.id);
    signInAs("verifier", "/procurement/quarantine");
    let receipt = await screen.findByRole("region", { name: "GRN-00001" });
    const signRelease = await within(receipt).findByRole("button", { name: "Sign release" });
    // The one-step release is gone at this site.
    expect(within(receipt).queryByRole("button", { name: "Release all" })).toBeNull();
    await userEvent.click(signRelease);
    const dialog = await screen.findByRole("dialog");
    const sign = within(dialog).getByRole("button", { name: "Sign" });
    expect(sign).toBeDisabled();
    for (const check of [
      "No damage",
      "Paperwork matches the delivery",
      "Supplier licence valid",
      "Checked against recalls",
    ]) {
      await userEvent.click(within(dialog).getByLabelText(check));
    }
    await userEvent.click(sign);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(await within(receipt).findByText(/waiting for a second person/)).toBeVisible();
    // The signer cannot confirm their own release.
    expect(within(receipt).queryByRole("button", { name: "Confirm" })).toBeNull();
    expect(within(receipt).getByRole("button", { name: "Withdraw" })).toBeVisible();

    cleanup();
    signInAs("quality", "/procurement/quarantine");
    receipt = await screen.findByRole("region", { name: "GRN-00001" });
    await userEvent.click(await within(receipt).findByRole("button", { name: "Confirm" }));
    expect(await screen.findByText("Nothing in quarantine")).toBeVisible();
  });
});

describe("order document helpers", () => {
  it("offers WhatsApp only to contacts with a link", () => {
    const doc = {
      recipients: [
        {
          name: "Orders",
          role: null,
          phone: "+254 700",
          email: null,
          whatsapp_link: "https://wa.me/254700?text=x",
        },
        { name: "Accounts", role: null, phone: null, email: "a@x.test", whatsapp_link: null },
      ],
    } as unknown as OrderDocument;
    expect(whatsappRecipients(doc).map((r) => r.name)).toEqual(["Orders"]);
    expect(whatsappRecipients(undefined)).toEqual([]);
  });

  it("records WhatsApp as a way the order was sent", () => {
    expect(ISSUE_METHOD_LABEL.whatsapp).toBe("WhatsApp");
  });
});
