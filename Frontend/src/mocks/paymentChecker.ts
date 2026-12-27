//! Mock payment checker and confirmed money (plan `finance-revision` F2). Like the API: finance
//! proposes and cancels phones and keeps senders, patterns and the unread list; the director
//! approves a phone they did not propose and sees its code once; heads of branch see their
//! branches' phones and clear stopped sellers. A seller's code confirms a waiting receipt once;
//! a used code is refused with who used it; anything else is "not seen", whatever a pasted
//! customer message says; five wrong codes stop the seller. Every code here is made up.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { mockCustomers } from "./customers";
import { branches, personas } from "./personas";

type Device = Schemas["CheckerDeviceDto"];
type Receipt = Schemas["PaymentReceiptDto"];
type Unread = Schemas["UnreadMessageDto"];
type Pattern = Schemas["MessagePatternDto"];
type Sender = Schemas["SenderDto"];
type Money = Schemas["CustomerMoneyDto"];
type Credit = Schemas["CustomerCreditDto"];
type Check = Schemas["CodeCheckDto"];

const T = "2026-12-24T06:15:00Z";
const FINANCE_ID = "00000000-0000-4000-8000-0000000000ab";
const MAX_WRONG = 5;

let devices: Device[] = [];
let receipts: (Receipt & { code: string })[] = [];
let unread: Unread[] = [];
let patterns: Pattern[] = [];
let senders: Sender[] = [];
let money = new Map<string, Money>();
let wrong = new Map<string, number>();
let paymentNo = 900;

function device(over: Partial<Device>): Device {
  return {
    id: crypto.randomUUID(),
    branch_id: branches.mombasa.id,
    branch_name: branches.mombasa.name,
    label: "Till phone",
    status: "paired",
    opens_at: "07:00",
    closes_at: "20:00",
    proposed_by_id: FINANCE_ID,
    proposed_by_name: "Joyce Otieno",
    proposed_at: T,
    approved_by_name: "Grace Wanjiku",
    approved_at: T,
    pairing_expires_at: null,
    paired_at: T,
    app_version: "0.1",
    last_seen_at: new Date().toISOString(),
    silent: false,
    cancelled_at: null,
    cancel_reason: null,
    version: 2,
    ...over,
  };
}

function receipt(
  code: string,
  amount: string,
  branch: { id: string; name: string },
): Receipt & {
  code: string;
} {
  return {
    id: crypto.randomUUID(),
    branch_id: branch.id,
    branch_name: branch.name,
    account_kind: "mpesa_till",
    account_ref: null,
    source: "phone",
    code,
    amount,
    received_at: T,
    payer_name: "TEST PAYER",
    status: "waiting",
    customer_id: null,
    customer_name: null,
    payment_id: null,
    payment_code: null,
    confirmed_by_name: null,
    confirmed_at: null,
  };
}

export function resetPaymentChecker(): void {
  devices = [
    device({ label: "Till phone, Mombasa" }),
    device({
      branch_id: branches.kisumu.id,
      branch_name: branches.kisumu.name,
      label: "Till phone, Kisumu",
      silent: true,
      last_seen_at: "2026-12-24T05:00:00Z",
    }),
    device({
      label: "Gulf alerts phone, Mombasa",
      status: "proposed",
      approved_by_name: null,
      approved_at: null,
      paired_at: null,
      app_version: null,
      last_seen_at: null,
      version: 1,
    }),
  ];
  receipts = [
    receipt("QA00TEST02", "1500.00", branches.mombasa),
    receipt("QA00TEST04", "700.00", branches.kisumu),
  ];
  unread = [
    {
      id: crypto.randomUUID(),
      branch_id: branches.mombasa.id,
      branch_name: branches.mombasa.name,
      device_label: "Till phone, Mombasa",
      sender: "MPESA",
      text: "Your M-PESA PIN was changed. [balance removed].",
      received_at: T,
      resolved_by_name: null,
      resolved_at: null,
      resolve_note: null,
    },
  ];
  patterns = [];
  senders = [{ sender: "MPESA", active: true }];
  money = new Map();
  wrong = new Map();
  paymentNo = 900;
}
resetPaymentChecker();

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

const org = (me: Me, perm: string) => me.organization_permissions.includes(perm);
const at = (me: Me, perm: string, branch: string) =>
  me.branches.some((b) => b.branch.id === branch && b.permissions.includes(perm));

