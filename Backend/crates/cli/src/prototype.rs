//! The prototype walkthrough's synthetic data (increment 7.5, ADR 0013): a small catalogue,
//! two synthetic suppliers, and purchase orders in each state the demo shows, with stock
//! received, released and held at the main warehouse, which alone buys from suppliers, and
//! sent on to Branch A by transfer.
//!
//! Every step goes through the use cases as the dev user whose job it is (the buyer drafts
//! catalogue records and the head of main approves them; the buyer orders and the director
//! approves; a clerk receives and a verifier releases; Branch A's head requests a transfer,
//! the head of main approves it and the warehouse dispatches it), so the audit trail and the ledger
//! read as they would in use. All
//! names are invented and marked; nothing comes from the knowledge-base files.
//!
//! Each step has a fixed idempotency key, so running the seed again replays what is done
//! and finishes what is not.

use anyhow::Context;
use medina_api::dto::catalogue::DraftRequest;
use medina_application::catalogue::{self, CatalogueInput};
use medina_application::context::{IdempotencyKey, Page};
use medina_application::finance_settings;
use medina_application::identity::{self, Principal};
use medina_application::ports::catalogue::CatalogueRecord;
use medina_application::ports::finance::FinanceStore;
use medina_application::ports::store::{IdentityStore, Member, Organization, OrganizationStore};
use medina_application::ports::transfers::{
    DispatchInput, NewTransferLine, PickInput, ReceiveInput, ReceivedPick,
};
use medina_application::procurement::{self, ContactInput, ItemInput, SupplierInput};
use medina_application::purchase_orders::{self, LineInput, OrderInput, StepInput};
use medina_application::receiving::{self, QualityInput, ReceiptInput, ReceiptLineInput};
use medina_application::settings;
use medina_application::transfers;
use medina_domain::catalogue::lifecycle::ReviewAction;
use medina_domain::finance::invoice::InvoicingInput;
use medina_domain::finance::settings::{
    AccountMappingInput, MappedAccountInput, TaxCodeInput, TaxRateInput, TaxSettingsInput,
};
use medina_domain::inventory::transfers::{TransferStatus, TransferStep};
use medina_domain::organization::documents::DocumentDetailsInput;
use medina_domain::procurement::order::OrderAction;
use medina_domain::settings::{PricingInput, ProposalAction, SettingKey};
use medina_domain::shared::ids::{
    BranchId, GoodsReceiptId, LocationId, PurchaseOrderId, SkuId, SupplierId, TransferId,
};
use medina_infrastructure::postgres::PgDirectory;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

/// The dev users who take each step; all are in `seed::USERS`.
/// Drafts catalogue records (procurement officer) and approves them (head of main): BD-46.
pub(crate) const MAKER: &str = "buyer@medina.test";
const CHECKER: &str = "head.main@medina.test";
const BUYER: &str = "buyer@medina.test";
const DIRECTOR: &str = "director@medina.test";
const CLERK: &str = "receiving@medina.test";
const VERIFIER: &str = "verifier@medina.test";
const FINANCE: &str = "finance@medina.test";
/// Requests and receives Branch A's stock (head of Branch A).
const BRANCH_HEAD: &str = "head.a@medina.test";
/// Picks and dispatches transfers at the main warehouse.
const DISPATCHER: &str = "warehouse@medina.test";
/// Propose and approve the organization's document details: both are super admins (they hold
/// finance.manage and finance.approve), two people as four-eyes needs.
const ADMIN: &str = "admin@medina.test";
const ADMIN2: &str = "admin2@medina.test";

/// The Medina logo the app shows (`Frontend/public/medina-logo.png`, 404 × 238, a palette PNG
/// the PDF image reader expands), for the seeded document details.
pub(crate) const MEDINA_LOGO: &[u8] = include_bytes!("../assets/medina-logo.png");
/// The logo's blue: its most common colour that is neither near-white nor the red mark.
pub(crate) const MEDINA_BLUE: &str = "#3957a6";

/// How far an order is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Draft,
    Submitted,
    Issued,
}

/// The seeded document details: the logo as a `data:` URL, as an upload sends it.
pub(crate) fn document_details_input() -> DocumentDetailsInput {
    DocumentDetailsInput {
        // Medina Remedies' registered address and contacts (product owner, 2026-12-15).
        registered_address: "Along ICD Road, opposite Hifadhi House, Nairobi, Kenya".into(),
        phone: "+254 724 553 242 / +254 735 409 421".into(),
        email: "info@medinaremedies.co.ke".into(),
        // No website given yet.
        website: String::new(),
        logo: Some(format!("data:image/png;base64,{}", base64(MEDINA_LOGO))),
        brand_color: MEDINA_BLUE.into(),
        watermark: true,
    }
}

