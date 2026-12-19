//! Search among one supplier's items. The order form already holds them all, so matching
//! happens here, without a request per letter.

import type { SupplierItem } from "./api";

type Searchable = Pick<
  SupplierItem,
  "sku_label" | "stock_code" | "supplier_item_code" | "unit_code"
>;

const words = (text: string) => text.toLowerCase().split(/\s+/).filter(Boolean);

/** "sku-23" and "sku-00023" both name SKU-000023: the zeros are easy to miscount. */
const namesCode = (word: string, stockCode: string) => {
  const number = /^sku-?(\d+)$/.exec(word)?.[1];
  return !!number && Number(number) === Number(stockCode.replace(/\D/g, ""));
};

/**
 * Whether to ask who else sells what is typed: nothing here matches, or a stock code was typed
 * that this supplier does not sell, however many longer codes look like it.
 */
export function askOthers(items: readonly Searchable[], text: string): boolean {
  const codes = words(text).filter((w) => /^sku-?\d+$/.test(w));
  if (codes.length > 0) return !items.some((i) => codes.some((w) => namesCode(w, i.stock_code)));
  return searchSupplierItems(items, text).length === 0;
}

/**
 * Items holding every typed word, in any order, in the name, stock code, the supplier's own
 * code or the unit. The stock code typed comes first, then names that start with the text,
 * then by name.
 */
export function searchSupplierItems<T extends Searchable>(items: readonly T[], text: string): T[] {
  const typed = words(text);
  const start = typed.join(" ");
  const named = (i: T) => typed.some((w) => namesCode(w, i.stock_code));
  const startsWith = (i: T) => i.sku_label.toLowerCase().startsWith(start);
  return items
    .filter((i) => {
      const all = [i.sku_label, i.stock_code, i.supplier_item_code ?? "", i.unit_code]
        .join(" ")
        .toLowerCase();
      return typed.every((w) => all.includes(w) || namesCode(w, i.stock_code));
    })
    .sort(
      (a, b) =>
        Number(named(b)) - Number(named(a)) ||
        Number(startsWith(b)) - Number(startsWith(a)) ||
        a.sku_label.localeCompare(b.sku_label, "en", { numeric: true }) ||
        a.unit_code.localeCompare(b.unit_code),
    );
}
