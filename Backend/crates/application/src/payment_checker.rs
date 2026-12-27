//! The payment checker and confirmed money (plan `finance-revision` F2: 4.1, 4.5, 5A).
//!
//! - **Phones.** Finance proposes a company phone for a branch
//!   (`finance.payment_checker.manage`); the director approves it
//!   (`finance.payment_checker.approve`, never their own proposal) and is shown a one-time
//!   pairing code, valid for a day, to type on the phone. The phone trades the code for its
//!   own token; only hashes are kept. Either side may cancel at once.
//! - **Messages.** The phone sends what its approved senders sent the branch's account. A
//!   message from any other sender is refused and nothing of it is kept. The server reads each
//!   message with finance's patterns (5A.3.7): one that reads becomes a payment receipt; one
//!   that does not goes to the "not understood" list, balance removed. The same message, or
//!   the same M-Pesa code, sent twice makes one record.
//! - **Silence.** A paired phone not heard from for ten minutes inside its branch's opening
//!   hours is shown as silent.
//! - **The seller's check** (5A.4, `customers.payment.confirm` at the seller's branch): the
//!   code the customer reads out, or their whole message pasted. A waiting receipt with that
//!   code becomes the customer's payment at once, at the branch whose account received it,
//!   for what really arrived. A used code is refused with who used it and when; a code Medina
//!   has not received is "not seen yet", whatever the pasted message says. Five wrong codes in
//!   a day stop the seller until the head of branch clears them
//!   (`finance.payment_accounts.manage` there).
//! - **Confirmed money** (4.1): cash; a payment from a receipt; one matched to a statement
//!   line; a cleared cheque; one checked by hand (4.5, `customers.payment.check`, never by
//!   the person who recorded it). The rest is waiting. Worked out from the records each time.

use medina_domain::finance::payment_checker::{
    DateOrder, MAX_WRONG_CODES, Pattern, amount as read_amount, code_from_input, redact,
};
use medina_domain::identity::{BranchScope, Permission};
use medina_domain::shared::ids::{
    BranchId, CustomerId, CustomerPaymentId, PaymentCheckerDeviceId, PaymentMessagePatternId,
    PaymentReceiptId, UnreadPaymentMessageId, UserId,
};
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime, Time};

use crate::context::IdempotencyKey;
use crate::customer_payments::{PaymentInput, prepare_payment};
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::customer_payments::CustomerPaymentStore;
use crate::ports::finance::FinanceStore;
use crate::ports::payment_accounts::PaymentAccountStore;
use crate::ports::payment_checker::{
    AccountKind, CheckResult, CheckerDevice, CodeCheck, CodeCheckOutcome, CustomerMoney,
    DeviceApproval, DeviceConfig, DeviceSession, HandCheck, MessagePattern, MessageResult,
    NewDevice, NewReceipt, NewUnread, PatternValues, PaymentCheckerStore, Receipt, ReceiptStatus,
    Sender, StoppedSeller, UnreadMessage,
};
use crate::ports::store::OrganizationStore;
use crate::supplier_bills::fe;

/// The most messages a phone sends at once.
pub const MAX_BATCH: usize = 100;
/// How long a pairing code works.
pub const PAIRING_HOURS: i64 = 24;
/// The phone's `Authorization` scheme.
pub const DEVICE_SCHEME: &str = "Device";

