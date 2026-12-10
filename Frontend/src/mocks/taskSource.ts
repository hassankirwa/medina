//! What each mock store tells My Tasks (mocks/tasks.ts) about its documents: the row as the
//! API answers it, whether it waits or was decided, who made it and who decided it. Kept
//! apart from the stores so they can share it without importing each other.

import type { Schemas } from "../api/client";

export interface TaskSource {
  task: Omit<Schemas["TaskDto"], "key" | "self_created" | "decision" | "decided_at">;
  /** Waiting for a decision now. */
  waiting: boolean;
  /** Drafted, edited or submitted it: listed for them, but someone else decides. */
  makers: string[];
  /** The permission the decision needs. */
  permission: string;
  /** Where it is checked: a branch id for branch-scoped permissions, null for organization. */
  checkedAt: string | null;
  decidedBy: string | null;
  decision: Schemas["TaskDecisionDto"] | null;
  decidedAt: string | null;
}