/// A stable FNV-1a fingerprint of document details, as 16 hex digits, for the seed's step keys.
fn fingerprint(input: &DocumentDetailsInput) -> String {
    let text = serde_json::to_string(input).unwrap_or_default();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Standard base64 with padding (RFC 4648 §4).
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The fixed idempotency key of one step under `prefix` (`dev-seed`, `demo-data`).
pub(crate) fn prefixed_key(prefix: &str, step: &str) -> IdempotencyKey {
    let key = format!("{prefix}:{step}");
    IdempotencyKey {
        request_hash: hex::encode(Sha256::digest(key.as_bytes())),
        key,
    }
}

pub(crate) fn id(record: &CatalogueRecord) -> Uuid {
    record.record_ref().uuid()
}

fn draft_request(collection: &str, body: Value) -> anyhow::Result<DraftRequest> {
    Ok(match collection {
        "ingredients" => DraftRequest::Ingredient(serde_json::from_value(body)?),
        "manufacturers" => DraftRequest::Manufacturer(serde_json::from_value(body)?),
        "brands" => DraftRequest::Brand(serde_json::from_value(body)?),
        "formulations" => DraftRequest::Formulation(serde_json::from_value(body)?),
        "products" => DraftRequest::Product(serde_json::from_value(body)?),
        "skus" => DraftRequest::Sku(serde_json::from_value(body)?),
        "uoms" => DraftRequest::SkuUom(serde_json::from_value(body)?),
        other => anyhow::bail!("no seed drafts in {other}"),
    })
}

pub(crate) async fn act_as(
    store: &PgDirectory,
    org: &Organization,
    members: &[Member],
    email: &str,
) -> anyhow::Result<Principal> {
    let member = members
        .iter()
        .find(|m| m.email.eq_ignore_ascii_case(email))
        .with_context(|| format!("user {email} missing: run the seed that invites them"))?;
    Ok(identity::act_as_member(store, org, member.user_id).await?)
}

/// The emails of the people who take each step; see `Seed`'s fields.
pub(crate) struct Cast {
    pub(crate) maker: &'static str,
    pub(crate) checker: &'static str,
    pub(crate) buyer: &'static str,
    pub(crate) director: &'static str,
    pub(crate) clerk: &'static str,
    pub(crate) verifier: &'static str,
    pub(crate) finance: &'static str,
    pub(crate) branch_head: &'static str,
    pub(crate) dispatcher: &'static str,
    pub(crate) admin: &'static str,
    pub(crate) admin2: &'static str,
}

const DEV_CAST: Cast = Cast {
    maker: MAKER,
    checker: CHECKER,
    buyer: BUYER,
    director: DIRECTOR,
    clerk: CLERK,
    verifier: VERIFIER,
    finance: FINANCE,
    branch_head: BRANCH_HEAD,
    dispatcher: DISPATCHER,
    admin: ADMIN,
    admin2: ADMIN2,
};

/// The users who take each step, and the prefix that keeps one seed's idempotency keys
/// apart from another's.
pub(crate) struct Seed<'a> {
    pub(crate) store: &'a PgDirectory,
    prefix: &'static str,
    pub(crate) maker: Principal,
    pub(crate) checker: Principal,
    pub(crate) buyer: Principal,
    pub(crate) director: Principal,
    pub(crate) clerk: Principal,
    pub(crate) verifier: Principal,
    pub(crate) finance: Principal,
    /// The head of Branch A: requests transfers to it and receives them.
    pub(crate) branch_head: Principal,
    pub(crate) dispatcher: Principal,
    /// Proposes the document details; `admin2` approves them.
    pub(crate) admin: Principal,
    pub(crate) admin2: Principal,
}

impl<'a> Seed<'a> {
    pub(crate) async fn new(
        store: &'a PgDirectory,
        org: &Organization,
        prefix: &'static str,
    ) -> anyhow::Result<Self> {
        Self::with_cast(store, org, prefix, &DEV_CAST).await
    }

    /// The same, with `cast` taking the steps.
    pub(crate) async fn with_cast(
        store: &'a PgDirectory,
        org: &Organization,
        prefix: &'static str,
        cast: &Cast,
    ) -> anyhow::Result<Self> {
        let members = store
            .list_members(org.id, Page::new(Some(Page::MAX_LIMIT), None)?)
            .await?
            .items;
        Ok(Self {
            store,
            prefix,
            maker: act_as(store, org, &members, cast.maker).await?,
            checker: act_as(store, org, &members, cast.checker).await?,
            buyer: act_as(store, org, &members, cast.buyer).await?,
            director: act_as(store, org, &members, cast.director).await?,
            clerk: act_as(store, org, &members, cast.clerk).await?,
            verifier: act_as(store, org, &members, cast.verifier).await?,
            finance: act_as(store, org, &members, cast.finance).await?,
            branch_head: act_as(store, org, &members, cast.branch_head).await?,
            dispatcher: act_as(store, org, &members, cast.dispatcher).await?,
            admin: act_as(store, org, &members, cast.admin).await?,
            admin2: act_as(store, org, &members, cast.admin2).await?,
        })
    }

    /// The BD-04 pricing values, proposed and submitted by finance and approved by the
    /// director: two people, as the four-eyes rule needs. Development data only.
    pub(crate) async fn pricing_settings(&self) -> anyhow::Result<()> {
        let proposal = settings::propose_pricing(
            self.store,
            &self.finance,
            self.request(),
            self.key("settings.pricing.propose"),
            &PricingInput {
                markup_basis: "markup".into(),
                min_markup_main_to_branch: "2".into(),
                min_markup_branch_selling: "10".into(),
                margin_flag_below: "15".into(),
                rounding: "half_up_whole_shilling".into(),
            },
            Some("Development defaults from BD-04 (dev seed)"),
        )
        .await
        .context("pricing settings: propose")?;
        for (who, action, step) in [
            (&self.finance, ProposalAction::Submit, "submit"),
            (&self.director, ProposalAction::Approve, "approve"),
        ] {
            settings::step_proposal(
                self.store,
                who,
                self.request(),
                self.key(&format!("settings.pricing.{step}")),
                SettingKey::Pricing,
                proposal.id,
                action,
                None,
            )
            .await
            .with_context(|| format!("pricing settings: {step}"))?;
        }
        Ok(())
    }