pub fn sha256_hex(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// Eight digits from a random UUID: short enough to type on a phone, and it lives a day.
fn pairing_code() -> String {
    let n = u128::from_be_bytes(*uuid::Uuid::new_v4().as_bytes());
    format!("{:08}", n % 100_000_000)
}

/// 64 hex characters from two random UUIDs.
pub(crate) fn device_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

fn manage(principal: &Principal) -> AppResult<()> {
    principal.require(Permission::FinancePaymentCheckerManage)
}

fn sees_codes(principal: &Principal) -> bool {
    principal
        .access
        .has(Permission::FinancePaymentCheckerManage)
}

/// Finance and the director see every branch; a head of branch sees theirs
/// (`finance.payment_accounts.manage`). `None`: every branch.
fn status_reach(principal: &Principal) -> AppResult<Option<Vec<BranchId>>> {
    if principal
        .require(Permission::FinancePaymentCheckerManage)
        .or_else(|_| principal.require(Permission::FinancePaymentCheckerApprove))
        .is_ok()
    {
        return Ok(None);
    }
    principal.require_somewhere(Permission::FinancePaymentAccountsManage)?;
    Ok(match principal.access.branch_scope() {
        BranchScope::All => None,
        BranchScope::Only(set) => Some(set.iter().copied().collect()),
    })
}

fn within(reach: &Option<Vec<BranchId>>, branch: BranchId) -> bool {
    reach.as_ref().is_none_or(|b| b.contains(&branch))
}

fn clock(
    errors: &mut Vec<FieldError>,
    field: &'static str,
    raw: Option<&str>,
    default: Time,
) -> Time {
    match raw.map(str::trim).filter(|t| !t.is_empty()) {
        None => default,
        Some(t) => {
            let parsed = t
                .split_once(':')
                .and_then(|(h, m)| Some((h.parse::<u8>().ok()?, m.parse::<u8>().ok()?)))
                .and_then(|(h, m)| Time::from_hms(h, m, 0).ok());
            parsed.unwrap_or_else(|| {
                errors.push(fe(field, "must be a time, HH:MM"));
                default
            })
        }
    }
}

// ---------------------------------------------------------------------------------------
// Phones

pub async fn list_devices<S: PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
    branch: Option<BranchId>,
) -> AppResult<Vec<CheckerDevice>> {
    let reach = status_reach(principal)?;
    let all = store
        .list_devices(principal.organization_id(), branch)
        .await?;
    Ok(all
        .into_iter()
        .filter(|d| within(&reach, d.branch_id))
        .collect())
}

#[derive(Debug, Clone, Default)]
pub struct DeviceInput {
    pub branch: Option<BranchId>,
    pub label: Option<String>,
    pub opens_at: Option<String>,
    pub closes_at: Option<String>,
}

pub async fn propose_device<S: PaymentCheckerStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    input: DeviceInput,
) -> AppResult<CheckerDevice> {
    manage(principal)?;
    let mut errors = Vec::new();
    let label = match input.label.as_deref().map(str::trim) {
        None | Some("") => {
            errors.push(fe(
                "label",
                "is required: which phone, such as \"Till phone, Nairobi\"",
            ));
            None
        }
        Some(l) if l.chars().count() > 100 => {
            errors.push(fe("label", "is at most 100 characters"));
            None
        }
        Some(l) => Some(l.to_owned()),
    };
    if input.branch.is_none() {
        errors.push(fe("branch_id", "is required"));
    }
    let opens = clock(
        &mut errors,
        "opens_at",
        input.opens_at.as_deref(),
        Time::from_hms(7, 0, 0).unwrap_or(Time::MIDNIGHT),
    );
    let closes = clock(
        &mut errors,
        "closes_at",
        input.closes_at.as_deref(),
        Time::from_hms(20, 0, 0).unwrap_or(Time::MIDNIGHT),
    );
    if opens >= closes {
        errors.push(fe("closes_at", "is after the opening time"));
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let (Some(branch), Some(label)) = (input.branch, label) else {
        return Err(AppError::internal("checked device missing a field"));
    };
    store
        .get_branch(principal.organization_id(), branch)
        .await?
        .ok_or_else(|| AppError::field("branch_id", "no such branch"))?;
    let meta = principal.command(request_id, Some(key));
    store
        .propose_device(
            &meta,
            &NewDevice {
                id: PaymentCheckerDeviceId::new(),
                branch,
                label,
                opens_at: opens,
                closes_at: closes,
            },
        )
        .await
}

/// Approves a proposed phone and returns its pairing code, shown this once.
pub async fn approve_device<S: PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: PaymentCheckerDeviceId,
    expected_version: i32,
) -> AppResult<DeviceApproval> {
    principal.require(Permission::FinancePaymentCheckerApprove)?;
    let device = store
        .get_device(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("payment checker phone"))?;
    if device.proposed_by == principal.user_id {
        return Err(AppError::Precondition {
            code: "SELF_APPROVAL",
            message: "someone other than who proposed the phone approves it".into(),
        });
    }
    let code = pairing_code();
    let meta = principal.command(request_id, Some(key));
    store
        .approve_device(
            &meta,
            id,
            expected_version,
            &code,
            &sha256_hex(&code),
            OffsetDateTime::now_utc() + Duration::hours(PAIRING_HOURS),
        )
        .await
}

