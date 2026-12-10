//! The invoicing floor shared by the invoicing, invoice and credit note tests (plan `finance`
//! phase 7): a catalogue item sold by the box, a store, sellers, finance and a director, prices,
//! tax codes and invoicing settings, and deliveries handed over at the counter.
//!
//! Fixtures are synthetic ("Synthinv"); prices and rates are test values.
#![allow(dead_code, unused_imports)]

pub use std::hash::{DefaultHasher, Hash, Hasher};

pub use axum::http::StatusCode;
pub use medina_application::context::{Actor, CommandMeta, IdempotencyKey};
pub use medina_application::identity::{Principal, authenticate};
pub use medina_application::inventory::post_stock;
pub use medina_application::ports::inventory::{BatchRef, NewPosting, PostingLine, PostingSource};
pub use medina_application::ports::invoicing::SalesInvoice;
pub use medina_application::{AppError, finance_settings, invoicing, settings};
pub use medina_domain::catalogue::packaging::UnitCode;
pub use medina_domain::finance::invoice::{InvoiceStatus, InvoicingInput, ProductTaxCodeInput};
pub use medina_domain::inventory::{Expiry, LotNumber, PostingKind, StockBucket};
pub use medina_domain::settings::{ProposalAction, SettingKey};
pub use medina_domain::shared::ids::{LocationId, SalesInvoiceId, SkuId};
pub use medina_e2e::*;
pub use serde_json::{Value, json};
pub use sqlx::PgPool;
pub use uuid::Uuid;

pub const ORDERS: &str = "/api/v1/sales-orders";
pub const WH: &str = "/api/v1/warehouse";
pub const CHANGES: &str = "/api/v1/price-changes";
pub const PROPOSALS: &str = "/api/v1/settings/pricing/proposals";
pub const TAX: &str = "/api/v1/settings/finance-tax";

pub fn id(v: &Value) -> String {
    v["id"].as_str().expect("id").to_owned()
}

pub fn version(v: &Value) -> i64 {
    v["version"].as_i64().expect("version")
}

pub fn key(k: &str) -> IdempotencyKey {
    let mut h = DefaultHasher::new();
    k.hash(&mut h);
    IdempotencyKey {
        key: k.to_owned(),
        request_hash: format!("{:064x}", h.finish()),
    }
}

pub fn code_of(e: &AppError) -> &'static str {
    match e {
        AppError::Precondition { code, .. } => code,
        AppError::InvalidState(_) => "INVALID_STATE",
        _ => "OTHER",
    }
}

pub struct Floor {
    pub w: World,
    pub product: Uuid,
    /// Counted in tablets, sold by the box of 100.
    pub sku: Uuid,
    pub store: LocationId,
    pub seller: TestUser,
    /// branch_manager at MAIN: opens customers.
    pub head: TestUser,
    pub finance: TestUser,
    pub director: TestUser,
    pub clerk: Principal,
    /// The finance officer and the director, as the application sees them.
    pub fin: Principal,
    pub dir: Principal,
}

