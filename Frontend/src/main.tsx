import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { createOidcSession } from "./auth/oidcSession";
import type { Session } from "./auth/session";
import { growNotes } from "./lib/growingNotes";
import "./styles.css";

async function start() {
  growNotes();
  let session: Session;
  // Build-time constant: production bundles contain no mock code (see config.ts).
  if (import.meta.env.MODE === "mock") {
    const [{ startMockApi }, { createMockSession }] = await Promise.all([
      import("./mocks/browser"),
      import("./mocks/mockSession"),
    ]);
    await startMockApi();
    session = createMockSession();
  } else {
    session = createOidcSession();
  }

  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <App session={session} />
    </StrictMode>,
  );
}

void start();