function err(status: number, code: string, message: string, fields?: Record<string, string>) {
  return HttpResponse.json(
    {
      code,
      message,
      request_id: "mock-payment-checker",
      details: fields
        ? { fields: Object.entries(fields).map(([field, m]) => ({ field, message: m })) }
        : {},
    },
    { status },
  );
}

export function moneyOf(customerId: string): Money {
  let m = money.get(customerId);
  if (!m) {
    const first = mockCustomers()[0];
    const credits: Credit[] =
      first && first.id === customerId
        ? [
            {
              line_id: crypto.randomUUID(),
              held: "0.00",
              refunding: "0.00",
              payment_id: crypto.randomUUID(),
              document: "RCP-2026-00850",
              date: "2026-12-23",
              method: "mpesa",
              branch_id: branches.mombasa.id,
              branch_name: branches.mombasa.name,
              recorded_by_id: FINANCE_ID,
              open: "500.00",
              confirmation: "waiting",
              checked_by_name: null,
            },
          ]
        : [];
    m = { customer_id: customerId, available: "0.00", held: "0.00", waiting: "0.00", credits };
    money.set(customerId, m);
  }
  const sum = (waiting: boolean) =>
    m.credits
      .filter((c) => (c.confirmation === "waiting") === waiting)
      .reduce((s, c) => s + Number(c.open), 0)
      .toFixed(2);
  m.available = sum(false);
  m.waiting = sum(true);
  return m;
}

const CODE = /^[A-Z0-9]{10}$/;
const CUSTOMER_MESSAGE = /^([A-Z0-9]{10}) Confirmed\.\s*Ksh([\d,]+\.\d{2}) (?:sent|paid) to /;

function outcome(over: Partial<Check> & Pick<Check, "result" | "message">): Check {
  return {
    receipt_id: null,
    payment_id: null,
    payment_code: null,
    amount: null,
    expected: null,
    received_at_branch: null,
    used_by: null,
    used_at: null,
    tries_left: MAX_WRONG,
    ...over,
  };
}