pub async fn cancel_device<S: PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: PaymentCheckerDeviceId,
    expected_version: i32,
    reason: Option<String>,
) -> AppResult<CheckerDevice> {
    manage(principal).or_else(|_| principal.require(Permission::FinancePaymentCheckerApprove))?;
    let reason = reason
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .ok_or_else(|| AppError::field("reason", "is required"))?;
    if reason.chars().count() > 500 {
        return Err(AppError::field("reason", "is at most 500 characters"));
    }
    let meta = principal.command(request_id, Some(key));
    store
        .cancel_device(&meta, id, expected_version, reason)
        .await
}

/// What a phone gets when it pairs: its token, shown this once, and what to read.
#[derive(Debug, Clone)]
pub struct Paired {
    pub token: String,
    pub config: DeviceConfig,
}

pub async fn pair_device<S: PaymentCheckerStore>(
    store: &S,
    code: &str,
    app_version: Option<&str>,
) -> AppResult<Paired> {
    let code = code.trim();
    if code.len() != 8 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::field(
            "pairing_code",
            "is the 8 digits the director was shown",
        ));
    }
    let version = app_version
        .map(str::trim)
        .filter(|v| !v.is_empty() && v.len() <= 50);
    let token = device_token();
    let session = store
        .pair_device(&sha256_hex(code), &sha256_hex(&token), version)
        .await?
        .ok_or_else(|| {
            AppError::Unauthenticated("the pairing code is wrong, used or expired".into())
        })?;
    let config = store.device_config(&session).await?;
    Ok(Paired { token, config })
}

/// The paired phone sending `token`, marked seen.
pub async fn authenticate_device<S: PaymentCheckerStore>(
    store: &S,
    token: &str,
    app_version: Option<&str>,
) -> AppResult<DeviceSession> {
    let token = token.trim();
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::Unauthenticated(
            "not a payment checker token".into(),
        ));
    }
    let version = app_version
        .map(str::trim)
        .filter(|v| !v.is_empty() && v.len() <= 50);
    store
        .device_by_token(&sha256_hex(token), version)
        .await?
        .ok_or_else(|| {
            AppError::Unauthenticated("this phone is not paired, or was cancelled".into())
        })
}

/// The phone checks in (every few minutes) and learns its senders and patterns.
pub async fn heartbeat<S: PaymentCheckerStore>(
    store: &S,
    session: &DeviceSession,
) -> AppResult<DeviceConfig> {
    store.device_config(session).await
}

#[derive(Debug, Clone)]
pub struct MessageInput {
    pub client_message_id: String,
    pub sender: String,
    pub text: String,
    pub received_at: OffsetDateTime,
}