    /// Sample finance settings (BD-05 provisional, plan `finance` phase 7): every account
    /// mapped to the same code in the package (4090 Sales credits included), tax codes S16,
    /// Z0, EX and WHV2, and invoicing with S16 as the default, VAT per line, an invoice per
    /// delivery and eTIMS off; the sample credit control thresholds. Proposed by finance,
    /// approved by the director.
    pub(crate) async fn finance_settings(&self) -> anyhow::Result<()> {
        let org = self.finance.organization_id();
        let accounts = self
            .store
            .list_accounts(org)
            .await
            .context("finance settings: chart")?
            .into_iter()
            .filter(|a| a.active)
            .map(|a| MappedAccountInput {
                package_code: a.code.clone(),
                account_code: a.code,
            })
            .collect();
        let mapping = finance_settings::propose_accounts(
            self.store,
            &self.finance,
            self.request(),
            self.key("settings.finance_accounts.propose"),
            &AccountMappingInput { accounts },
            Some("Sample mapping: package codes equal Medina's until the accountant's (dev seed)"),
        )
        .await
        .context("account mapping: propose")?;
        self.approve_setting("finance_accounts", SettingKey::FinanceAccounts, mapping.id)
            .await?;
        let code = |code: &str,
                    name: &str,
                    kind: &str,
                    rate: Option<&str>,
                    account: Option<&str>,
                    input: Option<&str>| TaxCodeInput {
            code: code.into(),
            name: name.into(),
            kind: kind.into(),
            rates: rate
                .map(|r| {
                    vec![TaxRateInput {
                        rate: r.into(),
                        valid_from: "2020-01-01".into(),
                    }]
                })
                .unwrap_or_default(),
            account_code: account.map(Into::into),
            input_account_code: input.map(Into::into),
        };
        let tax = finance_settings::propose_tax(
            self.store,
            &self.finance,
            self.request(),
            self.key("settings.finance_tax.propose"),
            &TaxSettingsInput {
                codes: vec![
                    code(
                        "S16",
                        "VAT standard",
                        "vat_standard",
                        Some("16"),
                        Some("2200"),
                        Some("1300"),
                    ),
                    code(
                        "Z0",
                        "VAT zero-rated",
                        "vat_zero",
                        Some("0"),
                        Some("2200"),
                        None,
                    ),
                    code("EX", "VAT exempt", "vat_exempt", None, None, None),
                    code(
                        "WHV2",
                        "VAT withheld 2%",
                        "withholding_vat",
                        Some("2"),
                        Some("1150"),
                        None,
                    ),
                ],
                kra_pin: Some("P051234567X".into()),
                registered_name: Some("Medina Pharmaceuticals (sample)".into()),
            },
            Some("Sample rates until the accountant confirms them (BD-05, dev seed)"),
        )
        .await
        .context("tax settings: propose")?;
        self.approve_setting("finance_tax", SettingKey::FinanceTax, tax.id)
            .await?;
        let invoicing = finance_settings::propose_invoicing(
            self.store,
            &self.finance,
            self.request(),
            self.key("settings.finance_invoicing.propose"),
            &InvoicingInput {
                default_tax_code: "S16".into(),
                rounding: "per_line".into(),
                invoice_timing: "per_delivery".into(),
                etims_enabled: false,
                products: Vec::new(),
            },
            Some(
                "Provisional defaults: standard rate, VAT per line, per delivery (BD-05, dev seed)",
            ),
        )
        .await
        .context("invoicing settings: propose")?;
        self.approve_setting(
            "finance_invoicing",
            SettingKey::FinanceInvoicing,
            invoicing.id,
        )
        .await?;
        // The sample credit control thresholds (plan `finance` phase 8, Q4), approved so the
        // demo shows auto-holds and collections; production still needs the director's own.
        let credit = finance_settings::propose_credit_control(
            self.store,
            &self.finance,
            self.request(),
            self.key("settings.finance_credit_control.propose"),
            &medina_domain::finance::credit_control::CreditControl::sample(),
            Some("Sample thresholds until the director sets the real ones (dev seed)"),
        )
        .await
        .context("credit control settings: propose")?;
        self.approve_setting(
            "finance_credit_control",
            SettingKey::FinanceCreditControl,
            credit.id,
        )
        .await?;
        // Each branch's till and Gulf account (plan `finance-revision` F1): demo numbers except
        // Nairobi's Gulf account, so M-Pesa and bank payments have somewhere to go.
        let org = self.finance.organization_id();
        let sample = medina_application::payment_accounts::sample_payment_accounts(self.store, org)
            .await
            .context("branch payment accounts: sample")?;
        let accounts = medina_application::payment_accounts::propose_payment_accounts(
            self.store,
            &self.finance,
            self.request(),
            self.key("settings.branch_payment_accounts.propose"),
            &sample,
            Some("Demo tills and Gulf accounts; Nairobi's Gulf account is real (dev seed)"),
        )
        .await
        .context("branch payment accounts: propose")?;
        self.approve_setting(
            "branch_payment_accounts",
            SettingKey::BranchPaymentAccounts,
            accounts.id,
        )
        .await
    }

    /// The organization's document details (plan purchase-order-documents E.4): the Medina
    /// logo, Medina Remedies' address and contacts, the logo's blue and the watermark on.
    /// admin@ proposes and submits, admin2@ approves. Skipped when the details in force are
    /// already these. The step keys carry a fingerprint of the details, so changed details
    /// make a new proposal instead of replaying the earlier one.
    pub(crate) async fn document_details(&self) -> anyhow::Result<()> {
        let org = self.admin.organization_id();
        let input = document_details_input();
        let current = finance_settings::effective_documents(self.store, org)
            .await
            .context("document details: read")?;
        if current.is_some_and(|d| d.to_input() == input) {
            return Ok(());
        }
        let version = fingerprint(&input);
        let proposal = finance_settings::propose_documents(
            self.store,
            &self.admin,
            self.request(),
            self.key(&format!(
                "settings.organization_documents.{version}.propose"
            )),
            &input,
            Some("Medina logo, Medina Remedies' address and contacts, the logo's blue (dev seed)"),
        )
        .await
        .context("document details: propose")?;
        for (who, action, step) in [
            (&self.admin, ProposalAction::Submit, "submit"),
            (&self.admin2, ProposalAction::Approve, "approve"),
        ] {
            settings::step_proposal(
                self.store,
                who,
                self.request(),
                self.key(&format!("settings.organization_documents.{version}.{step}")),
                SettingKey::OrganizationDocuments,
                proposal.id,
                action,
                None,
            )
            .await
            .with_context(|| format!("document details: {step}"))?;
        }
        Ok(())
    }

    /// Finance submits, the director approves.
    async fn approve_setting(
        &self,
        name: &str,
        key: SettingKey,
        id: medina_domain::shared::ids::SettingProposalId,
    ) -> anyhow::Result<()> {
        for (who, action, step) in [
            (&self.finance, ProposalAction::Submit, "submit"),
            (&self.director, ProposalAction::Approve, "approve"),
        ] {
            settings::step_proposal(
                self.store,
                who,
                self.request(),
                self.key(&format!("settings.{name}.{step}")),
                key,
                id,
                action,
                None,
            )
            .await
            .with_context(|| format!("{name} settings: {step}"))?;
        }
        Ok(())
    }

    pub(crate) fn key(&self, step: &str) -> IdempotencyKey {
        prefixed_key(self.prefix, step)
    }

    pub(crate) fn request(&self) -> Option<String> {
        Some(self.prefix.to_owned())
    }

