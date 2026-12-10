//! Sales invoices from deliveries (plan `finance` phase 7.1–7.3), through the application and
//! the database (the invoice routes come with 7.4): drafts generated once from deliveries,
//! even by concurrent calls; issue posts INV-<year>-<n> to the ledger; cancelling a draft or
//! reversing an invoice frees its deliveries; a customer known by an uploaded balance waits
//! for its opening invoices (Q4); a closed month refuses; and credit used is always the
//! ledger balance plus what is not yet invoiced, with VAT (Q3).
//!
//! Fixtures are synthetic ("Synthinv"); prices and rates are test values.

use std::hash::{DefaultHasher, Hash, Hasher};

use axum::http::StatusCode;
use medina_application::context::{Actor, CommandMeta, IdempotencyKey};
use medina_application::identity::{Principal, authenticate};
use medina_application::inventory::post_stock;
use medina_application::ports::inventory::{BatchRef, NewPosting, PostingLine, PostingSource};
use medina_application::ports::invoicing::SalesInvoice;
use medina_application::{AppError, finance_settings, invoicing, settings};
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::finance::invoice::{InvoiceStatus, InvoicingInput, ProductTaxCodeInput};
use medina_domain::inventory::{Expiry, LotNumber, PostingKind, StockBucket};
use medina_domain::settings::{ProposalAction, SettingKey};
use medina_domain::shared::ids::{LocationId, SalesInvoiceId, SkuId};
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const ORDERS: &str = "/api/v1/sales-orders";
const WH: &str = "/api/v1/warehouse";
const CHANGES: &str = "/api/v1/price-changes";
const PROPOSALS: &str = "/api/v1/settings/pricing/proposals";
const TAX: &str = "/api/v1/settings/finance-tax";

fn id(v: &Value) -> String {
    v["id"].as_str().expect("id").to_owned()
}

fn version(v: &Value) -> i64 {
    v["version"].as_i64().expect("version")
}

fn key(k: &str) -> IdempotencyKey {
    let mut h = DefaultHasher::new();
    k.hash(&mut h);
    IdempotencyKey {
        key: k.to_owned(),
        request_hash: format!("{:064x}", h.finish()),
    }
}

fn code_of(e: &AppError) -> &'static str {
    match e {
        AppError::Precondition { code, .. } => code,
        AppError::InvalidState(_) => "INVALID_STATE",
        _ => "OTHER",
    }
}

struct Floor {
    w: World,
    product: Uuid,
    /// Counted in tablets, sold by the box of 100.
    sku: Uuid,
    store: LocationId,
    seller: TestUser,
    /// branch_manager at MAIN: opens customers.
    head: TestUser,
    finance: TestUser,
    director: TestUser,
    clerk: Principal,
    /// The finance officer and the director, as the application sees them.
    fin: Principal,
    dir: Principal,
}