/// Reads what the phone sent and records it (see the module notes).
pub async fn receive_messages<S: PaymentCheckerStore>(
    store: &S,
    session: &DeviceSession,
    messages: Vec<MessageInput>,
) -> AppResult<Vec<MessageResult>> {
    if messages.is_empty() || messages.len() > MAX_BATCH {
        return Err(AppError::field("messages", "send 1-100 messages at once"));
    }
    let mut errors = Vec::new();
    for (i, m) in messages.iter().enumerate() {
        let id = m.client_message_id.trim();
        if id.is_empty() || id.len() > 100 {
            errors.push(fe(
                format!("messages[{i}].client_message_id"),
                "is 1-100 characters",
            ));
        }
        if m.text.trim().is_empty() {
            errors.push(fe(format!("messages[{i}].text"), "is required"));
        }
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let config = store.device_config(session).await?;
    let patterns: Vec<(&MessagePattern, Pattern)> = config
        .patterns
        .iter()
        .filter(|p| p.active)
        .filter_map(|p| {
            let order = DateOrder::parse(&p.date_order)?;
            Pattern::new(&p.pattern, order)
                .ok()
                .map(|compiled| (p, compiled))
        })
        .collect();
    let order: Vec<String> = messages
        .iter()
        .map(|m| m.client_message_id.trim().to_owned())
        .collect();
    let mut results = Vec::new();
    let mut receipts = Vec::new();
    let mut unread = Vec::new();
    for m in messages {
        let client_message_id = m.client_message_id.trim().to_owned();
        let sender = m.sender.trim();
        if !config
            .senders
            .iter()
            .any(|s| s.eq_ignore_ascii_case(sender))
        {
            // 5A.3.2: never kept, not even the text.
            results.push(MessageResult {
                client_message_id,
                outcome: crate::ports::payment_checker::MessageOutcome::Refused,
            });
            continue;
        }
        let text = redact(m.text.trim());
        let read = patterns
            .iter()
            .filter(|(p, _)| p.sender.eq_ignore_ascii_case(sender))
            .find_map(|(p, compiled)| compiled.read(&text).map(|r| (*p, r)));
        match read {
            Some((pattern, payment)) => receipts.push(NewReceipt {
                id: PaymentReceiptId::new(),
                client_message_id,
                account_kind: pattern.account_kind,
                account_ref: payment.account.map(|a| a.chars().take(50).collect()),
                code: payment.code,
                amount: payment.amount,
                at_local: payment.at,
                received_at: m.received_at,
                payer: payment.payer,
                pattern: pattern.id,
            }),
            None => unread.push(NewUnread {
                id: UnreadPaymentMessageId::new(),
                client_message_id,
                sender: sender.to_owned(),
                text,
                received_at: m.received_at,
            }),
        }
    }
    results.extend(store.record_messages(session, &receipts, &unread).await?);
    // In the order the phone sent them.
    let mut sorted = Vec::with_capacity(results.len());
    for id in order {
        if let Some(i) = results.iter().position(|r| r.client_message_id == id) {
            sorted.push(results.swap_remove(i));
        }
    }
    Ok(sorted)
}

// ---------------------------------------------------------------------------------------
// Senders, patterns and the "not understood" list (finance)

pub async fn list_senders<S: PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Vec<Sender>> {
    manage(principal)?;
    store.list_senders(principal.organization_id()).await
}

pub async fn write_sender<S: PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    sender: &str,
    active: bool,
) -> AppResult<Vec<Sender>> {
    manage(principal)?;
    let sender = sender.trim();
    let ok = (2..=30).contains(&sender.len())
        && sender
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" ._+-".contains(&b));
    if !ok {
        return Err(AppError::field(
            "sender",
            "is the sender's name as the phone shows it, 2-30 letters or digits",
        ));
    }
    let meta = principal.command(request_id, Some(key));
    store.write_sender(&meta, sender, active).await
}

pub async fn list_patterns<S: PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Vec<MessagePattern>> {
    manage(principal)?;
    store.list_patterns(principal.organization_id()).await
}

#[derive(Debug, Clone, Default)]
pub struct PatternInput {
    pub name: Option<String>,
    pub sender: Option<String>,
    pub account_kind: Option<String>,
    pub pattern: Option<String>,
    pub date_order: Option<String>,
    pub active: bool,
    /// A sample message the pattern must read, to save it.
    pub sample: Option<String>,
}