    /// A record drafted and submitted by the buyer and approved by the head of main.
    pub(crate) async fn approved(
        &self,
        step: &str,
        collection: &str,
        body: Value,
    ) -> anyhow::Result<CatalogueRecord> {
        let input = CatalogueInput::from(draft_request(collection, body)?);
        let record = catalogue::create_draft(
            self.store,
            &self.maker,
            self.request(),
            self.key(&format!("{step}.draft")),
            &input,
        )
        .await
        .with_context(|| format!("{step}: draft"))?;
        let target = record.record_ref();
        catalogue::review_record(
            self.store,
            &self.maker,
            self.request(),
            self.key(&format!("{step}.submit")),
            target,
            ReviewAction::Submit,
            None,
        )
        .await
        .with_context(|| format!("{step}: submit"))?;
        catalogue::review_record(
            self.store,
            &self.checker,
            self.request(),
            self.key(&format!("{step}.approve")),
            target,
            ReviewAction::Approve,
            None,
        )
        .await
        .with_context(|| format!("{step}: approve"))
    }

    /// An approved SKU of `product`, presented as a box, with its units
    /// `(unit, base units in one, can sell, can purchase)`.
    async fn sku(
        &self,
        step: &str,
        product: Uuid,
        base_unit: &str,
        units: &[(&str, i64, bool, bool)],
    ) -> anyhow::Result<SkuId> {
        let sku = self
            .approved(
                &format!("{step}.sku"),
                "skus",
                json!({"product_id": product, "base_unit": base_unit, "presentation": "box"}),
            )
            .await?;
        for (unit, numerator, sell, buy) in units {
            self.approved(
                &format!("{step}.uom.{unit}"),
                "uoms",
                json!({"sku_id": id(&sku), "unit_code": unit, "numerator": numerator,
                       "can_sell": sell, "can_purchase": buy}),
            )
            .await?;
        }
        Ok(SkuId::from_uuid(id(&sku)))
    }

    /// A one-ingredient oral medicine, bought by the box of 100 and sold by the strip of 10.
    async fn medicine(
        &self,
        name: &str,
        strength_mg: &str,
        form: &str,
        manufacturer: Uuid,
    ) -> anyhow::Result<SkuId> {
        let step = name.to_lowercase();
        let ingredient = self
            .approved(
                &format!("{step}.ingredient"),
                "ingredients",
                json!({"name": name}),
            )
            .await?;
        let formulation = self
            .approved(
                &format!("{step}.formulation"),
                "formulations",
                json!({"ingredients": [{"ingredient_id": id(&ingredient),
                                        "strength": {"amount": strength_mg, "unit": "mg"}}],
                       "dosage_form": form, "route": "oral", "release_type": "immediate"}),
            )
            .await?;
        let product = self
            .approved(
                &format!("{step}.product"),
                "products",
                json!({"kind": "medicine", "formulation_id": id(&formulation),
                       "manufacturer_id": manufacturer}),
            )
            .await?;
        self.sku(
            &step,
            id(&product),
            form,
            &[("box", 100, false, true), ("strip", 10, true, false)],
        )
        .await
    }

    async fn supplier(
        &self,
        code: &str,
        name: &str,
        payment_terms_days: i32,
        contact_email: &str,
        preferred: bool,
        items: &[(SkuId, &str)],
    ) -> anyhow::Result<SupplierId> {
        let step = format!("supplier.{code}");
        let supplier = procurement::create_supplier(
            self.store,
            &self.buyer,
            self.request(),
            self.key(&step),
            &SupplierInput {
                code: code.into(),
                name: name.into(),
                payment_terms_days: Some(payment_terms_days),
                synthetic: true,
                contacts: vec![ContactInput {
                    name: "Orders desk (dev)".into(),
                    role: Some("Orders".into()),
                    phone: None,
                    email: Some(contact_email.into()),
                }],
            },
        )
        .await
        .with_context(|| step.clone())?;
        for (sku, item_code) in items {
            procurement::create_item(
                self.store,
                &self.buyer,
                self.request(),
                self.key(&format!("{step}.item.{item_code}")),
                supplier.id,
                &ItemInput {
                    sku_id: *sku,
                    unit_code: "box".into(),
                    supplier_item_code: Some((*item_code).into()),
                    preferred,
                },
            )
            .await
            .with_context(|| format!("{step}: item {item_code}"))?;
        }
        Ok(supplier.id)
    }

    pub(crate) async fn order_step(
        &self,
        step: &str,
        by: &Principal,
        order: PurchaseOrderId,
        action: OrderAction,
        input: StepInput,
    ) -> anyhow::Result<()> {
        purchase_orders::take_step(
            self.store,
            by,
            self.request(),
            self.key(&format!("{step}.{action}")),
            order,
            action,
            &input,
        )
        .await
        .with_context(|| format!("{step}: {action}"))?;
        Ok(())
    }

    /// An order of `(sku, boxes, unit price)` lines, taken as far as `stage`.
    async fn order(
        &self,
        step: &str,
        supplier: SupplierId,
        branch: BranchId,
        lines: &[(SkuId, u64, &str)],
        stage: Stage,
    ) -> anyhow::Result<PurchaseOrderId> {
        let order = purchase_orders::create_order(
            self.store,
            &self.buyer,
            self.request(),
            self.key(&format!("{step}.create")),
            &OrderInput {
                supplier_id: supplier,
                branch_id: branch,
                expected_on: None,
                notes: Some("Synthetic prototype order (dev)".into()),
                lines: lines
                    .iter()
                    .map(|(sku, boxes, price)| LineInput {
                        sku_id: *sku,
                        unit_code: "box".into(),
                        quantity: *boxes,
                        unit_price: Some((*price).into()),
                    })
                    .collect(),
            },
        )
        .await
        .with_context(|| format!("{step}: create"))?;
        if stage >= Stage::Submitted {
            self.order_step(
                step,
                &self.buyer,
                order.id,
                OrderAction::Submit,
                StepInput::default(),
            )
            .await?;
        }
        if stage >= Stage::Issued {
            self.order_step(
                step,
                &self.director,
                order.id,
                OrderAction::Approve,
                StepInput::default(),
            )
            .await?;
            self.order_step(
                step,
                &self.buyer,
                order.id,
                OrderAction::Issue,
                StepInput {
                    method: Some("phone".into()),
                    ..StepInput::default()
                },
            )
            .await?;
        }
        Ok(order.id)
    }

