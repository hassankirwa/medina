// Generates src/api/schema.d.ts (or the path given) from Backend/docs/api/openapi.json.
//
// Before generating, it repairs two slips in the backend spec that would
// otherwise give the browser wrong types. Both should be fixed in the backend's
// utoipa annotations; this keeps the frontend correct until then.
//
// 1. Operation IDs repeat across modules (`list`, `get`, `create`, `update`).
//    openapi-typescript keys operations by ID, so the last one wins and, for
//    example, the catalogue list gets the audit-event types. Repeated IDs are
//    prefixed with the operation's first tag (`catalogue_list`).
// 2. Some list filters are declared `in: path` although the URL has no such
//    segment (`/catalogue/{collection}`'s `status`, `/audit-events`' filters).
//    They are query parameters at runtime, so they are declared as optional
//    query parameters.
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const METHODS = ["get", "put", "post", "delete", "patch", "options", "head", "trace"];

export function normalizeSpec(spec) {
  const ops = [];
  for (const [path, item] of Object.entries(spec.paths ?? {})) {
    for (const method of METHODS) if (item[method]) ops.push({ path, op: item[method] });
  }

  const count = new Map();
  for (const { op } of ops)
    if (op.operationId) count.set(op.operationId, (count.get(op.operationId) ?? 0) + 1);
  for (const { op } of ops) {
    if (op.operationId && count.get(op.operationId) > 1) {
      const tag = (op.tags?.[0] ?? "api").replace(/[^A-Za-z0-9]+/g, "_");
      op.operationId = `${tag}_${op.operationId}`;
    }
  }

  for (const { path, op } of ops) {
    for (const p of op.parameters ?? []) {
      if (p.in === "path" && !path.includes(`{${p.name}}`)) {
        p.in = "query";
        p.required = false;
      }
    }
  }
  return spec;
}

export function generate(out) {
  const spec = normalizeSpec(JSON.parse(readFileSync("../Backend/docs/api/openapi.json", "utf8")));
  const tmp = join(mkdtempSync(join(tmpdir(), "medina-spec-")), "openapi.json");
  writeFileSync(tmp, JSON.stringify(spec));
  const bin = (name) =>
    join("node_modules", ".bin", process.platform === "win32" ? `${name}.cmd` : name);
  const opts = { stdio: "inherit", shell: process.platform === "win32" };
  execFileSync(bin("openapi-typescript"), [tmp, "-o", out], opts);
  execFileSync(bin("prettier"), ["--write", out, "--config", ".prettierrc.json"], opts);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  generate(process.argv[2] ?? "src/api/schema.d.ts");
}