/// Checks a pattern: it compiles, has an `amount` group, and reads the sample finance pasted.
pub fn pattern_values(input: &PatternInput) -> AppResult<PatternValues> {
    let mut errors = Vec::new();
    let name = input.name.as_deref().map(str::trim).unwrap_or_default();
    if name.is_empty() || name.chars().count() > 100 {
        errors.push(fe("name", "is 1-100 characters"));
    }
    let sender = input.sender.as_deref().map(str::trim).unwrap_or_default();
    if sender.is_empty() {
        errors.push(fe("sender", "is required"));
    }
    let kind = input.account_kind.as_deref().and_then(AccountKind::parse);
    if kind.is_none() {
        errors.push(fe("account_kind", "is mpesa_till or gulf_bank"));
    }
    let order_text = input
        .date_order
        .as_deref()
        .map(str::trim)
        .filter(|o| !o.is_empty())
        .unwrap_or("dmy");
    let order = DateOrder::parse(order_text);
    if order.is_none() {
        errors.push(fe("date_order", "is dmy, mdy or ymd"));
    }
    let pattern = input.pattern.as_deref().unwrap_or_default();
    let compiled = order.and_then(|o| match Pattern::new(pattern, o) {
        Ok(c) => Some(c),
        Err(e) => {
            errors.push(fe("pattern", e.0));
            None
        }
    });
    let sample = input
        .sample
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (sample, &compiled) {
        (None, _) => errors.push(fe(
            "sample",
            "paste a real message the pattern must read: patterns are never written from guesses",
        )),
        (Some(s), Some(c)) if c.read(&redact(s)).is_none() => {
            errors.push(fe("sample", "the pattern does not read this message"));
        }
        _ => {}
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let Some(kind) = kind else {
        return Err(AppError::internal("checked pattern missing a field"));
    };
    Ok(PatternValues {
        name: name.to_owned(),
        sender: sender.to_owned(),
        account_kind: kind,
        pattern: pattern.to_owned(),
        date_order: order_text.to_owned(),
        active: input.active,
    })
}

pub async fn write_pattern<S: PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Option<PaymentMessagePatternId>,
    expected_version: Option<i32>,
    input: PatternInput,
) -> AppResult<MessagePattern> {
    manage(principal)?;
    let values = pattern_values(&input)?;
    if id.is_some() != expected_version.is_some() {
        return Err(AppError::field(
            "expected_version",
            "is required to change a pattern",
        ));
    }
    let meta = principal.command(request_id, Some(key));
    store
        .write_pattern(&meta, id.unwrap_or_default(), expected_version, &values)
        .await
}

pub async fn list_unread<S: PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
    open_only: bool,
) -> AppResult<Vec<UnreadMessage>> {
    manage(principal)?;
    store
        .list_unread(principal.organization_id(), open_only)
        .await
}

pub async fn resolve_unread<S: PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: UnreadPaymentMessageId,
    note: Option<String>,
) -> AppResult<UnreadMessage> {
    manage(principal)?;
    let note = note
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.chars().count() <= 500)
        .ok_or_else(|| AppError::field("note", "say what was done with it, 1-500 characters"))?;
    let meta = principal.command(request_id, Some(key));
    store.resolve_unread(&meta, id, note).await
}

// ---------------------------------------------------------------------------------------
// Receipts and the seller's check

/// The branch's receipts. Sellers see amount, time and account, never the code (5A.4.2).
pub async fn list_receipts<S: PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
    branch: Option<BranchId>,
    status: Option<ReceiptStatus>,
) -> AppResult<Vec<Receipt>> {
    if !sees_codes(principal) {
        let branch = branch.ok_or_else(|| AppError::field("branch_id", "is required"))?;
        principal.require_at(Permission::CustomersPaymentConfirm, branch)?;
    }
    let mut rows = store
        .list_receipts(principal.organization_id(), branch, status, 200)
        .await?;
    if !sees_codes(principal) {
        for r in &mut rows {
            r.code = None;
        }
    }
    Ok(rows)
}

#[derive(Debug, Clone, Default)]
pub struct CodeInput {
    /// The seller's branch.
    pub branch: Option<BranchId>,
    pub customer: Option<CustomerId>,
    /// The code the customer read out, or their whole message.
    pub code: Option<String>,
    /// What the customer says they paid, when known.
    pub expected_amount: Option<String>,
}

/// The seller's check (5A.4).
pub async fn check_code<
    S: PaymentCheckerStore
        + CustomerPaymentStore
        + FinanceStore
        + PaymentAccountStore
        + OrganizationStore,
