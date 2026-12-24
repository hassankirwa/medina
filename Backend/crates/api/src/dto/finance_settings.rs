//! Finance's governed settings shapes (plan `finance` phase 3; ADR 0007): the account mapping
//! (A3), tax codes (A4) and invoicing (phase 7). Rates are percent strings such as "16"; dates are `YYYY-MM-DD`.

use medina_application::ports::names::Names;
use medina_application::ports::settings::SettingProposal;
use medina_domain::finance::credit_control::CreditControlInput;
use medina_domain::finance::invoice::{
    InvoiceTiming, InvoicingInput, InvoicingSettings, ProductTaxCodeInput, Rounding,
};
use medina_domain::finance::payment_accounts::PaymentAccountsInput;
use medina_domain::finance::settings::{
    AccountMapping, AccountMappingInput, MappedAccountInput, TaxCodeInput, TaxRateInput,
    TaxSettings, TaxSettingsInput,
};
use medina_domain::organization::documents::{DocumentDetails, DocumentDetailsInput};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::pricing::ProposalStatusDto;

/// What every proposal carries, whatever its key.
#[derive(Debug, Serialize, ToSchema)]
pub struct ProposalFieldsDto {
    pub id: Uuid,
    /// Per organization and key, from 1.
    pub number: i32,
    pub status: ProposalStatusDto,
    /// Why the change was proposed.
    pub comment: String,
    pub created_by: Uuid,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by: Uuid,
    pub updated_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub submitted_by: Option<Uuid>,
    pub submitted_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    /// Who approved, rejected or withdrew it.
    pub decided_by: Option<Uuid>,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    /// Approved: in force from this moment until a later approval.
    #[serde(with = "time::serde::rfc3339::option")]
    pub effective_from: Option<OffsetDateTime>,
    /// The version in force when this one was approved.
    pub replaces_id: Option<Uuid>,
    /// Send back as `expected_version` when editing a draft.
    pub version: i32,
}

impl ProposalFieldsDto {
    pub fn named(p: SettingProposal, names: &Names) -> Self {
        Self {
            id: p.id.as_uuid(),
            number: p.number,
            status: p.status.into(),
            comment: p.comment,
            created_by: p.created_by.as_uuid(),
            created_by_name: names.user(p.created_by),
            created_at: p.created_at,
            updated_by: p.updated_by.as_uuid(),
            updated_by_name: names.user(p.updated_by),
            updated_at: p.updated_at,
            submitted_by: p.submitted_by.map(|u| u.as_uuid()),
            submitted_by_name: names.user_opt(p.submitted_by),
            submitted_at: p.submitted_at,
            decided_by: p.decided_by.map(|u| u.as_uuid()),
            decided_by_name: names.user_opt(p.decided_by),
            decided_at: p.decided_at,
            decision_comment: p.decision_comment,
            effective_from: p.effective_from,
            replaces_id: p.replaces_id.map(|r| r.as_uuid()),
            version: p.version,
        }
    }
}

// ---------- A3 ----------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MappedAccountDto {
    /// A Medina account code from `GET /finance/accounts`.
    #[schema(example = "1100")]
    pub account_code: String,
    /// The accounting package's code for it.
    #[schema(example = "1100")]
    pub package_code: String,
}

/// Medina's accounts mapped to the package's codes; an account left out has no code yet.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AccountMappingDto {
    /// 1-500 rows, one per account; sorted by account code when stored.
    pub accounts: Vec<MappedAccountDto>,
}

impl From<&AccountMappingDto> for AccountMappingInput {
    fn from(d: &AccountMappingDto) -> Self {
        Self {
            accounts: d
                .accounts
                .iter()
                .map(|a| MappedAccountInput {
                    account_code: a.account_code.clone(),
                    package_code: a.package_code.clone(),
                })
                .collect(),
        }
    }
}

