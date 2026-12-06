//! Products sections that wait for later modules: Price lists (branch and
//! customer lists), Stock take, and Categories & units. Each says honestly what
//! will live here.

import { Link } from "@tanstack/react-router";
import { Construction } from "lucide-react";
import { StatusScreen } from "../../components/StatusScreen";
import { ProductsShell, type ProductsTab } from "./ProductsShell";

export type PlaceholderSection = "prices" | "stocktake" | "categories";

const COPY: Record<PlaceholderSection, { title: string; arrives: string; body: string }> = {
  prices: {
    title: "Price lists",
    arrives: "Arrives with branch and customer price lists",
    body: "Branch price lists and customer price agreements will be managed here. Today's wholesale and retail prices, costs and margins show on each product's Pricing tab, and change through price change requests.",
  },
  stocktake: {
    title: "Stock take",
    arrives: "Arrives with the stock take module",
    body: "Counting sheets per branch and location, count review and approval of the differences will live here.",
  },
  categories: {
    title: "Categories & units",
    arrives: "Arrives with catalogue settings",
    body: "Renaming and retiring product categories and managing the organization's units will live here. Categories already set on products show in the catalogue filters.",
  },
};

export function SectionPlaceholderPage({ section }: { section: PlaceholderSection }) {
  const copy = COPY[section];
  const tab: ProductsTab = section;
  return (
    <ProductsShell tab={tab} crumbs={[{ label: copy.title }]}>
      <div className="glass mx-auto max-w-xl px-6 py-8">
        <StatusScreen
          icon={Construction}
          title={copy.title}
          actions={
            <Link to="/products" className="btn btn-outline w-full">
              Back to products
            </Link>
          }
        >
          <p className="font-semibold text-brand-700">{copy.arrives}</p>
          <p>{copy.body}</p>
        </StatusScreen>
      </div>
    </ProductsShell>
  );
}