    /// A receipt of `(order line, boxes, lot)` lines, posted into quarantine at `location`.
    async fn receive(
        &self,
        step: &str,
        order: PurchaseOrderId,
        location: LocationId,
        document: &str,
        lines: &[(i16, u64, &str)],
    ) -> anyhow::Result<GoodsReceiptId> {
        let today = OffsetDateTime::now_utc().date();
        let expiry = (today + Duration::days(730)).to_string();
        let receipt = receiving::create_receipt(
            self.store,
            &self.clerk,
            self.request(),
            self.key(&format!("{step}.receipt")),
            &ReceiptInput {
                purchase_order_id: order,
                location_id: location,
                supplier_document: document.into(),
                received_on: today.to_string(),
                notes: None,
                lines: lines
                    .iter()
                    .map(|(line, boxes, lot)| ReceiptLineInput {
                        order_line_no: *line,
                        quantity: *boxes,
                        bonus_quantity: 0,
                        lot_number: (*lot).into(),
                        expiry: expiry.clone(),
                        manufactured_on: None,
                        unit_price: None,
                    })
                    .collect(),
                landed_costs: vec![],
            },
        )
        .await
        .with_context(|| format!("{step}: receipt"))?;
        receiving::post_receipt(
            self.store,
            &self.clerk,
            self.request(),
            self.key(&format!("{step}.post")),
            receipt.id,
        )
        .await
        .with_context(|| format!("{step}: post"))?;
        Ok(receipt.id)
    }

    /// Releases `boxes` of a receipt line, or holds them as damaged with `hold_reason`.
    pub(crate) async fn decide(
        &self,
        step: &str,
        receipt: GoodsReceiptId,
        line: i16,
        boxes: u64,
        hold_reason: Option<&str>,
    ) -> anyhow::Result<()> {
        let outcome = if hold_reason.is_some() {
            "hold"
        } else {
            "release"
        };
        receiving::decide_quality(
            self.store,
            &self.verifier,
            self.request(),
            self.key(&format!("{step}.line{line}.{outcome}")),
            receipt,
            line,
            &QualityInput {
                outcome: outcome.into(),
                quantity: boxes,
                unit_code: None,
                bucket: None,
                reason: hold_reason.map(str::to_owned),
            },
        )
        .await
        .with_context(|| format!("{step}: {outcome} line {line}"))?;
        Ok(())
    }

    /// Stock sent from the main warehouse to Branch A, the way branches are supplied (only
    /// the main warehouse buys): `(sku, unit, quantity)` lines requested and submitted by
    /// the head of Branch A, approved by the head of main, picked soonest expiry first and
    /// dispatched by the warehouse, and received in full at `location`. Each step reads
    /// where the transfer is first, so a second run finishes what the first did not.
    pub(crate) async fn transfer(
        &self,
        step: &str,
        to: BranchId,
        location: LocationId,
        note: &str,
        lines: &[(SkuId, &str, i64)],
    ) -> anyhow::Result<TransferId> {
        let created = transfers::create(
            self.store,
            &self.branch_head,
            &self
                .branch_head
                .command(self.request(), Some(self.key(&format!("{step}.create")))),
            None,
            to,
            Some(note),
            lines
                .iter()
                .map(|(sku, unit, quantity)| NewTransferLine {
                    sku: *sku,
                    unit_code: (*unit).into(),
                    quantity: *quantity,
                })
                .collect(),
        )
        .await
        .with_context(|| format!("{step}: create"))?;
        let id = created.transfer.id;
        // A replayed create answers as it did then: read where the transfer is now.
        let mut t = transfers::get(self.store, &self.branch_head, id)
            .await
            .with_context(|| format!("{step}: read"))?
            .transfer;
        for (status, by, action) in [
            (
                TransferStatus::Draft,
                &self.branch_head,
                TransferStep::Submit,
            ),
            (
                TransferStatus::Submitted,
                &self.checker,
                TransferStep::Approve,
            ),
        ] {
            if t.status == status {
                t = transfers::step(
                    self.store,
                    by,
                    &by.command(self.request(), Some(self.key(&format!("{step}.{action}")))),
                    id,
                    action,
                    t.version,
                    None,
                )
                .await
                .with_context(|| format!("{step}: {action}"))?
                .transfer;
            }
        }
        if t.status == TransferStatus::Approved {
            let view = transfers::get(self.store, &self.dispatcher, id).await?;
            let mut picks = Vec::new();
            for line in &t.lines {
                let per_unit = (line.base_quantity / line.quantity.max(1)).max(1);
                let mut wanted = line.quantity;
                for b in view.stock.iter().filter(|b| b.sku_id == line.sku_id) {
                    let quantity = ((b.quantity - b.reserved) / per_unit).min(wanted);
                    if quantity > 0 {
                        picks.push(PickInput {
                            line_no: line.line_no,
                            batch: b.batch.id,
                            location: b.location_id,
                            quantity,
                        });
                        wanted -= quantity;
                    }
                }
                if wanted > 0 {
                    anyhow::bail!(
                        "{step}: the main warehouse is {wanted} {} short for line {}",
                        line.unit_code,
                        line.line_no
                    );
                }
            }
            t = transfers::dispatch(
                self.store,
                &self.dispatcher,
                &self
                    .dispatcher
                    .command(self.request(), Some(self.key(&format!("{step}.dispatch")))),
                id,
                &DispatchInput {
                    expected_version: t.version,
                    picks,
                },
            )
            .await
            .with_context(|| format!("{step}: dispatch"))?
            .transfer;
        }
        if t.status == TransferStatus::Dispatched {
            let picks = t
                .lines
                .iter()
                .flat_map(|l| {
                    l.picks.iter().map(|p| ReceivedPick {
                        line_no: l.line_no,
                        pick_no: p.pick_no,
                        received: p.quantity,
                        damaged: 0,
                    })
                })
                .collect();
            t = transfers::receive(
                self.store,
                &self.branch_head,
                &self
                    .branch_head
                    .command(self.request(), Some(self.key(&format!("{step}.receive")))),
                id,
                &ReceiveInput {
                    expected_version: t.version,
                    location: Some(location),
                    picks,
                },
            )
            .await
            .with_context(|| format!("{step}: receive"))?
            .transfer;
        }
        if t.status != TransferStatus::Received {
            anyhow::bail!("{step}: transfer TR-{:05} is {}", t.number, t.status);
        }
        Ok(id)
    }
}

