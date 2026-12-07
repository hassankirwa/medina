//! Price agreements (design S5) arrive in phase 3 of plan `sales-customers`; until then the
//! tab says honestly what will live here.

import { Link } from "@tanstack/react-router";
import { Construction } from "lucide-react";
import { StatusScreen } from "../../components/StatusScreen";
import { CustomersShell } from "./CustomersShell";

export function AgreementsPlaceholderPage() {
  return (
    <CustomersShell tab="agreements" crumbs={[{ label: "Price agreements" }]}>
      <div className="glass mx-auto max-w-xl px-6 py-8">
        <StatusScreen
          icon={Construction}
          title="Price agreements"
          actions={
            <Link to="/customers" className="btn btn-outline w-full">
              Back to customers
            </Link>
          }
        >
          <p className="font-semibold text-brand-700">Arrives with price agreements</p>
          <p>
            Customer-specific prices for chosen products, with effective dates and approval, will be
            managed here.
          </p>
        </StatusScreen>
      </div>
    </CustomersShell>
  );
}