>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    input: CodeInput,
) -> AppResult<CodeCheckOutcome> {
    let org = principal.organization_id();
    let mut errors = Vec::new();
    if input.branch.is_none() {
        errors.push(fe("branch_id", "is required"));
    }
    if input.customer.is_none() {
        errors.push(fe("customer_id", "is required"));
    }
    let raw = input.code.as_deref().map(str::trim).unwrap_or_default();
    if raw.is_empty() {
        errors.push(fe(
            "code",
            "type the code the customer reads out, or paste their message",
        ));
    }
    if raw.chars().count() > 1000 {
        errors.push(fe("code", "is at most 1000 characters"));
    }
    let expected = match input
        .expected_amount
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
    {
        None => None,
        Some(a) => {
            let m = read_amount(a);
            if m.is_none() {
                errors.push(fe("expected_amount", "must be an amount, such as 2040.00"));
            }
            m
        }
    };
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let (Some(branch), Some(customer)) = (input.branch, input.customer) else {
        return Err(AppError::internal("checked code missing a field"));
    };
    principal.require_at(Permission::CustomersPaymentConfirm, branch)?;
    let wrong = store.wrong_codes(org, principal.user_id).await?;
    if wrong >= MAX_WRONG_CODES {
        return Err(AppError::Precondition {
            code: "CODES_STOPPED",
            message: format!(
                "{MAX_WRONG_CODES} wrong codes today: the head of branch has been told and \
                 can let you try again"
            ),
        });
    }
    store
        .paying_customer(org, customer)
        .await?
        .ok_or_else(|| AppError::field("customer_id", "no such customer"))?;
    let meta = principal.command(request_id, Some(key));
    let Some((code, message)) = code_from_input(raw) else {
        return store
            .check_code(
                &meta,
                &CodeCheck {
                    branch,
                    customer,
                    code: None,
                    receipt: None,
                    expected,
                    from_message: false,
                },
            )
            .await;
    };
    // A pasted message gives what the customer says they paid; what they typed wins.
    let expected = expected.or_else(|| message.as_ref().map(|m| m.amount));
    let receipt = match store.receipt_by_code(org, &code).await? {
        Some(r) if r.status == ReceiptStatus::Waiting => {
            let payment = prepare_payment(
                store,
                principal,
                PaymentInput {
                    customer: Some(customer),
                    branch: Some(r.branch_id),
                    method: Some(r.account_kind.method().as_str().to_owned()),
                    date: Some(r.received_on.to_string()),
                    amount: Some(r.amount.to_string()),
                    reference: Some(code.clone()),
                    paid_by: r.payer_name.clone(),
                    note: Some(format!(
                        "Confirmed from the {} receipt by the customer's code",
                        match r.account_kind {
                            AccountKind::MpesaTill => "till",
                            AccountKind::GulfBank => "Gulf account",
                        }
                    )),
                    by_code: true,
                    ..PaymentInput::default()
                },
            )
            .await?;
            Some((r.id, payment))
        }
        _ => None,
    };
    store
        .check_code(
            &meta,
            &CodeCheck {
                branch,
                customer,
                code: Some(code),
                receipt,
                expected,
                from_message: message.is_some(),
            },
        )
        .await
}

/// Sellers stopped after five wrong codes, for the head of their branch.
pub async fn stopped_sellers<S: PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Vec<StoppedSeller>> {
    let reach = status_reach(principal)?;
    store
        .stopped_sellers(principal.organization_id(), reach)
        .await
}

pub async fn clear_stop<S: PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    branch: BranchId,
    user: UserId,
) -> AppResult<()> {
    principal.require_at(Permission::FinancePaymentAccountsManage, branch)?;
    let meta = principal.command(request_id, Some(key));
    store.clear_stop(&meta, branch, user).await
}

// ---------------------------------------------------------------------------------------
// Confirmed money

pub async fn customer_money<S: PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
    customer: CustomerId,
) -> AppResult<CustomerMoney> {
    principal
        .require(Permission::FinanceRead)
        .or_else(|_| principal.require(Permission::FinanceManage))
        .or_else(|_| principal.require_somewhere(Permission::CustomersRead))?;
    store
        .customer_money(principal.organization_id(), customer)
        .await
}

