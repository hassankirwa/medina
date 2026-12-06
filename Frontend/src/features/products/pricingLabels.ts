//! Words, tones and access for pricing screens (BD-04, BD-42, BD-43). The API
//! decides every permission and refuses self-approval; these only label, hide
//! and explain (FRONTEND_PLAN §6, rules 2 and 6).

import type { Me } from "../../api/client";
import { effectivePermissions } from "../me/access";
import { useCurrentMe } from "../me/MeContext";
import type { Approval } from "./labels";
import type {
  PriceChange,
  PriceLevel,
  PricingProposal,
  PricingValues,
  ProposalStatus,
} from "./pricingApi";

export interface PricingAccess {
  /** Draft, edit, submit and withdraw price changes and setting proposals. */
  manage: boolean;
  /** Approve or reject them (never one's own). */
  approve: boolean;
  /** Read selling prices at the working branch. */
  quote: boolean;
  /** Read prices at all (any of the three). */
  prices: boolean;
  /** Read price change requests and the pricing setting. */
  changes: boolean;
  /** Cost, markup, margin and minimum price (BD-43): finance only. */
  cost: boolean;
}

export function pricingAccess(me: Me): PricingAccess {
  const p = effectivePermissions(me);
  const manage = p.has("pricing.manage");
  const approve = p.has("pricing.approve");
  const quote = p.has("pricing.quote");
  return {
    manage,
    approve,
    quote,
    prices: manage || approve || quote,
    changes: manage || approve,
    cost: manage || approve,
  };
}

export function usePricingAccess(): PricingAccess {
  return pricingAccess(useCurrentMe());
}

export type ChangeTab = ProposalStatus | "all";
export const CHANGE_TABS: Array<{ tab: ChangeTab; label: string }> = [
  { tab: "submitted", label: "Awaiting approval" },
  { tab: "draft", label: "Drafts" },
  { tab: "approved", label: "Approved" },
  { tab: "rejected", label: "Rejected" },
  { tab: "withdrawn", label: "Withdrawn" },
  { tab: "all", label: "All" },
];

export function isChangeTab(v: unknown): v is ChangeTab {
  return CHANGE_TABS.some((t) => t.tab === v);
}

/**
 * /products/price-lists?status=&branch=&level=&own=&below=&flagged= (status defaults to
 * awaiting approval, level to wholesale, branch to every site you read).
 */
export interface PriceListsSearch {
  status?: ChangeTab;
  branch?: string;
  level?: PriceLevel;
  own?: boolean;
  below?: boolean;
  flagged?: boolean;
}

/** PCR-00057. */
export function priceChangeNumber(n: number): string {
  return `PCR-${String(n).padStart(5, "0")}`;
}

export const LEVELS: PriceLevel[] = ["wholesale", "retail"];

export const LEVEL_LABEL: Record<PriceLevel, string> = {
  wholesale: "Wholesale",
  retail: "Retail",
};

export const CHANGE_STATUS_LABEL: Record<ProposalStatus, string> = {
  draft: "Draft",
  submitted: "Awaiting approval",
  approved: "Approved",
  rejected: "Rejected",
  withdrawn: "Withdrawn",
};

export const CHANGE_STATUS_TONE: Record<ProposalStatus, string> = {
  draft: "bg-info-50 text-brand-700",
  submitted: "bg-warning-50 text-warning",
  approved: "bg-success-50 text-success",
  rejected: "bg-danger-50 text-danger",
  withdrawn: "bg-line/60 text-ink-muted",
};

/** "Approved · scheduled" until the effective date, then "Approved · in force". */
export function changeStatusLabel(
  c: { status: ProposalStatus; effective_from: string },
  today: string,
): string {
  if (c.status !== "approved") return CHANGE_STATUS_LABEL[c.status];
  return c.effective_from > today ? "Approved · scheduled" : "Approved · in force";
}

type Made = Pick<PriceChange, "created_by" | "updated_by" | "submitted_by" | "status">;

/** Whether the user made this request or proposal: drafted, edited or submitted it. */
export function isMaker(r: Made, userId: string): boolean {
  return r.created_by === userId || r.updated_by === userId || r.submitted_by === userId;
}

/**
 * Whether this user may approve or reject: only a submitted request, never their own
 * (record-level four eyes, ADR 0009). The API refuses it too (SELF_APPROVAL).
 */
export function decisionFor(r: Made, userId: string, what = "price change"): Approval {
  if (r.status !== "submitted")
    return { allowed: false, reason: `Only a submitted ${what} can be approved or rejected.` };
  return isMaker(r, userId)
    ? {
        allowed: false,
        reason: `You drafted, edited or submitted this ${what}. Someone else with pricing approval must decide it.`,
      }
    : { allowed: true };
}

export const proposalDecisionFor = (p: PricingProposal, userId: string) =>
  decisionFor(p, userId, "pricing proposal");

/**
 * BD-04's opening values (2% main → branch, 10% branch selling, flag margins under 15%,
 * whole shillings): only a starting point for the first proposal, never in force until
 * approved through the settings flow (ADR 0007).
 */
export const BD04_DEFAULTS: PricingValues = {
  markup_basis: "markup",
  min_markup_main_to_branch: "2",
  min_markup_branch_selling: "10",
  margin_flag_below: "15",
  rounding: "half_up_whole_shilling",
};

export const BASIS_LABEL: Record<PricingValues["markup_basis"], string> = {
  markup: "Markup on cost",
  margin: "Margin on price",
};

export const ROUNDING_LABEL: Record<PricingValues["rounding"], string> = {
  half_up_whole_shilling: "Half up to whole shillings",
  half_up_cent: "Half up to cents",
};

/** "Margin on price" reads a minimum as a margin; otherwise as a markup on cost. */
export function minimumWord(basis: PricingValues["markup_basis"]): string {
  return basis === "margin" ? "margin" : "markup";
}

/** Friendlier words for the pricing error codes the API sends. */
export const PRICING_ERROR: Record<string, string> = {
  PRICING_SETTINGS_NOT_APPROVED:
    "Pricing settings aren't approved yet. Prices can't be proposed or approved until they are.",
  BELOW_MINIMUM_MARKUP:
    "A price is under the minimum markup on cost. Tick the override and say why to approve it.",
  EFFECTIVE_DATE_PASSED:
    "The effective date has passed. Ask the requester to set a new date, or reject it.",
  UNIT_CHANGED:
    "A sale unit of this SKU changed since the request was drafted. Edit the prices and submit again.",
  PROPOSAL_PENDING: "A pricing proposal is already under way. Decide or withdraw it first.",
  SELF_APPROVAL:
    "You drafted, edited or submitted this. Someone else with pricing approval must decide it.",
  VERSION_CONFLICT: "This changed since you opened it. Reload to see the latest.",
};