impl From<AccountMapping> for AccountMappingDto {
    fn from(m: AccountMapping) -> Self {
        Self {
            accounts: m
                .accounts
                .into_iter()
                .map(|a| MappedAccountDto {
                    account_code: a.account_code,
                    package_code: a.package_code,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AccountMappingProposalDto {
    #[serde(flatten)]
    pub proposal: ProposalFieldsDto,
    pub value: AccountMappingDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AccountMappingSettingsDto {
    /// The approved version in force; `null` until one is approved.
    pub effective: Option<AccountMappingProposalDto>,
    /// The draft or submitted proposal, if any (at most one at a time).
    pub pending: Vec<AccountMappingProposalDto>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AccountMappingProposalPage {
    /// Newest first.
    pub items: Vec<AccountMappingProposalDto>,
    pub next_before: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AccountMappingProposalRequest {
    pub value: AccountMappingDto,
    /// Why, 1-1000 characters (required).
    #[schema(example = "Codes agreed with the accountant")]
    pub comment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AccountMappingProposalPatch {
    /// The `version` you last read.
    pub expected_version: i32,
    pub value: Option<AccountMappingDto>,
    pub comment: Option<String>,
}

// ---------- A4 ----------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TaxRateDto {
    /// Percent, 0-100, at most 2 places.
    #[schema(example = "16")]
    pub rate: String,
    /// Documents dated from this day use this rate.
    #[schema(example = "2021-01-01")]
    pub valid_from: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TaxCodeDto {
    #[schema(example = "S16")]
    pub code: String,
    #[schema(example = "VAT standard")]
    pub name: String,
    /// `vat_standard`, `vat_zero`, `vat_exempt` or `withholding_vat`.
    #[schema(example = "vat_standard")]
    pub kind: String,
    /// Oldest first, each later than the one before; none for an exempt code. Standard and
    /// withholding rates are above 0; a zero-rated code's rate is 0.
    pub rates: Vec<TaxRateDto>,
    /// The tax account it posts to (VAT output; VAT withheld by customers). Required except
    /// for an exempt code.
    #[schema(example = "2200")]
    pub account_code: Option<String>,
    /// VAT input on purchases; standard-rated codes only.
    #[schema(example = "1300")]
    pub input_account_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TaxSettingsValueDto {
    /// 1-500 codes, unique.
    pub codes: Vec<TaxCodeDto>,
    /// A letter, 9 digits and a letter.
    #[schema(example = "P051234567X")]
    pub kra_pin: Option<String>,
    pub registered_name: Option<String>,
}

impl From<&TaxSettingsValueDto> for TaxSettingsInput {
    fn from(d: &TaxSettingsValueDto) -> Self {
        Self {
            codes: d
                .codes
                .iter()
                .map(|c| TaxCodeInput {
                    code: c.code.clone(),
                    name: c.name.clone(),
                    kind: c.kind.clone(),
                    rates: c
                        .rates
                        .iter()
                        .map(|r| TaxRateInput {
                            rate: r.rate.clone(),
                            valid_from: r.valid_from.clone(),
                        })
                        .collect(),
                    account_code: c.account_code.clone(),
                    input_account_code: c.input_account_code.clone(),
                })
                .collect(),
            kra_pin: d.kra_pin.clone(),
            registered_name: d.registered_name.clone(),
        }
    }
}

impl From<TaxSettings> for TaxSettingsValueDto {
    fn from(t: TaxSettings) -> Self {
        let i = t.to_input();
        Self {
            codes: i
                .codes
                .into_iter()
                .map(|c| TaxCodeDto {
                    code: c.code,
                    name: c.name,
                    kind: c.kind,
                    rates: c
                        .rates
                        .into_iter()
                        .map(|r| TaxRateDto {
                            rate: r.rate,
                            valid_from: r.valid_from,
                        })
                        .collect(),
                    account_code: c.account_code,
                    input_account_code: c.input_account_code,
                })
                .collect(),
            kra_pin: i.kra_pin,
            registered_name: i.registered_name,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TaxProposalDto {
    #[serde(flatten)]
    pub proposal: ProposalFieldsDto,
    pub value: TaxSettingsValueDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TaxSettingsDto {
    /// The approved version in force; `null` until one is approved, and documents that need
    /// tax refuse until then (`TAX_SETTINGS_NOT_APPROVED`).
    pub effective: Option<TaxProposalDto>,
    /// The draft or submitted proposal, if any (at most one at a time).
    pub pending: Vec<TaxProposalDto>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TaxProposalPage {
    /// Newest first.
    pub items: Vec<TaxProposalDto>,
    pub next_before: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TaxProposalRequest {
    pub value: TaxSettingsValueDto,
    /// Why, 1-1000 characters (required).
    #[schema(example = "Sample rates, to be confirmed by the accountant (BD-05)")]
    pub comment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TaxProposalPatch {
    /// The `version` you last read.
    pub expected_version: i32,
    pub value: Option<TaxSettingsValueDto>,
    pub comment: Option<String>,
}

// ---------- invoicing (plan `finance` phase 7) ----------

/// A product sold under another tax code than the default (the bulk override, A4).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProductTaxCodeDto {
    pub product_id: Uuid,
    #[schema(example = "EX")]
    pub tax_code: String,
}

/// How invoices are made. Every code is an approved sales tax code (not withholding).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InvoicingValueDto {
    /// The code a product without an override is sold under.
    #[schema(example = "S16")]
    pub default_tax_code: String,
    pub rounding: crate::dto::invoices::RoundingDto,
    pub invoice_timing: crate::dto::invoices::InvoiceTimingDto,
    /// eTIMS signing (rule 7); off by default.
    pub etims_enabled: bool,
    /// Up to 5000 products, each once.
    #[serde(default)]
    pub products: Vec<ProductTaxCodeDto>,
}

impl From<&InvoicingValueDto> for InvoicingInput {
    fn from(v: &InvoicingValueDto) -> Self {
        Self {
            default_tax_code: v.default_tax_code.clone(),
            rounding: Rounding::from(v.rounding).as_str().to_owned(),
            invoice_timing: InvoiceTiming::from(v.invoice_timing).as_str().to_owned(),
            etims_enabled: v.etims_enabled,
            products: v
                .products
                .iter()
                .map(|p| ProductTaxCodeInput {
                    product_id: p.product_id.to_string(),
                    tax_code: p.tax_code.clone(),
                })
                .collect(),
        }
    }
}

impl From<InvoicingSettings> for InvoicingValueDto {
    fn from(s: InvoicingSettings) -> Self {
        Self {
            default_tax_code: s.default_tax_code,
            rounding: s.rounding.into(),
            invoice_timing: s.timing.into(),
            etims_enabled: s.etims_enabled,
            products: s
                .products
                .into_iter()
                .map(|(product_id, tax_code)| ProductTaxCodeDto {
                    product_id,
                    tax_code,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct InvoicingProposalDto {
    #[serde(flatten)]
    pub proposal: ProposalFieldsDto,
    pub value: InvoicingValueDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct InvoicingSettingsDto {
    /// The approved version in force; `null` until one is approved, and generating invoices
    /// refuses until then (`INVOICING_SETTINGS_NOT_APPROVED`).
    pub effective: Option<InvoicingProposalDto>,
    /// The draft or submitted proposal, if any (at most one at a time).
    pub pending: Vec<InvoicingProposalDto>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct InvoicingProposalPage {
    /// Newest first.
    pub items: Vec<InvoicingProposalDto>,
    pub next_before: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InvoicingProposalRequest {
    pub value: InvoicingValueDto,
    /// Why, 1-1000 characters (required).
    #[schema(example = "Provisional defaults (BD-05)")]
    pub comment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InvoicingProposalPatch {
    /// The `version` you last read.
    pub expected_version: i32,
    pub value: Option<InvoicingValueDto>,
    pub comment: Option<String>,
}

// ---------- organization document details (plan `finance` phase 7.8) ----------

/// What branded documents print under the organization's name. Blank fields are left off.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentDetailsValueDto {
    #[serde(default)]
    #[schema(example = "P.O. Box 1, Nairobi")]
    pub registered_address: String,
    #[serde(default)]
    #[schema(example = "+254 700 000 000")]
    pub phone: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub website: String,
    /// `data:image/png;base64,…` or `data:image/jpeg;base64,…`, at most 500 KB; `null` for none.
    #[serde(default)]
    pub logo: Option<String>,
    /// The colour branded documents are drawn in, `#rrggbb`; left out or blank: `#0b4fd1`.
    #[serde(default = "default_brand_color")]
    #[schema(example = "#0b4fd1", pattern = "^#[0-9a-fA-F]{6}$")]
    pub brand_color: String,
    /// A faint copy of the logo centred behind every page of a branded document (only when
    /// there is a logo). Left out: on.
    #[serde(default = "default_true")]
    pub watermark: bool,
}

fn default_brand_color() -> String {
    medina_domain::organization::documents::DEFAULT_BRAND_COLOR.to_owned()
}

fn default_true() -> bool {
    true
}

impl From<&DocumentDetailsValueDto> for DocumentDetailsInput {
    fn from(v: &DocumentDetailsValueDto) -> Self {
        Self {
            registered_address: v.registered_address.clone(),
            phone: v.phone.clone(),
            email: v.email.clone(),
            website: v.website.clone(),
            logo: v.logo.clone(),
            brand_color: v.brand_color.clone(),
            watermark: v.watermark,
        }
    }
}

impl From<DocumentDetails> for DocumentDetailsValueDto {
    fn from(d: DocumentDetails) -> Self {
        let i = d.to_input();
        Self {
            registered_address: i.registered_address,
            phone: i.phone,
            email: i.email,
            website: i.website,
            logo: i.logo,
            brand_color: i.brand_color,
            watermark: i.watermark,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DocumentDetailsProposalDto {
    #[serde(flatten)]
    pub proposal: ProposalFieldsDto,
    pub value: DocumentDetailsValueDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DocumentDetailsSettingsDto {
    /// The approved version in force; `null` until one is approved (branded documents then
    /// show the organization's name only).
    pub effective: Option<DocumentDetailsProposalDto>,
    /// The draft or submitted proposal, if any (at most one at a time).
    pub pending: Vec<DocumentDetailsProposalDto>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DocumentDetailsProposalPage {
    /// Newest first.
    pub items: Vec<DocumentDetailsProposalDto>,
    pub next_before: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentDetailsProposalRequest {
    pub value: DocumentDetailsValueDto,
    /// Why, 1-1000 characters (required).
    #[schema(example = "Head office moved")]
    pub comment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentDetailsProposalPatch {
    /// The `version` you last read.
    pub expected_version: i32,
    pub value: Option<DocumentDetailsValueDto>,
    pub comment: Option<String>,
}

// ---------- credit control (plan `finance` phase 8.2) ----------

/// What a credit rule does when it finds something: nothing, a notice (no status change), or
/// a hold through the customer's status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuleModeDto {
    Off,
    Warn,
    Hold,
}

/// How a write-off treats VAT: the gross always goes to bad debts; `claim_relief` lets finance
/// claim the VAT back afterwards (VAT bad-debt relief).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WriteOffVatDto {
    Gross,
    ClaimRelief,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OverdueRuleDto {
    pub mode: RuleModeDto,
    /// An invoice more than this many days past its due date (1-365).
    #[schema(example = 60)]
    pub days: i64,
    /// Invoices with less than this still due are ignored.
    #[schema(example = "1000.00")]
    pub ignore_under: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OverLimitRuleDto {
    pub mode: RuleModeDto,
    /// Credit used above this percent of the limit (50-500).
    #[schema(example = 110)]
    pub percent: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BouncedChequeRuleDto {
    pub mode: RuleModeDto,
    /// A cheque bounced within this many days (1-365).
    #[schema(example = 90)]
    pub days: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BrokenPromiseRuleDto {
    pub mode: RuleModeDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ExemptCustomerDto {
    pub customer_id: Uuid,
    /// Why the rules never hold this customer (1-500 characters).
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SuggestedLimitRuleDto {
    /// Months of sales looked at (1-36).
    #[schema(example = 12)]
    pub months: i64,
    /// Times the expected exposure (1-3).
    #[schema(example = "1.2")]
    pub cover: String,
    /// Rounded up to a multiple of this.
    #[schema(example = "10000")]
    pub round_to: String,
    /// One step lower when the average days to pay pass the terms by more than this.
    #[schema(example = 15)]
    pub slow_days: i64,
    /// Fewer months of history than this: "not enough history".
    #[schema(example = 3)]
    pub min_months: i64,
}

/// The credit control rules: each rule's mode and threshold, exempt customers, the daily run
/// (Nairobi), the grace after a person releases an auto-hold, write-off VAT, the suggested limit.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreditControlValueDto {
    pub overdue: OverdueRuleDto,
    pub over_limit: OverLimitRuleDto,
    pub bounced_cheque: BouncedChequeRuleDto,
    pub broken_promise: BrokenPromiseRuleDto,
    #[serde(default)]
    pub exempt: Vec<ExemptCustomerDto>,
    /// Release the rules' own hold when nothing holds any more.
    pub release_when_clear: bool,
    #[schema(example = "06:00")]
    pub run_at: String,
    /// After a person releases an auto-hold, only a new fact holds again within this many days
    /// (0-90).
    #[schema(example = 7)]
    pub release_grace_days: i64,
    pub write_off_vat: WriteOffVatDto,
    /// Invoices older than this many years qualify for VAT relief (1-10).
    #[serde(default = "default_relief_years")]
    #[schema(example = 3)]
    pub relief_years: i64,
    pub suggested_limit: SuggestedLimitRuleDto,
}

fn default_relief_years() -> i64 {
    medina_domain::finance::vat_relief::DEFAULT_RELIEF_YEARS
}

impl CreditControlValueDto {
    /// The same shape as the domain's input.
    pub fn to_input(&self) -> Result<CreditControlInput, serde_json::Error> {
        serde_json::from_value(serde_json::to_value(self)?)
    }

    pub fn from_input(input: &CreditControlInput) -> Result<Self, serde_json::Error> {
        serde_json::from_value(serde_json::to_value(input)?)
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreditControlProposalDto {
    #[serde(flatten)]
    pub proposal: ProposalFieldsDto,
    pub value: CreditControlValueDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreditControlSettingsDto {
    /// The approved version in force; `null` until one is approved (the rules do not run).
    pub effective: Option<CreditControlProposalDto>,
    /// The draft or submitted proposal, if any (at most one at a time).
    pub pending: Vec<CreditControlProposalDto>,
    /// The product owner's sample defaults, to prefill the first proposal.
    pub sample: CreditControlValueDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreditControlProposalPage {
    /// Newest first.
    pub items: Vec<CreditControlProposalDto>,
    pub next_before: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreditControlProposalRequest {
    pub value: CreditControlValueDto,
    /// Why, 1-1000 characters (required).
    #[schema(example = "Director's thresholds for go-live")]
    pub comment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreditControlProposalPatch {
    /// The `version` you last read.
    pub expected_version: i32,
    pub value: Option<CreditControlValueDto>,
    pub comment: Option<String>,
}

// ---------- branch payment accounts (plan `finance-revision` F1) ----------

/// One branch's M-Pesa till or Gulf account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PaymentAccountValueDto {
    pub branch_id: Uuid,
    /// `mpesa_till` or `gulf_bank`.
    #[schema(example = "mpesa_till")]
    pub kind: String,
    /// The name staff see.
    #[schema(example = "Nakuru till")]
    pub label: String,
    /// The till number (5-7 digits) or the bank account number (6-20 digits); a value starting
    /// `DEMO` cannot receive money.
    #[schema(example = "DEMO-TILL-NAKURU")]
    pub number: String,
    /// The paybill a bank account is paid through (`985050` for Gulf); none for a till.
    #[serde(default)]
    pub paybill: Option<String>,
    pub active: bool,
    /// The first day it takes payments.
    #[schema(example = "2026-12-24")]
    pub start_date: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PaymentAccountsValueDto {
    pub accounts: Vec<PaymentAccountValueDto>,
}

impl PaymentAccountsValueDto {
    /// The same shape as the domain's input.
    pub fn to_input(&self) -> Result<PaymentAccountsInput, serde_json::Error> {
        serde_json::from_value(serde_json::to_value(self)?)
    }

    pub fn from_input(input: &PaymentAccountsInput) -> Result<Self, serde_json::Error> {
        serde_json::from_value(serde_json::to_value(input)?)
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PaymentAccountsProposalDto {
    #[serde(flatten)]
    pub proposal: ProposalFieldsDto,
    pub value: PaymentAccountsValueDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PaymentAccountsSettingsDto {
    /// The approved version in force; `null` until one is approved (no branch then takes
    /// M-Pesa or bank payments).
    pub effective: Option<PaymentAccountsProposalDto>,
    /// The draft or submitted proposal, if any (at most one at a time).
    pub pending: Vec<PaymentAccountsProposalDto>,
    /// A first proposal: a demo till and Gulf account for each active branch, except
    /// Nairobi's Gulf account `0900364801` under paybill `985050`.
    pub sample: PaymentAccountsValueDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PaymentAccountsProposalPage {
    /// Newest first.
    pub items: Vec<PaymentAccountsProposalDto>,
    pub next_before: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PaymentAccountsProposalRequest {
    pub value: PaymentAccountsValueDto,
    /// Why, 1-1000 characters (required).
    #[schema(example = "Nakuru's new till from Safaricom")]
    pub comment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PaymentAccountsProposalPatch {
    /// The `version` you last read.
    pub expected_version: i32,
    pub value: Option<PaymentAccountsValueDto>,
    pub comment: Option<String>,
}

/// A branch's account as counter staff see it.
#[derive(Debug, Serialize, ToSchema)]
pub struct BranchPaymentAccountDto {
    #[schema(example = "gulf_bank")]
    pub kind: String,
    pub label: String,
    pub number: String,
    pub paybill: Option<String>,
    pub active: bool,
    pub start_date: String,
    /// A demo value: it cannot receive money.
    pub demo: bool,
    /// What the customer enters.
    #[schema(example = "Paybill 985050, account 0900364801")]
    pub instructions: String,
}

impl From<&medina_domain::finance::payment_accounts::PaymentAccount> for BranchPaymentAccountDto {
    fn from(a: &medina_domain::finance::payment_accounts::PaymentAccount) -> Self {
        Self {
            kind: a.kind.as_str().to_owned(),
            label: a.label.clone(),
            number: a.number.clone(),
            paybill: a.paybill.clone(),
            active: a.active,
            start_date: format!(
                "{:04}-{:02}-{:02}",
                a.start_date.year(),
                u8::from(a.start_date.month()),
                a.start_date.day()
            ),
            demo: a.is_demo(),
            instructions: a.instructions(),
        }
    }
}
