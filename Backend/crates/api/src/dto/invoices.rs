//! Sales invoice shapes (plan `finance` phase 7.4; designs F1–F3). Money and prices are
//! strings, VAT-exclusive prices in KES per order unit; dates are `YYYY-MM-DD`; order numbers
//! are bare numbers the client formats (SO-00042).

use medina_application::invoicing::{InvoiceDocument, IssueOutcome};
use medina_application::ports::invoicing::{
    InvoiceSummary, ReadyDelivery, SalesInvoice, SalesInvoiceLine,
};
use medina_domain::finance::invoice::{InvoiceStatus, InvoiceTiming, Rounding};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::dto::customers::DocumentStyleDto;
use crate::errors::RequestContext;

macro_rules! mirror {
    ($(#[$meta:meta])* $dto:ident <=> $domain:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $dto { $($variant),+ }

        impl From<$domain> for $dto {
            fn from(v: $domain) -> Self {
                match v { $($domain::$variant => Self::$variant),+ }
            }
        }

        impl From<$dto> for $domain {
            fn from(v: $dto) -> Self {
                match v { $($dto::$variant => Self::$variant),+ }
            }
        }
    };
}

mirror!(
    /// `draft` (generated, not posted), `issued` (numbered and posted), `cancelled` (a draft
    /// cancelled; its deliveries free again), `reversed` (its entry reversed).
    InvoiceStatusDto <=> InvoiceStatus { Draft, Issued, Cancelled, Reversed }
);
mirror!(
    /// Where VAT rounds to cents: each line, or once per tax code per invoice.
    RoundingDto <=> Rounding { PerLine, PerInvoice }
);
mirror!(
    /// One invoice per hand-over or stop, or one per order once fully delivered.
    InvoiceTimingDto <=> InvoiceTiming { PerDelivery, PerOrderComplete }
);

#[derive(Debug, Clone, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct InvoiceQuery {
    pub status: Option<InvoiceStatusDto>,
    pub customer_id: Option<Uuid>,
    pub site_id: Option<Uuid>,
    /// Invoice dates from (`YYYY-MM-DD`), inclusive.
    pub from: Option<String>,
    /// Invoice dates to (`YYYY-MM-DD`), inclusive.
    pub to: Option<String>,
    /// Part of the INV number, SO number, customer name or code.
    pub q: Option<String>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct InvoiceSummaryDto {
    pub id: Uuid,
    pub status: InvoiceStatusDto,
    /// INV-2026-00001, once issued.
    pub code: Option<String>,
    pub order_id: Uuid,
    pub order_number: i32,
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    pub document_style: DocumentStyleDto,
    pub site_id: Uuid,
    pub site_name: String,
    pub invoice_date: String,
    pub due_date: String,
    pub net: String,
    pub vat: String,
    pub gross: String,
    /// What is still owed, once issued.
    pub balance_due: Option<String>,
    pub line_count: i64,
    pub version: i32,
}

impl From<InvoiceSummary> for InvoiceSummaryDto {
    fn from(i: InvoiceSummary) -> Self {
        Self {
            id: i.id.as_uuid(),
            status: i.status.into(),
            code: i.code,
            order_id: i.order_id.as_uuid(),
            order_number: i.order_number,
            customer_id: i.customer_id.as_uuid(),
            customer_code: i.customer_code,
            customer_name: i.customer_name,
            document_style: i.document_style.into(),
            site_id: i.site_id.as_uuid(),
            site_name: i.site_name,
            invoice_date: i.invoice_date.to_string(),
            due_date: i.due_date.to_string(),
            net: i.net.to_string(),
            vat: i.vat.to_string(),
            gross: i.gross.to_string(),
            balance_due: i.balance_due.map(|b| b.to_string()),
            line_count: i.line_count,
            version: i.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct InvoicePage {
    /// Newest first.
    pub items: Vec<InvoiceSummaryDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct InvoiceLineDto {
    pub line_no: i16,
    pub delivery_id: Uuid,
    pub order_line_no: i32,
    pub sku_id: Uuid,
    pub product_id: Uuid,
    pub product_name: String,
    pub unit_code: String,
    pub quantity: i64,
    pub unit_price: String,
    /// Frozen when drafted: the code and its rate on the invoice date.
    pub tax_code: String,
    /// `vat_standard`, `vat_zero` or `vat_exempt`.
    pub tax_kind: String,
    /// Percent; `null` for an exempt code.
    pub tax_rate: Option<String>,
    pub net: String,
    pub vat: String,
    pub gross: String,
}

impl From<SalesInvoiceLine> for InvoiceLineDto {
    fn from(l: SalesInvoiceLine) -> Self {
        Self {
            line_no: l.line_no,
            delivery_id: l.delivery_id,
            order_line_no: l.order_line_no,
            sku_id: l.sku_id,
            product_id: l.product_id,
            product_name: l.product_name,
            unit_code: l.unit_code,
            quantity: l.quantity,
            unit_price: format!("{:.2}", l.unit_price),
            tax_code: l.tax_code,
            tax_kind: l.tax_kind.as_str().to_owned(),
            tax_rate: l.tax_rate.map(|r| r.normalize().to_string()),
            net: l.net.to_string(),
            vat: l.vat.to_string(),
            gross: l.gross.to_string(),
        }
    }
}

/// eTIMS (rule 7): all `null` while `etims_enabled` is off or until the invoice is signed.
#[derive(Debug, Serialize, ToSchema)]
pub struct EtimsDto {
    pub enabled: bool,
    pub invoice_no: Option<String>,
    pub cu_serial: Option<String>,
    pub qr: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub signed_at: Option<OffsetDateTime>,
}

/// Who the invoice goes to and ready-made links: the customer's contact flagged to receive
/// invoices, else the primary contact. A plain customer's messages carry no Medina name.
#[derive(Debug, Serialize, ToSchema)]
pub struct InvoiceShareDto {
    pub recipient_name: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    /// `mailto:` with subject and body.
    pub email_link: Option<String>,
    /// `https://wa.me/…?text=…`.
    pub whatsapp_link: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct InvoiceDto {
    pub id: Uuid,
    pub status: InvoiceStatusDto,
    pub code: Option<String>,
    pub order_id: Uuid,
    pub order_number: i32,
    pub stop_id: Option<Uuid>,
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    pub customer_kra_pin: Option<String>,
    /// Frozen from the customer when drafted (BD-58): the PDF's layout.
    pub document_style: DocumentStyleDto,
    pub site_id: Uuid,
    pub site_name: String,
    pub invoice_date: String,
    pub due_date: String,
    pub rounding: RoundingDto,
    pub net: String,
    pub vat: String,
    pub gross: String,
    pub balance_due: Option<String>,
    /// The posted entry (open it at `/finance/entries/{entry_id}`).
    pub entry_id: Option<Uuid>,
    pub entry_code: Option<String>,
    /// The seller's registered name and KRA PIN, printed on every invoice.
    pub seller_name: Option<String>,
    pub seller_kra_pin: Option<String>,
    pub etims: EtimsDto,
    pub share: InvoiceShareDto,
    pub created_by: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub issued_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub version: i32,
    pub lines: Vec<InvoiceLineDto>,
}

impl From<SalesInvoice> for InvoiceDto {
    fn from(i: SalesInvoice) -> Self {
        Self::from(InvoiceDocument {
            invoice: i,
            organization_name: String::new(),
            seller_name: None,
            seller_kra_pin: None,
            etims_enabled: false,
            documents: None,
            recipient: None,
            email_link: None,
            whatsapp_link: None,
        })
    }
}

impl From<InvoiceDocument> for InvoiceDto {
    fn from(d: InvoiceDocument) -> Self {
        let i = d.invoice;
        Self {
            id: i.id.as_uuid(),
            status: i.status.into(),
            code: i.code,
            order_id: i.order_id.as_uuid(),
            order_number: i.order_number,
            stop_id: i.stop_id,
            customer_id: i.customer_id.as_uuid(),
            customer_code: i.customer_code,
            customer_name: i.customer_name,
            customer_kra_pin: i.customer_kra_pin,
            document_style: i.document_style.into(),
            site_id: i.site_id.as_uuid(),
            site_name: i.site_name,
            invoice_date: i.invoice_date.to_string(),
            due_date: i.due_date.to_string(),
            rounding: i.rounding.into(),
            net: i.net.to_string(),
            vat: i.vat.to_string(),
            gross: i.gross.to_string(),
            balance_due: i.balance_due.map(|b| b.to_string()),
            entry_id: i.entry_id.map(|e| e.as_uuid()),
            entry_code: i.entry_code,
            seller_name: d.seller_name,
            seller_kra_pin: d.seller_kra_pin,
            etims: EtimsDto {
                enabled: d.etims_enabled,
                invoice_no: i.etims.invoice_no,
                cu_serial: i.etims.cu_serial,
                qr: i.etims.qr,
                signed_at: i.etims.signed_at,
            },
            share: InvoiceShareDto {
                recipient_name: d.recipient.as_ref().map(|r| r.name.clone()),
                email: d.recipient.as_ref().and_then(|r| r.email.clone()),
                phone: d.recipient.as_ref().and_then(|r| r.phone.clone()),
                email_link: d.email_link,
                whatsapp_link: d.whatsapp_link,
            },
            created_by: i.created_by.as_uuid(),
            created_at: i.created_at,
            issued_at: i.issued_at,
            cancel_reason: i.cancel_reason,
            version: i.version,
            lines: i.lines.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReadyQuery {
    pub site_id: Option<Uuid>,
    pub customer_id: Option<Uuid>,
    /// Delivery dates from (`YYYY-MM-DD`), inclusive.
    pub from: Option<String>,
    /// Delivery dates to (`YYYY-MM-DD`), inclusive.
    pub to: Option<String>,
}

/// A delivery not yet on a live invoice.
#[derive(Debug, Serialize, ToSchema)]
pub struct ReadyDeliveryDto {
    pub delivery_id: Uuid,
    pub order_id: Uuid,
    pub order_number: i32,
    pub order_line_no: i32,
    pub delivered_on: String,
    pub stop_id: Option<Uuid>,
    pub customer_id: Uuid,
    pub customer_name: String,
    pub site_id: Uuid,
    pub site_name: String,
    pub sku_id: Uuid,
    pub product_name: String,
    pub unit_code: String,
    pub quantity: i64,
    pub unit_price: String,
    /// Nothing left to deliver on the order (what `per_order_complete` waits for).
    pub order_complete: bool,
}

impl From<ReadyDelivery> for ReadyDeliveryDto {
    fn from(d: ReadyDelivery) -> Self {
        Self {
            delivery_id: d.delivery_id,
            order_id: d.order_id.as_uuid(),
            order_number: d.order_number,
            order_line_no: d.order_line_no,
            delivered_on: d.delivered_on.to_string(),
            stop_id: d.stop_id,
            customer_id: d.customer_id.as_uuid(),
            customer_name: d.customer_name,
            site_id: d.site_id.as_uuid(),
            site_name: d.site_name,
            sku_id: d.sku_id,
            product_name: d.product_name,
            unit_code: d.unit_code,
            quantity: d.quantity,
            unit_price: format!("{:.2}", d.unit_price),
            order_complete: d.order_complete,
        }
    }
}

/// Generating takes no input: every delivery not yet invoiced is drafted.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GenerateInvoicesRequest {}

#[derive(Debug, Serialize, ToSchema)]
pub struct GeneratedInvoicesDto {
    /// The drafts made (none when every delivery is already on an invoice).
    pub invoice_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueInvoiceRequest {
    /// The `version` you last read.
    pub expected_version: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CancelInvoiceRequest {
    /// The `version` you last read.
    pub expected_version: i32,
    /// Why, 1-500 characters.
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BulkIssueItem {
    pub id: Uuid,
    pub expected_version: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BulkIssueRequest {
    /// 1-100 drafts, each issued on its own.
    pub invoices: Vec<BulkIssueItem>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BulkIssueError {
    /// The code the single issue would answer (`OPENING_INVOICES_REQUIRED`, `PERIOD_CLOSED`,
    /// `VERSION_CONFLICT`, `INVALID_STATE` …).
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BulkIssueResultDto {
    pub id: Uuid,
    pub issued: bool,
    /// The INV number and new version, when issued.
    pub code: Option<String>,
    pub version: Option<i32>,
    pub error: Option<BulkIssueError>,
}

impl BulkIssueResultDto {
    pub fn new(o: IssueOutcome, ctx: &RequestContext) -> Self {
        match o.result {
            Ok(i) => Self {
                id: o.id.as_uuid(),
                issued: true,
                code: i.code,
                version: Some(i.version),
                error: None,
            },
            Err(e) => {
                let body = ctx.err(e).body;
                Self {
                    id: o.id.as_uuid(),
                    issued: false,
                    code: None,
                    version: None,
                    error: Some(BulkIssueError {
                        code: body.code,
                        message: body.message,
                    }),
                }
            }
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BulkIssueDto {
    /// In the order asked; one refusal never stops the others.
    pub results: Vec<BulkIssueResultDto>,
}
