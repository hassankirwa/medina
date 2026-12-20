import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, renderHook, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { useState, type ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { server } from "../../test/setup";
import { useAllSupplierItems, type SupplierItem, type SupplierOffer } from "./api";
import { SupplierItemPicker } from "./SupplierItemPicker";
import { askOthers, searchSupplierItems } from "./supplierItems";

const item = (
  n: number,
  label: string,
  unit = "BOX",
  code: string | null = null,
): SupplierItem => ({
  id: `item-${n}`,
  supplier_id: "s1",
  sku_id: `sku-${n}`,
  sku_label: label,
  stock_code: `SKU-${String(n).padStart(6, "0")}`,
  unit_code: unit,
  supplier_item_code: code,
  preferred: false,
  active: true,
  version: 1,
  created_at: "2026-12-01T00:00:00Z",
  updated_at: "2026-12-01T00:00:00Z",
});

const ITEMS = [
  item(1, "Synthamox 500 mg capsules"),
  item(2, "Paratestamol 500 mg tablets", "BOX", "PT-500"),
  item(3, "Paratestamol 500 mg tablets", "CARTON"),
  item(4, "Children's Paratestamol syrup", "BOTTLE"),
];
const ids = (text: string) => searchSupplierItems(ITEMS, text).map((i) => i.id);

describe("searchSupplierItems", () => {
  it("lists everything by name when nothing is typed", () => {
    expect(ids("  ")).toEqual(["item-4", "item-2", "item-3", "item-1"]);
  });

  it("puts names starting with the text first", () => {
    expect(ids("PARA")).toEqual(["item-2", "item-3", "item-4"]);
  });

  it("needs every word, in any order, and reads codes and units", () => {
    expect(ids("500 para")).toEqual(["item-2", "item-3"]);
    expect(ids("para carton")).toEqual(["item-3"]);
    expect(ids("sku-000001")).toEqual(["item-1"]);
    expect(ids("pt-500")).toEqual(["item-2"]);
    expect(ids("para xyz")).toEqual([]);
  });
});

it("finds a stock code whatever the number of zeros, before longer codes", () => {
  const items = [item(230, "Aspirin"), item(23, "Zinc"), item(123, "Iron")];
  const found = (text: string) => searchSupplierItems(items, text).map((i) => i.id);
  expect(found("sku-00023")).toEqual(["item-23", "item-230"]);
  expect(found("SKU-23")).toEqual(["item-23"]);
  expect(found("SKU-000023")).toEqual(["item-23"]);
});

it("asks other suppliers when nothing matches or the stock code typed is not sold", () => {
  const items = [item(230, "Aspirin"), item(5, "Zinc")];
  expect(askOthers(items, "asp")).toBe(false);
  expect(askOthers(items, "iron")).toBe(true);
  expect(askOthers(items, "sku-5")).toBe(false);
  // SKU-000230 looks like it, but is not it.
  expect(askOthers(items, "sku-00023")).toBe(true);
});

function Form({
  items = ITEMS,
  onSubmit,
  onSwitch,
}: {
  items?: SupplierItem[];
  onSubmit?: () => void;
  onSwitch?: (o: SupplierOffer) => void;
}) {
  const [value, setValue] = useState("");
  const [client] = useState(() => new QueryClient());
  return (
    <QueryClientProvider client={client}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          onSubmit?.();
        }}
      >
        <SupplierItemPicker
          label="Item 1"
          items={items}
          value={value}
          onChange={setValue}
          onSwitch={onSwitch}
        />
      </form>
    </QueryClientProvider>
  );
}

describe("SupplierItemPicker", () => {
  it("picks with the keyboard without submitting the form", async () => {
    const onSubmit = vi.fn();
    render(<Form onSubmit={onSubmit} />);
    const box = screen.getByRole("combobox", { name: "Item 1" });
    await userEvent.type(box, "para{ArrowDown}{Enter}");
    expect(box).toHaveValue("Paratestamol 500 mg tablets · CARTON");
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("keeps the chosen item when a new search is abandoned, and can change it", async () => {
    render(<Form />);
    const box = screen.getByRole("combobox", { name: "Item 1" });
    await userEvent.type(box, "synth{Enter}");
    await userEvent.click(box);
    await userEvent.type(box, "para{Escape}");
    expect(box).toHaveValue("Synthamox 500 mg capsules · BOX");
    await userEvent.type(box, "syrup");
    await userEvent.click(screen.getByRole("option", { name: /syrup/ }));
    expect(box).toHaveValue("Children's Paratestamol syrup · BOTTLE");
  });

  it("says when nothing matches and how many more there are", async () => {
    server.use(http.get("*/api/v1/supplier-items", () => HttpResponse.json({ items: [] })));
    const many = Array.from({ length: 60 }, (_, n) => item(n, `Medicine ${n}`));
    render(<Form items={many} />);
    const box = screen.getByRole("combobox", { name: "Item 1" });
    await userEvent.click(box);
    expect(screen.getAllByRole("option")).toHaveLength(50);
    expect(screen.getByText("10 more: keep typing to narrow.")).toBeVisible();
    await userEvent.type(box, "zzz");
    expect(screen.getByText(/This supplier doesn't sell “zzz”\./)).toBeVisible();
    expect(await screen.findByText("No supplier you can order from sells “zzz”.")).toBeVisible();
  });

  const offer: SupplierOffer = {
    supplier_code: "S2",
    supplier_name: "Other Medical",
    item: { ...item(23, "Zinc"), supplier_id: "s2" },
  };
  const offered = () =>
    server.use(http.get("*/api/v1/supplier-items", () => HttpResponse.json({ items: [offer] })));

  it("offers the supplier that sells the code typed, above look-alike codes", async () => {
    offered();
    const onSwitch = vi.fn();
    render(<Form items={[item(230, "Aspirin")]} onSwitch={onSwitch} />);
    const box = screen.getByRole("combobox", { name: "Item 1" });
    await userEvent.type(box, "sku-00023");
    expect(await screen.findByRole("option", { name: /Other Medical.*Switch supplier/ })).toBe(
      screen.getAllByRole("option")[0],
    );
    await userEvent.type(box, "{Enter}");
    expect(onSwitch).toHaveBeenCalledWith(offer);
  });

  it("only names the other supplier when the order's supplier cannot change", async () => {
    offered();
    render(<Form items={[]} />);
    await userEvent.type(screen.getByRole("combobox", { name: "Item 1" }), "zinc");
    expect(await screen.findByText(/Start a new order/)).toHaveTextContent("Other Medical sells");
    expect(screen.queryByRole("option")).toBeNull();
  });
});

describe("useAllSupplierItems", () => {
  it("reads every page", async () => {
    server.use(
      http.get("*/api/v1/suppliers/:id/items", ({ request }) =>
        new URL(request.url).searchParams.get("after") === "item-1"
          ? HttpResponse.json({ items: [ITEMS[1]], next_cursor: null })
          : HttpResponse.json({ items: [ITEMS[0]], next_cursor: "item-1" }),
      ),
    );
    const client = new QueryClient();
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => useAllSupplierItems("s1"), { wrapper });
    await waitFor(() => expect(result.current.data).toHaveLength(2));
  });
});