export const paymentCheckerHandlers = [
  http.get("*/api/v1/payment-checker/devices", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    const all =
      org(me, "finance.payment_checker.manage") || org(me, "finance.payment_checker.approve");
    const rows = devices.filter(
      (d) => all || at(me, "finance.payment_accounts.manage", d.branch_id),
    );
    if (!all && !me.branches.some((b) => b.permissions.includes("finance.payment_accounts.manage")))
      return err(403, "FORBIDDEN", "missing permission finance.payment_checker.manage");
    return HttpResponse.json(rows);
  }),

  http.post("*/api/v1/payment-checker/devices", async ({ request }) => {
    const me = who(request);
    if (!me || !org(me, "finance.payment_checker.manage"))
      return err(403, "FORBIDDEN", "missing permission finance.payment_checker.manage");
    const body = (await request.json()) as Schemas["ProposeDeviceRequest"];
    if (!body.label?.trim())
      return err(422, "VALIDATION", "check the fields", { label: "is required" });
    const branch = Object.values(branches).find((b) => b.id === body.branch_id);
    const d = device({
      branch_id: branch?.id ?? branches.mombasa.id,
      branch_name: branch?.name ?? branches.mombasa.name,
      label: body.label.trim(),
      status: "proposed",
      opens_at: body.opens_at || "07:00",
      closes_at: body.closes_at || "20:00",
      proposed_by_id: me.user_id,
      proposed_by_name: me.display_name,
      approved_by_name: null,
      approved_at: null,
      paired_at: null,
      app_version: null,
      last_seen_at: null,
      version: 1,
    });
    devices.push(d);
    return HttpResponse.json(d, { status: 201 });
  }),

  http.post("*/api/v1/payment-checker/devices/:id/approve", ({ request, params }) => {
    const me = who(request);
    if (!me || !org(me, "finance.payment_checker.approve"))
      return err(403, "FORBIDDEN", "missing permission finance.payment_checker.approve");
    const d = devices.find((x) => x.id === params.id);
    if (!d) return err(404, "NOT_FOUND", "payment checker phone not found");
    if (d.proposed_by_id === me.user_id)
      return err(409, "SELF_APPROVAL", "someone other than who proposed the phone approves it");
    Object.assign(d, {
      status: "approved",
      approved_by_name: me.display_name,
      approved_at: new Date().toISOString(),
      pairing_expires_at: new Date(Date.now() + 86_400_000).toISOString(),
      version: d.version + 1,
    });
    return HttpResponse.json({ device: d, pairing_code: "40715283" });
  }),

  http.post("*/api/v1/payment-checker/devices/:id/cancel", async ({ request, params }) => {
    const me = who(request);
    if (
      !me ||
      !(org(me, "finance.payment_checker.manage") || org(me, "finance.payment_checker.approve"))
    )
      return err(403, "FORBIDDEN", "missing permission finance.payment_checker.manage");
    const d = devices.find((x) => x.id === params.id);
    if (!d) return err(404, "NOT_FOUND", "payment checker phone not found");
    const body = (await request.json()) as Schemas["CancelDeviceRequest"];
    if (!body.reason?.trim())
      return err(422, "VALIDATION", "check the fields", { reason: "is required" });
    Object.assign(d, {
      status: "cancelled",
      silent: false,
      cancelled_at: new Date().toISOString(),
      cancel_reason: body.reason.trim(),
      version: d.version + 1,
    });
    return HttpResponse.json(d);
  }),

  http.get("*/api/v1/payment-checker/senders", () => HttpResponse.json(senders)),
  http.put("*/api/v1/payment-checker/senders", async ({ request }) => {
    const body = (await request.json()) as Schemas["SenderRequest"];
    const found = senders.find((s) => s.sender === body.sender);
    if (found) found.active = body.active;
    else senders.push({ sender: body.sender, active: body.active });
    return HttpResponse.json(senders);
  }),

  http.get("*/api/v1/payment-checker/patterns", () => HttpResponse.json(patterns)),
  http.post("*/api/v1/payment-checker/patterns", async ({ request }) => {
    const body = (await request.json()) as Schemas["MessagePatternRequest"];
    if (!body.sample?.trim())
      return err(422, "VALIDATION", "check the fields", {
        sample:
          "paste a real message the pattern must read: patterns are never written from guesses",
      });
    let reads: boolean;
    try {
      reads = new RegExp(body.pattern ?? "").test(body.sample);
    } catch {
      return err(422, "VALIDATION", "check the fields", { pattern: "is not a valid pattern" });
    }
    if (!reads)
      return err(422, "VALIDATION", "check the fields", {
        sample: "the pattern does not read this message",
      });
    const p: Pattern = {
      id: crypto.randomUUID(),
      name: body.name ?? "",
      sender: body.sender ?? "MPESA",
      account_kind: body.account_kind === "gulf_bank" ? "gulf_bank" : "mpesa_till",
      pattern: body.pattern ?? "",
      date_order: body.date_order ?? "dmy",
      active: body.active,
      version: 1,
      updated_at: new Date().toISOString(),
    };
    patterns.push(p);
    return HttpResponse.json(p, { status: 201 });
  }),

  http.get("*/api/v1/payment-checker/unread", () =>
    HttpResponse.json(unread.filter((m) => !m.resolved_at)),
  ),
  http.post("*/api/v1/payment-checker/unread/:id/resolve", async ({ request, params }) => {
    const me = who(request);
    const m = unread.find((x) => x.id === params.id);
    if (!m) return err(404, "NOT_FOUND", "message not found");
    const body = (await request.json()) as Schemas["ResolveUnreadRequest"];
    Object.assign(m, {
      resolved_at: new Date().toISOString(),
      resolved_by_name: me?.display_name ?? null,
      resolve_note: body.note,
    });
    return HttpResponse.json(m);
  }),

  http.get("*/api/v1/payment-checker/stopped-sellers", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    const rows = [...wrong.entries()]
      .filter(([, n]) => n >= MAX_WRONG)
      .map(([userId, n]) => {
        const p = personas.find((x) => !("error" in x.me) && x.me.user_id === userId);
        return {
          user_id: userId,
          user_name: p?.name ?? "A seller",
          branch_id: branches.mombasa.id,
          branch_name: branches.mombasa.name,
          wrong_codes: n,
          last_try_at: new Date().toISOString(),
        };
      });
    return HttpResponse.json(rows);
  }),
  http.post("*/api/v1/payment-checker/stopped-sellers/clear", async ({ request }) => {
    const me = who(request);
    const body = (await request.json()) as Schemas["ClearStopRequest"];
    if (!me || !at(me, "finance.payment_accounts.manage", body.branch_id))
      return err(403, "FORBIDDEN", "missing permission finance.payment_accounts.manage");
    wrong.delete(body.user_id);
    return new HttpResponse(null, { status: 204 });
  }),

  http.get("*/api/v1/payment-receipts", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    const url = new URL(request.url);
    const branch = url.searchParams.get("branch_id");
    const status = url.searchParams.get("status");
    const finance = org(me, "finance.payment_checker.manage");
    if (!finance && (!branch || !at(me, "customers.payment.confirm", branch)))
      return err(403, "FORBIDDEN", "missing permission customers.payment.confirm");
    return HttpResponse.json(
      receipts
        .filter((r) => (!branch || r.branch_id === branch) && (!status || r.status === status))
        .map((r) => ({ ...r, code: finance ? r.code : null })),
    );
  }),

  http.post("*/api/v1/payment-receipts/check-code", async ({ request }) => {
    const me = who(request);
    const body = (await request.json()) as Schemas["CheckCodeRequest"];
    if (!me || !body.branch_id || !at(me, "customers.payment.confirm", body.branch_id))
      return err(403, "FORBIDDEN", "missing permission customers.payment.confirm");
    const tries = wrong.get(me.user_id ?? "") ?? 0;
    if (tries >= MAX_WRONG)
      return err(
        409,
        "CODES_STOPPED",
        "5 wrong codes today: the head of branch has been told and can let you try again",
      );
    const raw = (body.code ?? "").trim();
    const pasted = CUSTOMER_MESSAGE.exec(raw);
    const code = (pasted?.[1] ?? raw).toUpperCase();
    const miss = (result: Check["result"], message: string, extra: Partial<Check> = {}) => {
      wrong.set(me.user_id ?? "", tries + 1);
      return HttpResponse.json(
        outcome({ result, message, tries_left: MAX_WRONG - tries - 1, ...extra }),
      );
    };
    if (!CODE.test(code))
      return miss("unreadable", "That is not an M-Pesa code: 10 letters and digits.");
    const r = receipts.find((x) => x.code === code);
    if (!r)
      return miss(
        "not_seen",
        pasted
          ? "Not seen yet. Medina has not received this payment: the customer's message alone is not proof."
          : "Not seen yet. Medina has not received a payment with this code.",
      );
    if (r.status === "confirmed")
      return miss("code_used", `Code already used by ${r.confirmed_by_name}. Refused.`, {
        used_by: r.confirmed_by_name,
        used_at: r.confirmed_at,
      });
    paymentNo += 1;
    const paymentCode = `RCP-2026-00${paymentNo}`;
    const customer = mockCustomers().find((c) => c.id === body.customer_id);
    Object.assign(r, {
      status: "confirmed",
      customer_id: body.customer_id,
      customer_name: customer?.name ?? null,
      payment_id: crypto.randomUUID(),
      payment_code: paymentCode,
      confirmed_by_name: me.display_name,
      confirmed_at: new Date().toISOString(),
    });
    const m = moneyOf(body.customer_id ?? "");
    m.credits.push({
      line_id: crypto.randomUUID(),
      held: "0.00",
      refunding: "0.00",
      payment_id: r.payment_id,
      document: paymentCode,
      date: "2026-12-24",
      method: "mpesa",
      branch_id: r.branch_id,
      branch_name: r.branch_name,
      recorded_by_id: me.user_id,
      open: r.amount,
      confirmation: "receipt",
      checked_by_name: null,
    });
    wrong.delete(me.user_id ?? "");
    const elsewhere = r.branch_id !== body.branch_id ? r.branch_name : null;
    return HttpResponse.json(
      outcome({
        result: "confirmed",
        message: `Confirmed: KES ${r.amount} recorded as ${paymentCode}.${
          elsewhere ? ` It was paid to ${elsewhere}'s account and still counts.` : ""
        }`,
        receipt_id: r.id,
        payment_id: r.payment_id,
        payment_code: paymentCode,
        amount: r.amount,
        received_at_branch: elsewhere,
      }),
    );
  }),

  http.get("*/api/v1/customers/:id/money", ({ params }) =>
    HttpResponse.json(moneyOf(String(params.id))),
  ),

  http.post("*/api/v1/customer-payments/:id/hand-check", async ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    const body = (await request.json()) as Schemas["HandCheckRequest"];
    for (const [customerId, m] of money) {
      const c = m.credits.find((x) => x.payment_id === params.id);
      if (!c) continue;
      if (c.recorded_by_id === me.user_id)
        return err(409, "SELF_CHECK", "someone other than who recorded the payment checks it");
      if (!body.note?.trim())
        return err(422, "VALIDATION", "check the fields", { note: "say where you saw the money" });
      c.confirmation = "hand_checked";
      c.checked_by_name = me.display_name;
      return HttpResponse.json(moneyOf(customerId));
    }
    return err(404, "NOT_FOUND", "customer payment not found");
  }),
];