pub(crate) async fn location(
    store: &PgDirectory,
    org: &Organization,
    branch_code: &str,
    code: &str,
) -> anyhow::Result<(BranchId, LocationId)> {
    let branch = store
        .list_branches(org.id)
        .await?
        .into_iter()
        .find(|b| b.code == branch_code)
        .with_context(|| format!("branch {branch_code} missing"))?;
    let location = store
        .list_locations(org.id, branch.id)
        .await?
        .into_iter()
        .find(|l| l.code == code)
        .with_context(|| format!("location {code} missing"))?;
    Ok((branch.id, location.id))
}

/// Seeds the walkthrough's catalogue, suppliers, orders and stock. Needs the branches,
/// locations and users from `seed::run`.
pub async fn run(store: &PgDirectory, org: &Organization) -> anyhow::Result<()> {
    let seed = Seed::new(store, org, "dev-seed").await?;
    let (main, main_wh) = location(store, org, "MAIN", "MAIN.WH").await?;
    let (branch_a, branch_a_store) = location(store, org, "BR-A", "BR-A.STORE").await?;

    // Catalogue.
    let pharma = id(&seed
        .approved(
            "maker.synthetic-pharma",
            "manufacturers",
            json!({"name": "Synthetic Pharma Ltd (dev)"}),
        )
        .await?);
    let devices = id(&seed
        .approved(
            "maker.testwell-devices",
            "manufacturers",
            json!({"name": "Testwell Devices Ltd (dev)"}),
        )
        .await?);
    let synthamox = seed.medicine("Synthamox", "500", "capsule", pharma).await?;
    let paratestamol = seed
        .medicine("Paratestamol", "500", "tablet", pharma)
        .await?;
    let ibusynth = seed.medicine("Ibusynth", "200", "tablet", pharma).await?;
    let syringe_product = id(&seed
        .approved(
            "syringe.product",
            "products",
            json!({"kind": "device", "manufacturer_id": devices, "name": "Synthetic Syringe 5 ml",
                   "device_attributes": {"capacity": {"amount": "5", "unit": "ml"},
                                         "sterile": true}}),
        )
        .await?);
    let syringe = seed
        .sku(
            "syringe",
            syringe_product,
            "piece",
            &[("box", 50, false, true), ("pack", 10, true, false)],
        )
        .await?;
    println!("catalogue: Synthamox, Paratestamol, Ibusynth, Synthetic Syringe 5 ml");

    // Suppliers.
    let supplies = seed
        .supplier(
            "SYN-SUP-01",
            "Synthetic Supplies Ltd (dev)",
            30,
            "orders@synthetic-supplies.test",
            true,
            &[
                (synthamox, "SS-100"),
                (paratestamol, "SS-200"),
                (ibusynth, "SS-300"),
                (syringe, "SS-900"),
            ],
        )
        .await?;
    let testwell = seed
        .supplier(
            "SYN-SUP-02",
            "Testwell Distributors (dev)",
            45,
            "orders@testwell.test",
            false,
            &[(paratestamol, "TW-20"), (ibusynth, "TW-30")],
        )
        .await?;
    println!("suppliers: SYN-SUP-01, SYN-SUP-02 (synthetic)");

    // Stock at the main warehouse: received in full, released, one box held as damaged.
    let order = seed
        .order(
            "po.main-stocked",
            supplies,
            main,
            &[
                (synthamox, 20, "1250.00"),
                (paratestamol, 30, "480.00"),
                (syringe, 10, "2100.00"),
            ],
            Stage::Issued,
        )
        .await?;
    let receipt = seed
        .receive(
            "po.main-stocked",
            order,
            main_wh,
            "SYN-INV-0001",
            &[
                (1, 20, "SYN-LOT-A1"),
                (2, 30, "SYN-LOT-P1"),
                (3, 10, "SYN-LOT-S1"),
            ],
        )
        .await?;
    seed.decide("po.main-stocked", receipt, 1, 20, None).await?;
    seed.decide("po.main-stocked", receipt, 2, 29, None).await?;
    seed.decide(
        "po.main-stocked",
        receipt,
        2,
        1,
        Some("Carton crushed in transit (dev)"),
    )
    .await?;
    seed.decide("po.main-stocked", receipt, 3, 10, None).await?;

    // Stock for Branch A, where the telesales agent sells from: only the main warehouse
    // buys, so the main warehouse receives it and sends it on by transfer.
    let order = seed
        .order(
            "po.main-for-branch-a",
            supplies,
            main,
            &[
                (synthamox, 5, "1250.00"),
                (ibusynth, 4, "650.00"),
                (syringe, 2, "2100.00"),
            ],
            Stage::Issued,
        )
        .await?;
    let receipt = seed
        .receive(
            "po.main-for-branch-a",
            order,
            main_wh,
            "SYN-INV-0002",
            &[
                (1, 5, "SYN-LOT-A2"),
                (2, 4, "SYN-LOT-I2"),
                (3, 2, "SYN-LOT-S2"),
            ],
        )
        .await?;
    for (line, boxes) in [(1, 5), (2, 4), (3, 2)] {
        seed.decide("po.main-for-branch-a", receipt, line, boxes, None)
            .await?;
    }
    // Dispatch fixes transfer prices, so the pricing settings come first.
    seed.pricing_settings().await?;
    println!("pricing settings: BD-04 defaults proposed by finance@, approved by director@");
    seed.transfer(
        "transfer.branch-a-stocked",
        branch_a,
        branch_a_store,
        "Opening stock for Branch A (dev)",
        &[
            (synthamox, "box", 5),
            (ibusynth, "box", 4),
            (syringe, "box", 2),
        ],
    )
    .await?;
    println!(
        "transfer: MAIN to BR-A requested by head.a@, approved by head.main@, dispatched by \
         warehouse@, received by head.a@"
    );

    // Partly received and still in quarantine: the verifier's queue.
    let order = seed
        .order(
            "po.awaiting-release",
            testwell,
            main,
            &[(ibusynth, 40, "640.00")],
            Stage::Issued,
        )
        .await?;
    seed.receive(
        "po.awaiting-release",
        order,
        main_wh,
        "TW-DN-0001",
        &[(1, 30, "SYN-LOT-I1")],
    )
    .await?;

    // Issued and waiting for goods; waiting for the director; still a draft.
    seed.order(
        "po.awaiting-goods",
        testwell,
        main,
        &[(paratestamol, 25, "470.00")],
        Stage::Issued,
    )
    .await?;
    seed.order(
        "po.awaiting-approval",
        supplies,
        main,
        &[(synthamox, 15, "1250.00")],
        Stage::Submitted,
    )
    .await?;
    seed.order(
        "po.draft",
        testwell,
        main,
        &[(paratestamol, 6, "470.00")],
        Stage::Draft,
    )
    .await?;
    println!(
        "purchase orders (all at MAIN): 2 received and released, 1 partly received awaiting \
         release, 1 issued, 1 awaiting approval, 1 draft"
    );
    seed.finance_settings().await?;
    println!(
        "finance settings: sample account mapping, tax codes (S16 default) and invoicing, \
         approved by director@"
    );
    seed.document_details().await?;
    println!(
        "document details: Medina logo, Medina Remedies address and contacts, brand colour {MEDINA_BLUE}, \
         watermark on; proposed by admin@, approved by admin2@"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use medina_application::AppError;
    use medina_application::catalogue::search;
    use medina_application::context::Actor;
    use medina_application::inventory;
    use medina_application::ports::inventory::SkuStock;
    use medina_application::ports::settings::SettingsStore;
    use sqlx::PgPool;

    use super::*;

    /// The stock of the first SKU of the product `name` at `site`, as `who` finds it.
    async fn stock(store: &PgDirectory, who: &Principal, site: BranchId, name: &str) -> SkuStock {
        let found = search::search_products(store, who, Some(name), None)
            .await
            .expect("search");
        let hit = found
            .items
            .iter()
            .find(|h| h.display_label.starts_with(name))
            .unwrap_or_else(|| panic!("{name} not found"));
        let skus: Vec<SkuId> = hit.skus.iter().map(|s| s.id).collect();
        assert_eq!(skus.len(), 1, "{name}");
        inventory::site_stock(store, who, site, &skus)
            .await
            .expect("stock")[&skus[0]]
    }

    async fn counts(pool: &PgPool, sql: &str) -> Vec<(String, i64)> {
        sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .fetch_all(pool)
            .await
            .expect(sql)
    }

    #[sqlx::test(migrations = "../../migrations")]
    async fn the_seed_stocks_what_search_shows_and_runs_again(pool: PgPool) {
        let store = PgDirectory::new(pool.clone());
        let operator = Actor::OperatorCli {
            label: "cli:test".into(),
        };
        seed_twice(&store, &operator).await;

        let org = store
            .find_organization("MEDINA")
            .await
            .expect("organization")
            .expect("organization");
        let members = store
            .list_members(
                org.id,
                Page::new(Some(Page::MAX_LIMIT), None).expect("page"),
            )
            .await
            .expect("members")
            .items;
        let (main, _) = location(&store, &org, "MAIN", "MAIN.WH")
            .await
            .expect("MAIN");
        let (branch_a, _) = location(&store, &org, "BR-A", "BR-A.STORE")
            .await
            .expect("BR-A");
        let available = |available, on_hand| SkuStock {
            available,
            on_hand,
            reserved: 0,
        };

        // The document details are in force: the Medina logo (readable by the PDF writer), the
        // logo's blue and the watermark, proposed by admin@ and approved by admin2@.
        let docs = finance_settings::effective_documents(&store, org.id)
            .await
            .expect("document details")
            .expect("approved");
        assert_eq!(docs.to_input(), document_details_input());
        assert_eq!(docs.brand_color.hex(), MEDINA_BLUE);
        assert!(docs.watermark);
        let logo = docs.logo.as_ref().expect("a logo");
        assert_eq!(logo.decoded().as_deref(), Some(MEDINA_LOGO));
        let image =
            medina_api::pdf_image::Image::from_bytes(MEDINA_LOGO).expect("the PDF reads it");
        assert_eq!((image.width, image.height), (404, 238));
        let version = store
            .effective(org.id, SettingKey::OrganizationDocuments)
            .await
            .expect("version")
            .expect("in force");
        assert_eq!(version.number, 1, "the second run proposes nothing");
        let by = |email: &str| {
            members
                .iter()
                .find(|m| m.email == email)
                .map(|m| m.user_id)
                .expect("member")
        };
        assert_eq!(version.created_by, by(ADMIN));
        assert_eq!(version.decided_by, Some(by(ADMIN2)));

        // Branch A's telesales agent finds what the main warehouse sent, in base units.
        let agent = act_as(&store, &org, &members, "agent.a@medina.test")
            .await
            .expect("agent");
        assert_eq!(
            stock(&store, &agent, branch_a, "Synthamox").await,
            available(500, 500)
        );
        assert_eq!(
            stock(&store, &agent, branch_a, "Ibusynth").await,
            available(400, 400)
        );
        assert_eq!(
            stock(&store, &agent, branch_a, "Synthetic Syringe").await,
            available(100, 100)
        );
        assert_eq!(
            stock(&store, &agent, branch_a, "Paratestamol").await,
            available(0, 0)
        );

        // Acting as a member gives their roles' permissions at their branches, no more.
        let skus = [SkuId::new()];
        assert!(matches!(
            inventory::site_stock(&store, &agent, main, &skus).await,
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            procurement::list_suppliers(
                &store,
                &agent,
                &Default::default(),
                Page::new(None, None).expect("page")
            )
            .await,
            Err(AppError::Forbidden(_))
        ));
        let auditor = members
            .iter()
            .find(|m| m.email == "auditor@medina.test")
            .expect("auditor");
        let head = members
            .iter()
            .find(|m| m.email == "head.a@medina.test")
            .expect("head");
        sqlx::query("UPDATE users SET status = 'disabled' WHERE id = $1")
            .bind(auditor.user_id.as_uuid())
            .execute(&pool)
            .await
            .expect("disable");
        sqlx::query("UPDATE memberships SET status = 'suspended' WHERE id = $1")
            .bind(head.membership_id.as_uuid())
            .execute(&pool)
            .await
            .expect("suspend");
        for (who, member) in [("disabled", auditor), ("suspended", head)] {
            assert!(
                matches!(
                    identity::act_as_member(&store, &org, member.user_id).await,
                    Err(AppError::Forbidden(_))
                ),
                "{who}"
            );
        }

        // At the main warehouse one box is held as damaged, and the partial delivery of
        // Ibusynth is on hand but in quarantine, so not sellable.
        let warehouse = act_as(&store, &org, &members, "warehouse@medina.test")
            .await
            .expect("warehouse");
        assert_eq!(
            stock(&store, &warehouse, main, "Synthamox").await,
            available(2000, 2000)
        );
        assert_eq!(
            stock(&store, &warehouse, main, "Paratestamol").await,
            available(2900, 3000)
        );
        assert_eq!(
            stock(&store, &warehouse, main, "Ibusynth").await,
            available(0, 3000)
        );

        // One of each state the demo shows, made once although the seed ran twice.
        let orders = counts(
            &pool,
            "SELECT status::text, count(*) FROM purchase_orders GROUP BY 1 ORDER BY 1",
        )
        .await;
        let expected = [
            ("draft", 1),
            ("issued", 1),
            ("partially_received", 1),
            ("received", 2),
            ("submitted", 1),
        ];
        assert_eq!(
            orders,
            expected.map(|(s, n)| (s.to_owned(), n)).to_vec(),
            "orders"
        );
        // Only the main warehouse buys; Branch A's stock came by one transfer.
        let sites = counts(
            &pool,
            "SELECT b.code, count(*) FROM purchase_orders p JOIN branches b ON b.id = p.branch_id
             GROUP BY 1",
        )
        .await;
        assert_eq!(sites, vec![("MAIN".to_owned(), 6)], "orders by site");
        let moved = counts(
            &pool,
            "SELECT f.code || '>' || t.code || ':' || x.status::text, count(*)
             FROM transfers x JOIN branches f ON f.id = x.from_branch_id
             JOIN branches t ON t.id = x.to_branch_id GROUP BY 1",
        )
        .await;
        assert_eq!(moved, vec![("MAIN>BR-A:received".to_owned(), 1)]);
        let decisions = counts(
            &pool,
            "SELECT outcome::text, count(*) FROM quality_decisions GROUP BY 1 ORDER BY 1",
        )
        .await;
        assert_eq!(
            decisions,
            vec![("hold".to_owned(), 1), ("release".to_owned(), 6)]
        );
        let synthetic = counts(
            &pool,
            "SELECT synthetic::text, count(*) FROM suppliers GROUP BY 1",
        )
        .await;
        assert_eq!(synthetic, vec![("true".to_owned(), 2)]);

        // The pricing and finance settings and the document details are in force, once each
        // although the seed ran twice.
        let proposals = counts(
            &pool,
            "SELECT key || ':' || status::text, count(*) FROM setting_proposals GROUP BY 1
             ORDER BY 1",
        )
        .await;
        assert_eq!(
            proposals,
            [
                "branch_payment_accounts",
                "finance_accounts",
                "finance_credit_control",
                "finance_invoicing",
                "finance_tax",
                "organization_documents",
                "pricing"
            ]
            .map(|k| (format!("{k}:approved"), 1))
            .to_vec()
        );
        let (version, pricing) = settings::effective_pricing(&store, org.id)
            .await
            .expect("pricing in force");
        assert_eq!(pricing.min_markup_branch_selling.to_string(), "10");
        assert_ne!(Some(version.created_by), version.decided_by);
        let (_, invoicing) =
            medina_application::finance_settings::effective_invoicing(&store, org.id)
                .await
                .expect("invoicing in force");
        assert_eq!(invoicing.default_tax_code, "S16");
        let (_, mapping) = medina_application::finance_settings::effective_accounts(&store, org.id)
            .await
            .expect("mapping")
            .expect("mapping in force");
        assert_eq!(mapping.package_code("4090"), Some("4090"));
        // Every received line was costed from its order's price, and each SKU averaged.
        let uncosted: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM goods_receipt_lines r
             JOIN goods_receipts g ON g.id = r.goods_receipt_id
             WHERE g.status = 'posted' AND NOT EXISTS (
                 SELECT 1 FROM goods_receipt_line_costs c
                 WHERE c.goods_receipt_id = r.goods_receipt_id AND c.line_no = r.line_no)",
        )
        .fetch_one(&pool)
        .await
        .expect("costs");
        assert_eq!(uncosted, 0);

        // Each step was taken by the dev user whose job it is, never the operator.
        let operator_events: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit_events
             WHERE object_type IN ('purchase_order', 'goods_receipt', 'supplier', 'transfer')
               AND actor_type <> 'user'",
        )
        .fetch_one(&pool)
        .await
        .expect("audit");
        assert_eq!(operator_events, 0);
    }

    #[sqlx::test(migrations = "../../migrations")]
    async fn nobody_is_acted_as_in_an_inactive_organization(pool: PgPool) {
        let store = PgDirectory::new(pool.clone());
        let operator = Actor::OperatorCli {
            label: "cli:test".into(),
        };
        crate::seed::run(&store, &operator).await.expect("seed");
        sqlx::query("UPDATE organizations SET active = false WHERE code = 'MEDINA'")
            .execute(&pool)
            .await
            .expect("deactivate");
        let org = store
            .find_organization("MEDINA")
            .await
            .expect("organization")
            .expect("organization");
        let members = store
            .list_members(
                org.id,
                Page::new(Some(Page::MAX_LIMIT), None).expect("page"),
            )
            .await
            .expect("members")
            .items;
        assert!(matches!(
            act_as(&store, &org, &members, BUYER)
                .await
                .map_err(|e| e.downcast::<AppError>()),
            Err(Ok(AppError::Forbidden(_)))
        ));
    }

    async fn seed_twice(store: &PgDirectory, operator: &Actor) {
        crate::seed::run(store, operator).await.expect("first run");
        crate::seed::run(store, operator).await.expect("second run");
    }
}