impl Floor {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool.clone()).await;
        let cat = Catalogue::new(&w).await;
        let mf = cat
            .approved("manufacturers", json!({"name": "Synthinv Maker Ltd"}))
            .await;
        let product = cat
            .approved(
                "products",
                json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Synthinv"}),
            )
            .await;
        let sku = cat
            .approved(
                "skus",
                json!({"product_id": product["id"], "base_unit": "tablet", "presentation": "box"}),
            )
            .await;
        cat.approved(
            "uoms",
            json!({"sku_id": sku["id"], "unit_code": "box", "numerator": 100,
                   "can_sell": true, "can_purchase": true}),
        )
        .await;
        let main = [w.main.id];
        let store_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type)
             VALUES ($1, $2, $3, 'MAIN.IV-STORE', 'MAIN.IV-STORE', 'store')",
        )
        .bind(store_id)
        .bind(w.org.id.as_uuid())
        .bind(w.main.id.as_uuid())
        .execute(&pool)
        .await
        .expect("location");
        let principal = |token: String| {
            let w = &w;
            async move {
                authenticate(&verifier(), &w.directory, &token, Some(w.org.id))
                    .await
                    .expect("principal")
            }
        };
        let clerk_user = w
            .user("clerk@example.test", &["receiving_clerk"], &main)
            .await;
        let finance = w
            .user("fin@example.test", &["finance_officer"], &main)
            .await;
        let director = w
            .user(
                "dir@example.test",
                &["director"],
                &[w.main.id, w.br_a.id, w.br_b.id],
            )
            .await;
        let floor = Self {
            product: id(&product).parse().expect("uuid"),
            sku: id(&sku).parse().expect("uuid"),
            store: LocationId::from_uuid(store_id),
            seller: w.user("seller@example.test", &["sales_clerk"], &main).await,
            head: w
                .user("head@example.test", &["branch_manager"], &main)
                .await,
            clerk: principal(clerk_user.token.clone()).await,
            fin: principal(finance.token.clone()).await,
            dir: principal(director.token.clone()).await,
            finance,
            director,
            w,
        };
        floor.prices().await;
        floor
    }

    async fn post(
        &self,
        user: &TestUser,
        path: &str,
        key: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        Call::post(path)
            .token(&user.token)
            .idempotency(key)
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn customer(&self, name: &str) -> String {
        let (s, c) = self
            .post(
                &self.head,
                "/api/v1/customers",
                &format!("customer-{}", name.replace(' ', "-")),
                json!({
                    "name": name, "customer_type": "pharmacy",
                    "home_branch_id": self.w.main.id, "price_level": "wholesale",
                    "payment_terms": "days30",
                    "kra_pin": if name == "Example Pharmacy" { json!("P051234567X") } else { Value::Null },
                    "addresses": [{"label": "Shop", "address": "1 Example Road",
                                   "town": "Mombasa", "is_default": true}],
                }),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{c}");
        id(&c)
    }

    /// Pricing settings and the organization list at 320.00 a box.
    async fn prices(&self) {
        let (s, p) = self
            .post(
                &self.finance,
                PROPOSALS,
                "settings",
                json!({"value": {"markup_basis": "markup", "min_markup_main_to_branch": "2",
                                 "min_markup_branch_selling": "10", "margin_flag_below": "15",
                                 "rounding": "half_up_whole_shilling"},
                       "comment": "BD-04"}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{p}");
        for (who, step) in [(&self.finance, "submit"), (&self.director, "approve")] {
            let (s, body) = self
                .post(
                    who,
                    &format!("{PROPOSALS}/{}/{step}", id(&p)),
                    &format!("settings-{step}"),
                    json!({}),
                )
                .await;
            assert_eq!(s, StatusCode::OK, "{body}");
        }
        sqlx::query(
            "INSERT INTO sku_costs (organization_id, sku_id, average_cost, version)
             VALUES ($1, $2, 2.48, 1)",
        )
        .bind(self.w.org.id.as_uuid())
        .bind(self.sku)
        .execute(&self.w.pool)
        .await
        .expect("cost");
        let today = self.today().await;
        let (s, mut change) = self
            .post(
                &self.finance,
                CHANGES,
                "org-list",
                json!({"sku_id": self.sku, "effective_from": today, "reason": "List price",
                       "lines": [{"level": "wholesale", "unit_code": "box", "price": "320"}]}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{change}");
        for (who, step) in [(&self.finance, "submit"), (&self.director, "approve")] {
            let (s, body) = self
                .post(
                    who,
                    &format!("{CHANGES}/{}/{step}", id(&change)),
                    &format!("org-{step}"),
                    json!({"expected_version": version(&change)}),
                )
                .await;
            assert_eq!(s, StatusCode::OK, "{body}");
            change = body;
        }
    }

    /// Tax codes S16 (16% from 2021), Z0, EX and WHV2, approved through the API.
    async fn tax(&self) {
        let (s, draft) = self
            .post(
                &self.finance,
                &format!("{TAX}/proposals"),
                "tax",
                json!({"comment": "Sample rates", "value": {"codes": [
                    {"code": "S16", "name": "VAT standard", "kind": "vat_standard",
                     "rates": [{"rate": "16", "valid_from": "2021-01-01"}],
                     "account_code": "2200", "input_account_code": "1300"},
                    {"code": "Z0", "name": "Zero-rated", "kind": "vat_zero",
                     "rates": [{"rate": "0", "valid_from": "2021-01-01"}], "account_code": "2200"},
                    {"code": "EX", "name": "Exempt", "kind": "vat_exempt", "rates": []},
                    {"code": "WHV2", "name": "Withholding VAT", "kind": "withholding_vat",
                     "rates": [{"rate": "2", "valid_from": "2021-01-01"}], "account_code": "1150"}
                ]}}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{draft}");
        for (who, step) in [(&self.finance, "submit"), (&self.director, "approve")] {
            let (s, body) = self
                .post(
                    who,
                    &format!("{TAX}/proposals/{}/{step}", id(&draft)),
                    &format!("tax-{step}"),
                    json!({}),
                )
                .await;
            assert_eq!(s, StatusCode::OK, "{body}");
        }
    }

    /// Invoicing settings, proposed by finance and approved by the director.
    async fn invoicing(&self, name: &str, input: InvoicingInput) -> Result<(), AppError> {
        let p = finance_settings::propose_invoicing(
            &self.w.directory,
            &self.fin,
            None,
            key(&format!("{name}-propose")),
            &input,
            Some("Provisional defaults (BD-05)"),
        )
        .await?;
        for (who, action, step) in [
            (&self.fin, ProposalAction::Submit, "submit"),
            (&self.dir, ProposalAction::Approve, "approve"),
        ] {
            settings::step_proposal(
                &self.w.directory,
                who,
                None,
                key(&format!("{name}-{step}")),
                SettingKey::FinanceInvoicing,
                p.id,
                action,
                None,
            )
            .await
            .expect("step");
        }
        Ok(())
    }

    fn defaults() -> InvoicingInput {
        InvoicingInput {
            default_tax_code: "S16".into(),
            rounding: "per_line".into(),
            invoice_timing: "per_delivery".into(),
            etims_enabled: false,
            products: Vec::new(),
        }
    }

    async fn today(&self) -> String {
        sqlx::query_scalar(
            "SELECT ((now() AT TIME ZONE timezone)::date)::text FROM branches WHERE id = $1",
        )
        .bind(self.w.main.id.as_uuid())
        .fetch_one(&self.w.pool)
        .await
        .expect("date")
    }

    /// Receives `boxes` boxes of `lot` at the MAIN store, available.
    async fn receive(&self, lot: &str, boxes: i64) {
        let posting = NewPosting {
            site: self.w.main.id,
            kind: PostingKind::Receipt,
            source: PostingSource {
                kind: "goods_receipt".into(),
                id: Uuid::now_v7(),
            },
            reason: None,
            lines: vec![PostingLine {
                location_id: self.store,
                sku_id: SkuId::from_uuid(self.sku),
                batch: BatchRef::Lot {
                    lot_number: LotNumber::parse(lot).expect("lot"),
                    expiry: Expiry::parse("2031-06-30").expect("expiry"),
                    manufactured_on: None,
                },
                bucket: StockBucket::Available,
                quantity: boxes,
                unit: UnitCode::parse("unit", "box").expect("unit"),
            }],
        };
        let meta = CommandMeta {
            organization_id: self.w.org.id,
            actor: Actor::User {
                user_id: self.clerk.user_id,
                session_id: None,
            },
            request_id: None,
            idempotency: None,
        };
        post_stock(&self.w.directory, &self.clerk, &meta, &posting)
            .await
            .expect("receipt");
    }

    /// A confirmed collect order for `boxes` boxes, handed over at the counter.
    async fn delivered(&self, key: &str, customer: &str, boxes: i64) -> Value {
        let order = self.confirmed(key, customer, boxes).await;
        let (s, now) = Call::get(format!("{WH}/orders/{}", id(&order)))
            .token(&self.seller.token)
            .send(&self.w.app)
            .await;
        assert_eq!(s, StatusCode::OK, "{now}");
        let (s, handed) = self
            .post(
                &self.seller,
                &format!("{WH}/orders/{}/hand-over", id(&order)),
                &format!("{key}-hand"),
                json!({"expected_version": version(&now)}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{handed}");
        order
    }

    async fn confirmed(&self, key: &str, customer: &str, boxes: i64) -> Value {
        let (s, o) = self
            .post(
                &self.seller,
                ORDERS,
                key,
                json!({"customer_id": customer, "site_id": self.w.main.id,
                       "channel": "phone", "source_reference": "0700 000 000",
                       "fulfilment": "collect",
                       "lines": [{"sku_id": self.sku, "unit_code": "box", "quantity": boxes}]}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{o}");
        let (s, confirmed) = self
            .post(
                &self.seller,
                &format!("{ORDERS}/{}/confirm", id(&o)),
                &format!("{key}-confirm"),
                json!({"expected_version": version(&o)}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{confirmed}");
        confirmed
    }

    async fn generate(&self, k: &str) -> Result<Vec<SalesInvoiceId>, AppError> {
        invoicing::generate_drafts(&self.w.directory, &self.fin, None, key(k)).await
    }

    async fn invoice(&self, id: SalesInvoiceId) -> SalesInvoice {
        invoicing::get_invoice(&self.w.directory, &self.fin, id)
            .await
            .expect("invoice")
    }

    async fn issue(&self, k: &str, id: SalesInvoiceId) -> Result<SalesInvoice, AppError> {
        let v = self.invoice(id).await.version;
        invoicing::issue_invoice(&self.w.directory, &self.fin, None, key(k), id, v).await
    }

    async fn cancel(&self, id: SalesInvoiceId) -> SalesInvoice {
        let v = self.invoice(id).await.version;
        invoicing::cancel_draft(&self.w.directory, &self.fin, None, id, v, "Wrong customer")
            .await
            .expect("cancel")
    }

    async fn reverse(&self, k: &str, invoice: &SalesInvoice) {
        let entry = invoice.entry_id.expect("entry");
        let (s, body) = self
            .post(
                &self.finance,
                &format!("/api/v1/finance/entries/{}/reverse", entry.as_uuid()),
                k,
                json!({"entry_date": self.today().await, "reason": "Invoiced in error"}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{body}");
    }

    /// The customer's credit: (balance or null, open orders, used).
    async fn credit(&self, customer: &str) -> (Value, String, String) {
        let (s, c) = Call::get(format!("/api/v1/customers/{customer}"))
            .token(&self.finance.token)
            .send(&self.w.app)
            .await;
        assert_eq!(s, StatusCode::OK, "{c}");
        let c = &c["credit"];
        (
            c["balance"].clone(),
            c["open_orders"].as_str().expect("open").to_owned(),
            c["used"].as_str().expect("used").to_owned(),
        )
    }

    /// Credit used is the ledger balance plus what is not invoiced, and both are as given.
    async fn credit_is(&self, customer: &str, ledger: &str, open: &str) {
        let (balance, open_orders, used) = self.credit(customer).await;
        let balance = balance.as_str().unwrap_or("0.00").to_owned();
        assert_eq!((balance.as_str(), open_orders.as_str()), (ledger, open));
        let sum = |a: &str, b: &str| {
            let cents = |s: &str| s.replace('.', "").parse::<i64>().expect("cents");
            cents(a) + cents(b)
        };
        assert_eq!(
            sum(&balance, &open_orders),
            sum(&used, "0.00"),
            "used = balance + open"
        );
    }

    async fn drafts(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM sales_invoices WHERE status = 'draft'")
            .fetch_one(&self.w.pool)
            .await
            .expect("drafts")
    }

    /// Per order line: live invoiced quantity never passes the delivered quantity, and no
    /// delivery is on two live lines.
    async fn invoiced_within_delivered(&self) {
        let over: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sales_order_lines l
             WHERE (SELECT COALESCE(sum(il.quantity), 0) FROM sales_invoice_lines il
                    WHERE il.order_id = l.order_id AND il.order_line_no = l.line_no
                      AND il.released_at IS NULL) > l.delivered_quantity",
        )
        .fetch_one(&self.w.pool)
        .await
        .expect("over");
        let twice: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM (SELECT delivery_id FROM sales_invoice_lines
                                   WHERE released_at IS NULL GROUP BY delivery_id
                                   HAVING count(*) > 1) x",
        )
        .fetch_one(&self.w.pool)
        .await
        .expect("twice");
        assert_eq!((over, twice), (0, 0));
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn deliveries_are_invoiced_once_issued_to_the_ledger_and_freed_by_cancel_or_reversal(
    pool: PgPool,
) {
    let f = Floor::new(pool).await;
    let customer = f.customer("Example Pharmacy").await;
    f.receive("LOT-1", 10).await;

    // Nothing is invoiced before the tax codes and the invoicing settings are approved.
    assert_eq!(
        code_of(&f.generate("g0").await.unwrap_err()),
        "TAX_SETTINGS_NOT_APPROVED"
    );
    f.tax().await;
    assert_eq!(
        code_of(&f.generate("g0b").await.unwrap_err()),
        "INVOICING_SETTINGS_NOT_APPROVED"
    );
    // A withholding code is not a sales code; an unknown product is refused.
    let mut bad = Floor::defaults();
    bad.default_tax_code = "WHV2".into();
    bad.products = vec![ProductTaxCodeInput {
        product_id: Uuid::now_v7().to_string(),
        tax_code: "EX".into(),
    }];
    let AppError::Validation(errors) = f.invoicing("bad", bad).await.unwrap_err() else {
        panic!("validation");
    };
    let fields: Vec<&str> = errors.iter().map(|e| e.field.as_str()).collect();
    assert_eq!(
        fields,
        ["value.default_tax_code", "value.products[0].product_id"]
    );
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    // The finance officer generates; a seller does not.
    let seller = authenticate(
        &verifier(),
        &f.w.directory,
        &f.seller.token,
        Some(f.w.org.id),
    )
    .await
    .expect("seller");
    assert!(matches!(
        invoicing::generate_drafts(&f.w.directory, &seller, None, key("g-seller")).await,
        Err(AppError::Forbidden(_))
    ));

    // Delivered: 2 boxes at 320.00 = 640.00, VAT 102.40, counted with VAT until invoiced.
    let order = f.delivered("order-1", &customer, 2).await;
    f.credit_is(&customer, "0.00", "742.40").await;

    // Eight generations at once make one draft.
    let mut set = tokio::task::JoinSet::new();
    for i in 0..8 {
        let (dir, fin) = (f.w.directory.clone(), f.fin.clone());
        set.spawn(async move {
            invoicing::generate_drafts(&dir, &fin, None, key(&format!("g-par-{i}"))).await
        });
    }
    let mut made = Vec::new();
    while let Some(r) = set.join_next().await {
        made.extend(r.expect("task").expect("generate"));
    }
    assert_eq!(made.len(), 1, "one draft from eight calls");
    assert_eq!(f.drafts().await, 1);
    f.invoiced_within_delivered().await;
    // Generating again makes nothing; a replay answers with the first call's drafts.
    assert_eq!(f.generate("g-again").await.expect("again"), []);
    assert!(f.generate("g-par-3").await.expect("replay").len() <= 1);

    let draft = f.invoice(made[0]).await;
    assert_eq!(draft.status, InvoiceStatus::Draft);
    assert_eq!(draft.code, None);
    assert_eq!(draft.order_id.as_uuid().to_string(), id(&order));
    assert_eq!(
        (
            draft.net.to_string(),
            draft.vat.to_string(),
            draft.gross.to_string()
        ),
        ("640.00".into(), "102.40".into(), "742.40".into())
    );
    assert_eq!(draft.customer_kra_pin.as_deref(), Some("P051234567X"));
    assert_eq!(draft.lines.len(), 1);
    assert_eq!(draft.lines[0].tax_code, "S16");
    assert_eq!(draft.lines[0].quantity, 2);
    assert_eq!(
        (draft.due_date - draft.invoice_date).whole_days(),
        30,
        "days30 terms"
    );
    // A draft is not invoiced yet: credit is unchanged.
    f.credit_is(&customer, "0.00", "742.40").await;

    // Cancelling the draft frees the delivery; the next generation drafts it again.
    let cancelled = f.cancel(draft.id).await;
    assert_eq!(cancelled.status, InvoiceStatus::Cancelled);
    assert!(cancelled.lines[0].released_at.is_some());
    let again = f.generate("g-after-cancel").await.expect("generate");
    assert_eq!(again.len(), 1);
    f.invoiced_within_delivered().await;

    // Issue: INV-<year>-00001, one Sales entry.
    let issued = f.issue("issue-1", again[0]).await.expect("issue");
    let year = &f.today().await[..4];
    assert_eq!(issued.status, InvoiceStatus::Issued);
    assert_eq!(
        issued.code.as_deref(),
        Some(format!("INV-{year}-00001").as_str())
    );
    let lines: Vec<(String, String, String, Option<Uuid>)> = sqlx::query_as(
        "SELECT a.code, l.debit::text, l.credit::text, l.customer_id
         FROM finance_lines l JOIN finance_accounts a ON a.id = l.account_id
         WHERE l.entry_id = $1 ORDER BY l.line_no",
    )
    .bind(issued.entry_id.expect("entry").as_uuid())
    .fetch_all(&f.w.pool)
    .await
    .expect("lines");
    let customer_id: Uuid = customer.parse().expect("uuid");
    assert_eq!(
        lines,
        [
            (
                "1100".into(),
                "742.40".into(),
                "0".into(),
                Some(customer_id)
            ),
            ("4000".into(), "0".into(), "640.00".into(), None),
            ("2200".into(), "0".into(), "102.40".into(), None),
        ]
    );
    let (journal, source, due): (String, String, time::Date) = sqlx::query_as(
        "SELECT j.code, e.source_type, oi.due_date FROM finance_entries e
         JOIN finance_journals j ON j.id = e.journal_id
         JOIN finance_lines fl ON fl.entry_id = e.id
         JOIN finance_open_items oi ON oi.line_id = fl.id
         WHERE e.id = $1",
    )
    .bind(issued.entry_id.expect("entry").as_uuid())
    .fetch_one(&f.w.pool)
    .await
    .expect("entry");
    assert_eq!(
        (journal.as_str(), source.as_str(), due),
        ("SAL", "sales_invoice", issued.due_date)
    );
    // Issued: the ledger holds it and open orders no longer do.
    f.credit_is(&customer, "742.40", "0.00").await;
    // A replay returns the invoice; issuing it again is refused; nothing more to generate.
    assert_eq!(
        f.issue("issue-1", issued.id).await.expect("replay").id,
        issued.id
    );
    assert_eq!(
        code_of(&f.issue("issue-2", issued.id).await.unwrap_err()),
        "INVALID_STATE"
    );
    assert_eq!(f.generate("g-after-issue").await.expect("generate"), []);
    let audit: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE object_type = 'sales_invoice' AND object_id = $1
         ORDER BY seq",
    )
    .bind(issued.id.as_uuid())
    .fetch_all(&f.w.pool)
    .await
    .expect("audit");
    assert_eq!(
        audit,
        [
            "finance.sales_invoice_drafted",
            "finance.sales_invoice_issued"
        ]
    );

    // Reversing its entry reverses the invoice and frees the delivery.
    f.reverse("reverse-1", &issued).await;
    let reversed = f.invoice(issued.id).await;
    assert_eq!(reversed.status, InvoiceStatus::Reversed);
    assert!(reversed.lines.iter().all(|l| l.released_at.is_some()));
    f.credit_is(&customer, "0.00", "742.40").await;
    let redrafted = f.generate("g-after-reverse").await.expect("generate");
    assert_eq!(redrafted.len(), 1);
    f.credit_is(&customer, "0.00", "742.40").await;
    let second = f.issue("issue-3", redrafted[0]).await.expect("issue");
    assert_eq!(
        second.code.as_deref(),
        Some(format!("INV-{year}-00002").as_str())
    );
    f.credit_is(&customer, "742.40", "0.00").await;
    f.invoiced_within_delivered().await;
    // An issued invoice can't be cancelled, and the database keeps its figures.
    let v = second.version;
    let err = invoicing::cancel_draft(&f.w.directory, &f.fin, None, second.id, v, "No")
        .await
        .unwrap_err();
    assert_eq!(code_of(&err), "INVALID_STATE");
    let refused = sqlx::query("UPDATE sales_invoices SET net = 1, gross = 1 + vat WHERE id = $1")
        .bind(second.id.as_uuid())
        .execute(&f.w.pool)
        .await;
    assert!(refused.is_err(), "issued figures are fixed");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_uploaded_balance_waits_for_opening_invoices_and_a_closed_month_refuses(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.tax().await;
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.receive("LOT-1", 10).await;
    let known = f.customer("Balance Only Pharmacy").await;
    let fresh = f.customer("Fresh Pharmacy").await;
    let director = f.director.user_id(&f.w.app).await;
    // The old system's balance was uploaded, dated before the delivery.
    sqlx::query(
        "INSERT INTO customer_balances (id, organization_id, customer_id, as_of, balance,
             not_due, days_1_30, days_31_60, days_61_90, days_90_plus, source, recorded_by)
         VALUES ($1, $2, $3, current_date - 3, 5000, 5000, 0, 0, 0, 0, 'manual', $4)",
    )
    .bind(Uuid::now_v7())
    .bind(f.w.org.id.as_uuid())
    .bind(known.parse::<Uuid>().expect("uuid"))
    .bind(director.as_uuid())
    .execute(&f.w.pool)
    .await
    .expect("balance");
    f.delivered("order-known", &known, 1).await;
    f.delivered("order-fresh", &fresh, 1).await;
    // 320.00 + 51.20 VAT, on top of the recorded 5,000.00.
    f.credit_is(&known, "5000.00", "371.20").await;
    let made = f.generate("g1").await.expect("generate");
    assert_eq!(made.len(), 2);
    let mut by_customer = Vec::new();
    for id in &made {
        let inv = f.invoice(*id).await;
        by_customer.push((inv.customer_id.as_uuid().to_string(), inv));
    }
    let of = |c: &str| {
        by_customer
            .iter()
            .find(|(id, _)| id == c)
            .map(|(_, i)| i.id)
            .expect("invoice")
    };
    let err = f.issue("issue-known", of(&known)).await.unwrap_err();
    assert_eq!(code_of(&err), "OPENING_INVOICES_REQUIRED");
    assert_eq!(f.invoice(of(&known)).await.status, InvoiceStatus::Draft);

    // A closed month refuses to post, and nothing is numbered.
    sqlx::query(
        "INSERT INTO finance_periods (organization_id, month, status, changed_by)
         VALUES ($1, date_trunc('month', $2::date)::date, 'closed', $3)",
    )
    .bind(f.w.org.id.as_uuid())
    .bind(f.today().await)
    .bind(director.as_uuid())
    .execute(&f.w.pool)
    .await
    .expect("close month");
    let err = f.issue("issue-fresh", of(&fresh)).await.unwrap_err();
    assert_eq!(code_of(&err), "PERIOD_CLOSED");
    let fresh_now = f.invoice(of(&fresh)).await;
    assert_eq!(
        (fresh_now.status, fresh_now.code),
        (InvoiceStatus::Draft, None)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn overrides_timing_and_rounding_follow_the_settings(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.tax().await;
    // The product is exempt; whole orders are invoiced once complete; VAT per invoice.
    let mut input = Floor::defaults();
    input.invoice_timing = "per_order_complete".into();
    input.rounding = "per_invoice".into();
    input.products = vec![ProductTaxCodeInput {
        product_id: f.product.to_string(),
        tax_code: "EX".into(),
    }];
    f.invoicing("inv", input).await.expect("settings");
    f.receive("LOT-1", 10).await;
    let customer = f.customer("Example Pharmacy").await;
    // Confirmed, not delivered: counted without VAT (exempt), never invoiced yet.
    f.confirmed("order-open", &customer, 1).await;
    f.delivered("order-1", &customer, 2).await;
    f.credit_is(&customer, "0.00", "960.00").await;
    let made = f.generate("g1").await.expect("generate");
    assert_eq!(made.len(), 1, "only the completed order");
    let inv = f.invoice(made[0]).await;
    assert_eq!(inv.lines[0].tax_code, "EX");
    assert_eq!(inv.lines[0].tax_rate, None);
    assert_eq!(
        (inv.vat.to_string(), inv.gross.to_string()),
        ("0.00".into(), "640.00".into())
    );
    let issued = f.issue("issue-1", inv.id).await.expect("issue");
    let exempt: String = sqlx::query_scalar(
        "SELECT a.code FROM finance_lines l JOIN finance_accounts a ON a.id = l.account_id
         WHERE l.entry_id = $1 AND l.credit > 0",
    )
    .bind(issued.entry_id.expect("entry").as_uuid())
    .fetch_one(&f.w.pool)
    .await
    .expect("sales line");
    assert_eq!(exempt, "4020");
    f.credit_is(&customer, "640.00", "320.00").await;
}

/// A pseudo-random run of deliveries, generations, issues, cancellations and reversals:
/// after every step, nothing invoiced passes what was delivered and credit used is the
/// ledger balance plus what is not invoiced.
#[sqlx::test(migrations = "../../migrations")]
async fn invoiced_never_passes_delivered_whatever_the_order_of_steps(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.tax().await;
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.receive("LOT-1", 100).await;
    let customer = f.customer("Example Pharmacy").await;
    let mut seed: u64 = 0x5eed_1234_abcd_0042;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let mut orders = 0;
    for step in 0..24 {
        match next(5) {
            0 if orders < 8 => {
                orders += 1;
                let boxes = i64::try_from(1 + next(3)).expect("boxes");
                f.delivered(&format!("order-{orders}"), &customer, boxes)
                    .await;
            }
            1 => {
                f.generate(&format!("g-{step}")).await.expect("generate");
            }
            2 | 3 => {
                let pick: Option<(Uuid, String)> = sqlx::query_as(
                    "SELECT id, status FROM sales_invoices WHERE status IN ('draft', 'issued')
                     ORDER BY id OFFSET $1 LIMIT 1",
                )
                .bind(i64::try_from(next(3)).expect("offset"))
                .fetch_optional(&f.w.pool)
                .await
                .expect("pick");
                match pick {
                    Some((id, status)) if status == "draft" => {
                        let id = SalesInvoiceId::from_uuid(id);
                        if next(2) == 0 {
                            f.issue(&format!("i-{step}"), id).await.expect("issue");
                        } else {
                            f.cancel(id).await;
                        }
                    }
                    Some((id, _)) => {
                        let inv = f.invoice(SalesInvoiceId::from_uuid(id)).await;
                        f.reverse(&format!("r-{step}"), &inv).await;
                    }
                    None => {}
                }
            }
            _ => {}
        }
        f.invoiced_within_delivered().await;
        let (balance, open, used) = f.credit(&customer).await;
        let cents = |s: &str| s.replace('.', "").parse::<i64>().expect("cents");
        assert_eq!(
            cents(balance.as_str().unwrap_or("0.00")) + cents(&open),
            cents(&used),
            "step {step}"
        );
    }
    // Everything delivered and invoiced: open orders are nil, the ledger holds it all.
    f.generate("g-last").await.expect("generate");
    let drafts: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM sales_invoices WHERE status = 'draft' ORDER BY id")
            .fetch_all(&f.w.pool)
            .await
            .expect("drafts");
    for (i, id) in drafts.into_iter().enumerate() {
        f.issue(&format!("i-last-{i}"), SalesInvoiceId::from_uuid(id))
            .await
            .expect("issue");
    }
    let delivered: String = sqlx::query_scalar(
        "SELECT (sum(d.quantity * l.unit_price) * 1.16)::numeric(16,2)::text
         FROM sales_deliveries d
         JOIN sales_order_lines l ON l.order_id = d.order_id AND l.line_no = d.line_no",
    )
    .fetch_one(&f.w.pool)
    .await
    .expect("delivered");
    if orders > 0 {
        f.credit_is(&customer, &delivered, "0.00").await;
    }
}
