//! My Tasks loads on first visit, so the sign-in and workspace bundle stays small.

import { lazy } from "react";

export const TasksPage = lazy(() => import("./TasksPage").then((m) => ({ default: m.TasksPage })));
