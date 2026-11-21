// Fails when src/api/schema.d.ts is out of date with Backend/docs/api/openapi.json.
// The backend's CI already fails when openapi.json drifts from the Rust code, so
// together they keep the browser's types in step with the API.
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const out = join(mkdtempSync(join(tmpdir(), "medina-api-")), "schema.d.ts");
const bin = (name) =>
  join("node_modules", ".bin", process.platform === "win32" ? `${name}.cmd` : name);
const opts = { stdio: "inherit", shell: process.platform === "win32" };
execFileSync(bin("openapi-typescript"), ["../Backend/docs/api/openapi.json", "-o", out], opts);
execFileSync(bin("prettier"), ["--write", out, "--config", ".prettierrc.json"], opts);

const norm = (s) => s.replace(/\r\n/g, "\n");
if (norm(readFileSync(out, "utf8")) !== norm(readFileSync("src/api/schema.d.ts", "utf8"))) {
  console.error("src/api/schema.d.ts is stale. Run `npm run gen:api` and commit the result.");
  process.exit(1);
}
console.log("API types match openapi.json");