impl Floor {
    pub async fn new(pool: PgPool) -> Self {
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
        // A strip of 10 is sold too: a second line of the same SKU on one order.
        cat.approved(
            "uoms",
            json!({"sku_id": sku["id"], "unit_code": "strip", "numerator": 10,
                   "can_sell": true, "can_purchase": false}),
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

    pub async fn post(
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

    pub async fn customer(&self, name: &str) -> String {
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
    pub async fn prices(&self) {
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
                       "lines": [{"level": "wholesale", "unit_code": "box", "price": "320"},
                                 {"level": "wholesale", "unit_code": "strip", "price": "33"}]}),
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

    /// Tax codes S16 (16% from 2021), Z0, EX and WHV2, and the seller's KRA PIN and registered
    /// name, approved through the API.
    pub async fn tax(&self) {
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
                ], "kra_pin": "P051999888K", "registered_name": "Synthetic Remedies Limited"}}),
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
    pub async fn invoicing(&self, name: &str, input: InvoicingInput) -> Result<(), AppError> {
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

    /// Credit control rules, proposed by finance and approved by the director (plan `finance`
    /// phase 8).
    pub async fn credit_control(
        &self,
        name: &str,
        input: &medina_domain::finance::credit_control::CreditControlInput,
    ) {
        let p = finance_settings::propose_credit_control(
            &self.w.directory,
            &self.fin,
            None,
            key(&format!("{name}-propose")),
            input,
            Some("Sample thresholds"),
        )
        .await
        .expect("propose credit control");
        for (who, action, step) in [
            (&self.fin, ProposalAction::Submit, "submit"),
            (&self.dir, ProposalAction::Approve, "approve"),
        ] {
            settings::step_proposal(
                &self.w.directory,
                who,
                None,
                key(&format!("{name}-{step}")),
                SettingKey::FinanceCreditControl,
                p.id,
                action,
                None,
            )
            .await
            .expect("step");
        }
    }

    /// The customer as read over HTTP by finance.
    pub async fn customer_row(&self, customer: &str) -> Value {
        let (s, c) = Call::get(format!("/api/v1/customers/{customer}"))
            .token(&self.finance.token)
            .send(&self.w.app)
            .await;
        assert_eq!(s, StatusCode::OK, "{c}");
        c
    }

    /// The customer's open invoice lines: (line_id, balance_due), oldest first.
    pub async fn open_lines(&self, customer: &str) -> Vec<(String, String)> {
        let (s, open) = Call::get(format!(
            "/api/v1/finance/customers/{customer}/open-invoices"
        ))
        .token(&self.finance.token)
        .send(&self.w.app)
        .await;
        assert_eq!(s, StatusCode::OK, "{open}");
        open["invoices"]
            .as_array()
            .expect("invoices")
            .iter()
            .map(|i| {
                (
                    i["line_id"].as_str().expect("line").to_owned(),
                    i["balance_due"].as_str().expect("due").to_owned(),
                )
            })
            .collect()
    }

    pub fn defaults() -> InvoicingInput {
        InvoicingInput {
            default_tax_code: "S16".into(),
            rounding: "per_line".into(),
            invoice_timing: "per_delivery".into(),
            etims_enabled: false,
            products: Vec::new(),
        }
    }

    pub async fn today(&self) -> String {
        sqlx::query_scalar(
            "SELECT ((now() AT TIME ZONE timezone)::date)::text FROM branches WHERE id = $1",
        )
        .bind(self.w.main.id.as_uuid())
        .fetch_one(&self.w.pool)
        .await
        .expect("date")
    }

    /// Receives `boxes` boxes of `lot` at the MAIN store, available.
    pub async fn receive(&self, lot: &str, boxes: i64) {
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
    pub async fn delivered(&self, key: &str, customer: &str, boxes: i64) -> Value {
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

    pub async fn confirmed(&self, key: &str, customer: &str, boxes: i64) -> Value {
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

    pub async fn generate(&self, k: &str) -> Result<Vec<SalesInvoiceId>, AppError> {
        invoicing::generate_drafts(&self.w.directory, &self.fin, None, key(k)).await
    }

    pub async fn invoice(&self, id: SalesInvoiceId) -> SalesInvoice {
        invoicing::get_invoice(&self.w.directory, &self.fin, id)
            .await
            .expect("invoice")
    }

    pub async fn issue(&self, k: &str, id: SalesInvoiceId) -> Result<SalesInvoice, AppError> {
        let v = self.invoice(id).await.version;
        invoicing::issue_invoice(&self.w.directory, &self.fin, None, key(k), id, v).await
    }

    pub async fn cancel(&self, id: SalesInvoiceId) -> SalesInvoice {
        let v = self.invoice(id).await.version;
        invoicing::cancel_draft(
            &self.w.directory,
            &self.fin,
            None,
            key(&format!("cancel-{}", id.as_uuid())),
            id,
            v,
            "Wrong customer",
        )
        .await
        .expect("cancel")
    }

    pub async fn reverse(&self, k: &str, invoice: &SalesInvoice) {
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
    pub async fn credit(&self, customer: &str) -> (Value, String, String) {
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
    pub async fn credit_is(&self, customer: &str, ledger: &str, open: &str) {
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

    /// A test fixture past the guards: runs `sql` with `$1` = `id` and the triggers off, for a
    /// state the API never reaches in one step (an odd price, a race lost, an order reopened).
    pub async fn unguarded(&self, sql: &str, id: Uuid) {
        let mut tx = self.w.pool.begin().await.expect("begin");
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .expect("replica");
        sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
            .bind(id)
            .execute(&mut *tx)
            .await
            .expect("fixture");
        tx.commit().await.expect("commit");
    }

    /// A confirmed collect order, a line per `(unit, quantity)` of `lines`, handed over, each
    /// line then priced at `price` (a fixture: the list rounds to whole shillings).
    pub async fn delivered_at(
        &self,
        key: &str,
        customer: &str,
        lines: &[(&str, i64)],
        price: &str,
    ) -> Uuid {
        let body: Vec<Value> = lines
            .iter()
            .map(|(u, q)| json!({"sku_id": self.sku, "unit_code": u, "quantity": q}))
            .collect();
        let (s, o) = self
            .post(
                &self.seller,
                ORDERS,
                key,
                json!({"customer_id": customer, "site_id": self.w.main.id,
                       "channel": "phone", "source_reference": "0700 000 000",
                       "fulfilment": "collect", "lines": body}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{o}");
        let (s, c) = self
            .post(
                &self.seller,
                &format!("{ORDERS}/{}/confirm", id(&o)),
                &format!("{key}-confirm"),
                json!({"expected_version": version(&o)}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{c}");
        let (_, now) = Call::get(format!("{WH}/orders/{}", id(&o)))
            .token(&self.seller.token)
            .send(&self.w.app)
            .await;
        let (s, handed) = self
            .post(
                &self.seller,
                &format!("{WH}/orders/{}/hand-over", id(&o)),
                &format!("{key}-hand"),
                json!({"expected_version": version(&now)}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{handed}");
        let order: Uuid = id(&o).parse().expect("uuid");
        self.unguarded(
            &format!("UPDATE sales_order_lines SET unit_price = {price} WHERE order_id = $1"),
            order,
        )
        .await;
        order
    }

    pub async fn drafts(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM sales_invoices WHERE status = 'draft'")
            .fetch_one(&self.w.pool)
            .await
            .expect("drafts")
    }

    /// Per order line: live invoiced quantity never passes the delivered quantity, and no
    /// delivery is on two live lines.
    pub async fn invoiced_within_delivered(&self) {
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
