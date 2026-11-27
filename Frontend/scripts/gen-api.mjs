// Generates src/api/schema.d.ts (or the path given) from Backend/docs/api/openapi.json.
//
// It first refuses two spec mistakes that give the browser wrong types without
// any compile error (the backend's openapi tests refuse them too):
// - a repeated operation ID: openapi-typescript keys operations by ID, so the
//   last route wins and others get its types;
// - a parameter declared `in: path` that isn't in the URL: openapi-fetch
//   drops it, so a list filter is silently never sent.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const SPEC = "../Backend/docs/api/openapi.json";
const METHODS = ["get", "put", "post", "delete", "patch", "options", "head", "trace"];

export function specProblems(spec) {
  const problems = [];
  const seen = new Map();
  for (const [path, item] of Object.entries(spec.paths ?? {})) {
    for (const method of METHODS) {
      const op = item[method];
      if (!op) continue;
      const where = `${method.toUpperCase()} ${path}`;
      if (op.operationId) {
        if (seen.has(op.operationId))
          problems.push(
            `operationId "${op.operationId}" repeats: ${seen.get(op.operationId)} and ${where}`,
          );
        else seen.set(op.operationId, where);
      }
      for (const p of op.parameters ?? []) {
        if (p.in === "path" && !path.includes(`{${p.name}}`))
          problems.push(`${where}: "${p.name}" is declared in: path but isn't in the URL`);
      }
    }
  }
  return problems;
}

export function generate(out) {
  const problems = specProblems(JSON.parse(readFileSync(SPEC, "utf8")));
  if (problems.length) {
    console.error(`${SPEC} would give wrong types:\n  ${problems.join("\n  ")}`);
    console.error("Fix the utoipa annotations in Backend/crates/api and run scripts/openapi.sh.");
    process.exit(1);
  }
  const bin = (name) =>
    join("node_modules", ".bin", process.platform === "win32" ? `${name}.cmd` : name);
  const opts = { stdio: "inherit", shell: process.platform === "win32" };
  execFileSync(bin("openapi-typescript"), [SPEC, "-o", out], opts);
  execFileSync(bin("prettier"), ["--write", out, "--config", ".prettierrc.json"], opts);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  generate(process.argv[2] ?? "src/api/schema.d.ts");
}
