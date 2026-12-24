//! The demo banner (warehouse plan 9.5): on every signed-in screen while GS1 codes are demo
//! values, so nobody mistakes them for real stock codes.

import { FlaskConical } from "lucide-react";
import { useComplianceStatus } from "./api";

export function DemoBanner() {
  const status = useComplianceStatus();
  if (status.data?.mode !== "demo") return null;
  return (
    <div
      data-testid="demo-banner"
      className="flex items-center justify-center gap-2 bg-warning-50 px-3 py-1 text-xs font-semibold tracking-wide text-warning"
    >
      <FlaskConical aria-hidden className="size-4" />
      {status.data.watermark ?? "DEMO – NOT FOR REAL STOCK"}
      <span className="font-normal">· GS1, PPB and eTIMS codes are demo values</span>
    </div>
  );
}
