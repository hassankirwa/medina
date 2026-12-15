//! Email addresses typed into To and Cc (plan purchase-order-documents C.2). The server
//! checks them again; this flags mistakes while typing and keeps one chip per address.

/** Like the server's check: one `@`, a dot in the domain, nothing that splits a header. */
export function isEmailAddress(address: string): boolean {
  const a = address.trim();
  if (a.length === 0 || a.length > 254) return false;
  if (/[\s<>,;:"()[\]\\]/.test(a)) return false;
  const at = a.indexOf("@");
  if (at < 1 || at !== a.lastIndexOf("@")) return false;
  const domain = a.slice(at + 1);
  const dot = domain.indexOf(".");
  return dot > 0 && !domain.endsWith(".");
}

/** The addresses in typed or pasted text, split at commas, semicolons, spaces and new lines. */
export function splitAddresses(text: string): string[] {
  return text
    .split(/[,;\s]+/)
    .map((s) => s.trim())
    .filter(Boolean);
}

/** `list` with `added` appended, skipping any already present (ignoring case). */
export function addAddresses(list: string[], added: string[]): string[] {
  const out = [...list];
  for (const a of added) {
    if (!out.some((x) => x.toLowerCase() === a.toLowerCase())) out.push(a);
  }
  return out;
}

/** What is wrong with To and Cc, or nothing: at least one To, at most 10 in each, valid,
 *  and no address in both. */
export function addressProblems(to: string[], cc: string[]): { to?: string; cc?: string } {
  const out: { to?: string; cc?: string } = {};
  const bad = (list: string[]) => list.filter((a) => !isEmailAddress(a));
  if (to.length === 0) out.to = "Add at least one address.";
  else if (to.length > 10) out.to = "At most 10 addresses.";
  else if (bad(to).length) out.to = `Not an email address: ${bad(to).join(", ")}`;
  const inTo = new Set(to.map((a) => a.toLowerCase()));
  const twice = cc.filter((a) => inTo.has(a.toLowerCase()));
  if (cc.length > 10) out.cc = "At most 10 addresses.";
  else if (bad(cc).length) out.cc = `Not an email address: ${bad(cc).join(", ")}`;
  else if (twice.length) out.cc = `Already in To: ${twice.join(", ")}`;
  return out;
}

/** "a@x.test, b@y.test". */
export function addressList(addresses: string[]): string {
  return addresses.join(", ");
}