/// Marks a payment checked by hand (4.5).
pub async fn check_by_hand<S: PaymentCheckerStore + CustomerPaymentStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    payment: CustomerPaymentId,
    note: Option<String>,
) -> AppResult<CustomerMoney> {
    let org = principal.organization_id();
    let found = store
        .get_payment(org, payment)
        .await?
        .ok_or(AppError::NotFound("customer payment"))?;
    principal.require_at(Permission::CustomersPaymentCheck, found.branch_id)?;
    if found.recorded_by == principal.user_id {
        return Err(AppError::Precondition {
            code: "SELF_CHECK",
            message: "someone other than who recorded the payment checks it".into(),
        });
    }
    let note = note
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.chars().count() <= 500)
        .ok_or_else(|| {
            AppError::field(
                "note",
                "say where you saw the money in Medina's own account, 1-500 characters",
            )
        })?;
    let meta = principal.command(request_id, Some(key));
    store
        .check_by_hand(
            &meta,
            &HandCheck {
                payment,
                note: note.to_owned(),
            },
        )
        .await
}

/// The outcome a store returns when a check finds nothing usable.
pub fn not_found_outcome(
    result: CheckResult,
    tries_left: i64,
    from_message: bool,
) -> CodeCheckOutcome {
    let message = match result {
        CheckResult::Unreadable => {
            "That is not an M-Pesa code: 10 letters and digits, such as QA00TEST01.".to_owned()
        }
        _ if from_message => "Not seen yet. Medina has not received this payment: the \
                              customer's message alone is not proof. Wait, or ask someone to \
                              check Medina's own account."
            .to_owned(),
        _ => "Not seen yet. Medina has not received a payment with this code. Wait, or ask \
              someone to check Medina's own account."
            .to_owned(),
    };
    CodeCheckOutcome {
        result,
        message,
        receipt_id: None,
        payment_id: None,
        payment_code: None,
        amount: None,
        expected: None,
        received_at_branch: None,
        used_by: None,
        used_at: None,
        tries_left,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "QA00TEST01 Confirmed. Ksh2,040.00 sent to Gulf African Bank-Paybill for account 0900364801 on 6/10/26 at 10:29 AM New M-PESA balance is Ksh1,234.56.";
    const TEST_PATTERN: &str = r"^(?P<code>[A-Z0-9]{10}) Confirmed\.\s*Ksh(?P<amount>[\d,]+\.\d{2}) sent to .+? for account (?P<account>\S+) on (?P<date>\d{1,2}/\d{1,2}/\d{2}) at (?P<time>\d{1,2}:\d{2} [AP]M)";

    fn input(sample: Option<&str>) -> PatternInput {
        PatternInput {
            name: Some("Test".into()),
            sender: Some("MPESA".into()),
            account_kind: Some("gulf_bank".into()),
            pattern: Some(TEST_PATTERN.into()),
            date_order: None,
            active: true,
            sample: sample.map(Into::into),
        }
    }

    #[test]
    fn a_pattern_is_saved_only_with_a_sample_it_reads() {
        assert!(pattern_values(&input(Some(SAMPLE))).is_ok());
        assert!(pattern_values(&input(None)).is_err());
        assert!(pattern_values(&input(Some("Some other text"))).is_err());
        let mut no_amount = input(Some(SAMPLE));
        no_amount.pattern = Some(r"^(?P<code>[A-Z0-9]{10})".into());
        assert!(pattern_values(&no_amount).is_err());
    }

    #[test]
    fn codes_and_tokens_have_the_expected_shape() {
        let code = pairing_code();
        assert_eq!(code.len(), 8);
        assert!(code.bytes().all(|b| b.is_ascii_digit()));
        let token = device_token();
        assert_eq!(token.len(), 64);
        assert_ne!(token, device_token());
        assert_eq!(sha256_hex("x").len(), 64);
    }

    #[test]
    fn clock_reads_hours_and_minutes() {
        let mut errors = Vec::new();
        assert_eq!(
            clock(&mut errors, "opens_at", Some("07:30"), Time::MIDNIGHT),
            Time::from_hms(7, 30, 0).expect("time")
        );
        assert!(errors.is_empty());
        clock(&mut errors, "opens_at", Some("7.30"), Time::MIDNIGHT);
        assert_eq!(errors.len(), 1);
    }
}
