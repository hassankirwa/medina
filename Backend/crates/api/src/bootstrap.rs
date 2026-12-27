use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderName, Request, StatusCode};
use axum::routing::{delete, get, patch, post, put};
use medina_application::ports::mail::Mailer;
use medina_infrastructure::oidc::JwtVerifier;
use medina_infrastructure::postgres::PgDirectory;
use medina_infrastructure::postgres::readiness::PgReadiness;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::Level;

use crate::{errors, openapi, routes};

pub const REQUEST_ID_HEADER: &str = "x-request-id";

#[derive(Clone)]
pub struct AppState {
    pub readiness: PgReadiness,
    /// Verifies Keycloak access tokens.
    pub verifier: JwtVerifier,
    /// Organization, identity, audit and catalogue stores.
    pub directory: PgDirectory,
    /// Sends email (SMTP, or disabled when no mail server is configured).
    pub mailer: Arc<dyn Mailer>,
}

/// JSON bodies above this size are rejected (413). Import files have their own limit.
const MAX_BODY_BYTES: usize = 256 * 1024;

fn api_v1() -> Router<AppState> {
    use routes::{
        audit, balance_holds, bins, branches, catalogue, collections, compliance, counts, credit,
        credit_notes, customer_hub, customer_imports, customer_payments, customers, daily_close,
        delivery_runs, finance, finance_settings, goods_receipts, imports, invoices, me, month_end,
        opening_invoices, payables, payment_accounts, payment_checker, payment_on_delivery,
        payment_runs, pick_lists, price_agreements, prices, pricing, products, purchase_orders,
        put_away, receivables, receiving_qa, refunds, sales_orders, scanning, search,
        statement_runs, statements, stock, supplier_bills, suppliers, take_payment, tasks,
        telesales, transfers, users, vat_classes, vat_relief, warehouse, write_offs,
    };
    Router::new()
        .route("/me", get(me::me))
        .route("/me/branches", get(me::my_branches))
        .route("/me/working-branch", put(me::select_working_branch))
        .route("/my-tasks", get(tasks::list))
        .route("/me/sign-out", post(me::sign_out))
        .route("/branches", get(branches::list).post(branches::create))
        .route(
            "/branches/{branch_id}",
            get(branches::get).patch(branches::update),
        )
        .route(
            "/branches/{branch_id}/locations",
            get(branches::list_locations).post(branches::create_location),
        )
        .route("/branches/{branch_id}/stock/balances", get(stock::balances))
        .route("/branches/{branch_id}/stock/postings", get(stock::postings))
        .route(
            "/branches/{branch_id}/stock/reconciliation",
            get(stock::reconciliation),
        )
        .route(
            "/branches/{branch_id}/stock/adjustments",
            post(stock::adjust),
        )
        .route("/stock/postings/{posting_id}", get(stock::posting))
        .route("/inventory/overview", get(stock::inventory_overview))
        .route("/stock/batches", get(products::batches))
        .route(
            "/product-categories",
            get(products::list_categories).post(products::create_category),
        )
        .route("/products", get(products::list))
        .route("/products/overview", get(products::overview))
        .route(
            "/products/{product_id}/profile",
            get(products::get_profile).put(products::update_profile),
        )
        .route("/skus/{sku_id}/stock", get(products::sku_stock))
        .route("/skus/{sku_id}/cost", get(pricing::sku_cost))
        .route(
            "/skus/{sku_id}/cost/history",
            get(pricing::sku_cost_history),
        )
        .route("/skus/{sku_id}/prices", get(prices::sku_prices))
        .route("/skus/{sku_id}/prices/history", get(prices::price_history))
        .route("/skus/{sku_id}/branch-prices", get(prices::branch_prices))
        .route("/price-lists", get(prices::price_list))
        .route("/price-lists/export", get(prices::export_price_list))
        .route("/price-lists/template", get(prices::price_import_template))
        .route(
            "/price-lists/import/check",
            post(prices::check_price_import).layer(DefaultBodyLimit::max(
                medina_application::price_import::MAX_IMPORT_BYTES,
            )),
        )
        .route("/price-changes", get(prices::list).post(prices::create))
        .route("/price-changes/import", post(prices::create_imported))
        .route(
            "/price-changes/{price_change_id}",
            get(prices::get).patch(prices::update),
        )
        .route(
            "/price-changes/{price_change_id}/{step}",
            post(prices::step),
        )
        .route(
            "/price-agreements",
            get(price_agreements::list).post(price_agreements::create),
        )
        .route(
            "/price-agreements/{agreement_id}",
            get(price_agreements::get),
        )
        .route(
            "/price-agreements/{agreement_id}/changes",
            post(price_agreements::amend),
        )
        .route(
            "/customers/{customer_id}/prices",
            get(price_agreements::customer_prices),
        )
        .route("/settings/pricing", get(pricing::get_settings))
        .route("/settings/pricing/history", get(pricing::history))
        .route("/settings/pricing/proposals", post(pricing::propose))
        .route(
            "/settings/pricing/proposals/{proposal_id}",
            get(pricing::get_proposal).patch(pricing::update_proposal),
        )
        .route(
            "/settings/pricing/proposals/{proposal_id}/{step}",
            post(pricing::step),
        )
        .route(
            "/settings/finance-accounts",
            get(finance_settings::get_accounts),
        )
        .route(
            "/settings/finance-accounts/history",
            get(finance_settings::accounts_history),
        )
        .route(
            "/settings/finance-accounts/proposals",
            post(finance_settings::propose_accounts),
        )
        .route(
            "/settings/finance-accounts/proposals/{proposal_id}",
            get(finance_settings::get_accounts_proposal)
                .patch(finance_settings::update_accounts_proposal),
        )
        .route(
            "/settings/finance-accounts/proposals/{proposal_id}/{step}",
            post(finance_settings::step_accounts),
        )
        .route("/settings/finance-tax", get(finance_settings::get_tax))
        .route(
            "/settings/finance-tax/history",
            get(finance_settings::tax_history),
        )
        .route(
            "/settings/finance-tax/proposals",
            post(finance_settings::propose_tax),
        )
        .route(
            "/settings/finance-tax/proposals/{proposal_id}",
            get(finance_settings::get_tax_proposal).patch(finance_settings::update_tax_proposal),
        )
        .route(
            "/settings/finance-tax/proposals/{proposal_id}/{step}",
            post(finance_settings::step_tax),
        )
        .route(
            "/settings/finance-invoicing",
            get(finance_settings::get_invoicing),
        )
        .route(
            "/settings/finance-invoicing/history",
            get(finance_settings::invoicing_history),
        )
        .route(
            "/settings/finance-invoicing/proposals",
            post(finance_settings::propose_invoicing),
        )
        .route(
            "/settings/finance-invoicing/proposals/{proposal_id}",
            get(finance_settings::get_invoicing_proposal)
                .patch(finance_settings::update_invoicing_proposal),
        )
        .route(
            "/settings/finance-invoicing/proposals/{proposal_id}/{step}",
            post(finance_settings::step_invoicing),
        )
        .route(
            "/settings/organization-documents",
            get(finance_settings::get_documents),
        )
        .route(
            "/settings/organization-documents/history",
            get(finance_settings::documents_history),
        )
        .route(
            "/settings/organization-documents/proposals",
            post(finance_settings::propose_documents).layer(DefaultBodyLimit::max(
                medina_domain::organization::documents::MAX_PROPOSAL_BODY_BYTES,
            )),
        )
        .route(
            "/settings/organization-documents/proposals/{proposal_id}",
            get(finance_settings::get_documents_proposal).merge(
                patch(finance_settings::update_documents_proposal).layer(DefaultBodyLimit::max(
                    medina_domain::organization::documents::MAX_PROPOSAL_BODY_BYTES,
                )),
            ),
        )
        .route(
            "/settings/organization-documents/proposals/{proposal_id}/{step}",
            post(finance_settings::step_documents),
        )
        .route(
            "/settings/finance-credit-control",
            get(finance_settings::get_credit_control),
        )
        .route(
            "/settings/finance-credit-control/history",
            get(finance_settings::credit_control_history),
        )
        .route(
            "/settings/finance-credit-control/proposals",
            post(finance_settings::propose_credit_control),
        )
        .route(
            "/settings/finance-credit-control/proposals/{proposal_id}",
            get(finance_settings::get_credit_control_proposal)
                .patch(finance_settings::update_credit_control_proposal),
        )
        .route(
            "/settings/finance-credit-control/proposals/{proposal_id}/{step}",
            post(finance_settings::step_credit_control),
        )
        .route("/branches/{branch_id}/zones", get(bins::zones))
        .route("/branches/{branch_id}/bins", get(bins::list))
        .route("/branches/{branch_id}/bins/generate", post(bins::generate))
        .route("/branches/{branch_id}/bins/labels", get(bins::bin_labels))
        .route(
            "/branches/{branch_id}/bins/aisle-signs",
            get(bins::aisle_signs),
        )
        .route("/warehouse/bin-layouts/hq", get(bins::hq_layout))
        .route("/locations/lookup", get(bins::lookup))
        .route("/locations/{location_id}/active", patch(bins::set_active))
        .route("/locations/{location_id}/aliases", post(bins::add_alias))
        .route(
            "/branches/{branch_id}/put-away",
            get(put_away::waiting).post(put_away::put),
        )
        .route(
            "/branches/{branch_id}/put-away/suggestions",
            post(put_away::suggest),
        )
        .route(
            "/branches/{branch_id}/pick-bin-settings",
            get(put_away::settings),
        )
        .route(
            "/branches/{branch_id}/pick-bin-settings/{location_id}",
            put(put_away::set_setting),
        )
        .route(
            "/branches/{branch_id}/warehouse-tasks",
            get(put_away::tasks),
        )
        .route("/warehouse-tasks/{task_id}", get(put_away::task))
        .route("/warehouse-tasks/{task_id}/take", post(put_away::take))
        .route("/warehouse-tasks/{task_id}/place", post(put_away::place))
        .route("/warehouse-tasks/{task_id}/cancel", post(put_away::cancel))
        .route(
            "/compliance/labels/{label_id}/pdf",
            get(bins::issued_label_pdf),
        )
        .route(
            "/products/{product_id}/handling",
            get(scanning::get_handling).put(scanning::write_handling),
        )
        .route(
            "/skus/{sku_id}/pack-levels",
            get(scanning::get_pack_levels).put(scanning::write_pack_levels),
        )
        .route("/warehouse/product-gaps", get(scanning::gaps))
        .route("/scans", post(scanning::scan))
        .route("/branches/{branch_id}/scans", get(scanning::recent))
        .route(
            "/payment-checker/devices",
            get(payment_checker::list_devices).post(payment_checker::propose_device),
        )
        .route(
            "/payment-checker/devices/{device_id}/approve",
            post(payment_checker::approve_device),
        )
        .route(
            "/payment-checker/devices/{device_id}/cancel",
            post(payment_checker::cancel_device),
        )
        .route(
            "/payment-checker/senders",
            get(payment_checker::list_senders).put(payment_checker::write_sender),
        )
        .route(
            "/payment-checker/patterns",
            get(payment_checker::list_patterns).post(payment_checker::create_pattern),
        )
        .route(
            "/payment-checker/patterns/{pattern_id}",
            put(payment_checker::update_pattern),
        )
        .route("/payment-checker/unread", get(payment_checker::list_unread))
        .route(
            "/payment-checker/unread/{message_id}/resolve",
            post(payment_checker::resolve_unread),
        )
        .route(
            "/payment-checker/stopped-sellers",
            get(payment_checker::stopped_sellers),
        )
        .route(
            "/payment-checker/stopped-sellers/clear",
            post(payment_checker::clear_stop),
        )
        .route(
            "/payment-checker/phone/pair",
            post(payment_checker::pair_phone),
        )
        .route(
            "/payment-checker/phone/heartbeat",
            post(payment_checker::heartbeat),
        )
        .route(
            "/payment-checker/phone/messages",
            post(payment_checker::phone_messages),
        )
        .route("/payment-receipts", get(payment_checker::list_receipts))
        .route(
            "/payment-receipts/check-code",
            post(payment_checker::check_code),
        )
        .route(
            "/customers/{customer_id}/money",
            get(payment_checker::customer_money),
        )
        .route(
            "/sales-orders/{order_id}/balance",
            get(balance_holds::order_balance),
        )
        .route(
            "/sales-orders/{order_id}/balance-holds",
            post(balance_holds::use_on_order),
        )
        .route("/balance-holds", get(balance_holds::list))
        .route(
            "/balance-holds/other-branch-report",
            get(balance_holds::cross_branch_report),
        )
        .route("/balance-holds/{hold_id}", get(balance_holds::get))
        .route(
            "/balance-holds/{hold_id}/confirm",
            post(balance_holds::confirm),
        )
        .route(
            "/balance-holds/{hold_id}/release",
            post(balance_holds::release),
        )
        .route(
            "/finance/invoices/{invoice_id}/use-balance",
            post(balance_holds::use_on_invoice),
        )
        .route(
            "/customer-payments/{payment_id}/hand-check",
            post(payment_checker::hand_check),
        )
        .route(
            "/settings/branch-payment-accounts",
            get(payment_accounts::list_accounts),
        )
        .route(
            "/settings/branch-payment-accounts/history",
            get(payment_accounts::history),
        )
        .route(
            "/settings/branch-payment-accounts/{branch_id}/{kind}",
            patch(payment_accounts::update_account),
        )
        .route(
            "/finance/payment-accounts",
            get(payment_accounts::branch_accounts),
        )
        .route(
            "/finance/vat-classes",
            get(vat_classes::list).post(vat_classes::propose),
        )
        .route(
            "/finance/vat-classes/unclassified",
            get(vat_classes::unclassified),
        )
        .route(
            "/finance/vat-classes/{id}/decision",
            post(vat_classes::decide),
        )
        .route(
            "/finance/reports/sales-by-vat-class",
            get(vat_classes::sales_by_class),
        )
        .route(
            "/sales-orders/{order_id}/take-payment",
            post(take_payment::take),
        )
        .route(
            "/sales-orders/{order_id}/payment-takings",
            get(take_payment::for_order),
        )
        .route("/payment-takings/{id}/undo", post(take_payment::undo))
        .route(
            "/sales-orders/{order_id}/payment",
            get(payment_on_delivery::order_payment),
        )
        .route(
            "/sales-orders/{order_id}/payment-releases",
            post(payment_on_delivery::release),
        )
        .route("/payments/waiting", get(payment_on_delivery::waiting))
        .route(
            "/payments/waiting/{receipt_id}/confirm",
            post(payment_on_delivery::confirm_waiting),
        )
        .route(
            "/delivery-runs/{run_id}/driver-link",
            post(payment_on_delivery::create_link),
        )
        .route(
            "/delivery-runs/{run_id}/driver-link/cancel",
            post(payment_on_delivery::cancel_link),
        )
        .route("/driver-runs/{token}", get(payment_on_delivery::driver_run))
        .route(
            "/delivery-runs/{run_id}/cash",
            get(payment_on_delivery::run_cash),
        )
        .route("/finance/day", get(payment_on_delivery::finance_day))
        .route("/finance/branch-days/day", get(daily_close::day))
        .route(
            "/finance/branch-days",
            get(daily_close::days).post(daily_close::count),
        )
        .route("/finance/branch-days/{id}/notes", post(daily_close::note))
        .route("/finance/branch-days/{id}/close", post(daily_close::close))
        .route(
            "/finance/branch-days/{id}/reopen",
            post(daily_close::reopen),
        )
        .route("/finance/reconciliation", get(daily_close::reconciliation))
        .route(
            "/finance/reconciliation/explanations",
            post(daily_close::explain),
        )
        .route(
            "/finance/statement-balances",
            get(daily_close::balances).post(daily_close::record_balance),
        )
        .route("/finance/bankings", post(daily_close::bank_cash))
        .route(
            "/finance/money-transfers",
            get(daily_close::transfers).post(daily_close::transfer),
        )
        .route(
            "/finance/money-transfers/{id}/match",
            post(daily_close::match_line),
        )
        .route(
            "/finance/money-transfers/{id}/unmatch",
            post(daily_close::unmatch_line),
        )
        .route(
            "/finance/money-transfers/{id}/cancel",
            post(daily_close::cancel),
        )
        .route("/finance/refunds", get(refunds::list).post(refunds::create))
        .route("/finance/refunds/options", get(refunds::options))
        .route("/finance/refunds/{id}", get(refunds::get_one))
        .route("/finance/refunds/{id}/prepare", post(refunds::prepare))
        .route("/finance/refunds/{id}/approve", post(refunds::approve))
        .route("/finance/refunds/{id}/reject", post(refunds::reject))
        .route("/finance/refunds/{id}/withdraw", post(refunds::withdraw))
        .route("/finance/refunds/{id}/send", post(refunds::send))
        .route("/finance/refunds/{id}/return", post(refunds::give_back))
        .route("/finance/refunds/{id}/match", post(refunds::match_line))
        .route("/finance/refunds/{id}/unmatch", post(refunds::unmatch_line))
        .route(
            "/customers/{customer_id}/refund-accounts",
            get(refunds::accounts).post(refunds::add_account),
        )
        .route(
            "/finance/refund-accounts/{id}/check",
            post(refunds::check_account),
        )
        .route(
            "/finance/refund-accounts/{id}/retire",
            post(refunds::retire_account),
        )
        .route(
            "/organization/document-details",
            get(finance_settings::document_details),
        )
        .route(
            "/finance/write-offs",
            get(write_offs::list).post(write_offs::create),
        )
        .route(
            "/finance/write-offs/{write_off_id}",
            get(write_offs::get_one),
        )
        .route(
            "/finance/write-offs/{write_off_id}/evidence",
            post(write_offs::upload_evidence).layer(DefaultBodyLimit::max(
                medina_domain::sales::customers::MAX_DOCUMENT_BYTES,
            )),
        )
        .route(
            "/finance/write-offs/{write_off_id}/evidence/{evidence_id}",
            get(write_offs::download_evidence),
        )
        .route(
            "/finance/write-offs/{write_off_id}/vat-relief",
            post(vat_relief::request),
        )
        .route(
            "/finance/write-offs/{write_off_id}/{step}",
            post(write_offs::step),
        )
        .route("/compliance/status", get(compliance::status))
        .route(
            "/compliance/settings",
            get(compliance::get_settings).patch(compliance::update_settings),
        )
        .route("/compliance/sites", get(compliance::list_sites))
        .route(
            "/compliance/sites/{branch_id}",
            get(compliance::get_site).patch(compliance::update_site),
        )
        .route(
            "/compliance/sites/{branch_id}/features/{flag}",
            put(compliance::set_feature),
        )
        .route("/compliance/history", get(compliance::history))
        .route(
            "/compliance/labels",
            get(compliance::list_labels).post(compliance::issue_label),
        )
        .route("/compliance/labels/{label_id}", get(compliance::get_label))
        .route(
            "/compliance/go-live",
            get(compliance::go_live_checklist).post(compliance::request_go_live),
        )
        .route(
            "/compliance/go-live/{request_id}/{step}",
            post(compliance::step_go_live),
        )
        .route("/gs1/parse", post(compliance::parse_gs1))
        .route("/finance/vat-relief/{claim_id}", get(vat_relief::get_one))
        .route(
            "/finance/vat-relief/{claim_id}/{step}",
            post(vat_relief::step),
        )
        .route(
            "/finance/credit-notes",
            get(credit_notes::list_notes).post(credit_notes::create_note),
        )
        .route(
            "/finance/credit-notes/{credit_note_id}",
            get(credit_notes::get_note).patch(credit_notes::update_note),
        )
        .route(
            "/finance/credit-notes/{credit_note_id}/{step}",
            post(credit_notes::step_note),
        )
        .route("/finance/invoices", get(invoices::list_invoices))
        .route(
            "/finance/invoices/ready-to-invoice",
            get(invoices::ready_to_invoice),
        )
        .route("/finance/invoices/generate", post(invoices::generate))
        .route("/finance/invoices/issue", post(invoices::issue_many))
        .route("/finance/invoices/{invoice_id}", get(invoices::get_invoice))
        .route(
            "/finance/invoices/{invoice_id}/issue",
            post(invoices::issue),
        )
        .route(
            "/finance/invoices/{invoice_id}/cancel",
            post(invoices::cancel),
        )
        .route("/finance/invoices/{invoice_id}/pdf", get(invoices::pdf))
        .route(
            "/finance/bills",
            get(supplier_bills::list_bills).post(supplier_bills::create_bill),
        )
        .route(
            "/finance/bills/unbilled-receipts",
            get(supplier_bills::unbilled_receipts),
        )
        .route(
            "/finance/bills/{bill_id}",
            get(supplier_bills::get_bill).patch(supplier_bills::update_bill),
        )
        .route(
            "/finance/bills/{bill_id}/{step}",
            post(supplier_bills::step_bill),
        )
        .route("/finance/payables/ageing", get(payables::ageing))
        .route("/finance/receivables/ageing", get(receivables::ageing))
        .route(
            "/finance/statement-runs",
            get(statement_runs::list).post(statement_runs::create),
        )
        .route("/finance/statement-runs/{run_id}", get(statement_runs::get))
        .route(
            "/finance/statement-runs/{run_id}/statements",
            get(statement_runs::statements),
        )
        .route(
            "/finance/statement-runs/{run_id}/customers/{customer_id}/sent",
            post(statement_runs::mark_sent),
        )
        .route(
            "/finance/receivables/customers/{customer_id}/statement",
            get(receivables::statement),
        )
        .route(
            "/finance/receivables/customers/{customer_id}/credit-profile",
            get(collections::credit_profile),
        )
        .route("/finance/collections", get(collections::worklist))
        .route("/finance/collectors", get(collections::list_collectors))
        .route(
            "/finance/collections/customers/{customer_id}/assignee",
            put(collections::assign),
        )
        .route(
            "/finance/collections/customers/{customer_id}/promises",
            get(collections::list_promises).post(collections::record_promise),
        )
        .route(
            "/finance/collections/customers/{customer_id}/notes",
            get(collections::list_notes).post(collections::add_note),
        )
        .route(
            "/finance/payables/suppliers/{supplier_id}/statement-check",
            get(payables::statement_check),
        )
        .route(
            "/finance/payment-runs",
            get(payment_runs::list_runs).post(payment_runs::create_run),
        )
        .route(
            "/finance/payment-runs/payable-bills",
            get(payment_runs::payable_bills),
        )
        .route("/finance/payment-runs/{run_id}", get(payment_runs::get_run))
        .route(
            "/finance/payment-runs/{run_id}/suppliers/{supplier_id}/remittance",
            get(payment_runs::remittance),
        )
        .route(
            "/finance/payment-runs/{run_id}/{step}",
            post(payment_runs::step_run),
        )
        .route(
            "/finance/payments",
            get(customer_payments::list_payments).post(customer_payments::record_payment),
        )
        .route(
            "/finance/payments/by-reference",
            get(customer_payments::by_reference),
        )
        .route(
            "/finance/payments/{payment_id}",
            get(customer_payments::get_payment),
        )
        .route(
            "/finance/payments/{payment_id}/reallocate",
            post(customer_payments::reallocate),
        )
        .route(
            "/finance/payments/{payment_id}/reverse",
            post(customer_payments::reverse),
        )
        .route(
            "/finance/customers/{customer_id}/open-invoices",
            get(customer_payments::open_invoices),
        )
        .route(
            "/finance/opening-imports",
            get(opening_invoices::list_imports).post(opening_invoices::check_import),
        )
        .route(
            "/finance/opening-imports/template",
            get(opening_invoices::template),
        )
        .route(
            "/finance/opening-imports/{import_id}",
            get(opening_invoices::get_import),
        )
        .route(
            "/finance/opening-imports/{import_id}/{step}",
            post(opening_invoices::step_import),
        )
        .route(
            "/finance/statement-imports",
            get(statements::list_imports)
                .post(statements::import_statement)
                .layer(DefaultBodyLimit::max(
                    medina_application::price_import::MAX_IMPORT_BYTES,
                )),
        )
        .route(
            "/finance/statement-imports/{import_id}",
            get(statements::get_import),
        )
        .route("/finance/statement-lines", get(statements::list_lines))
        .route(
            "/finance/statement-lines/{line_id}",
            get(statements::get_line),
        )
        .route(
            "/finance/statement-lines/{line_id}/match",
            post(statements::match_line),
        )
        .route(
            "/finance/statement-lines/{line_id}/split",
            post(statements::split_line),
        )
        .route(
            "/finance/statement-lines/{line_id}/bounce",
            post(statements::bounce_line),
        )
        .route(
            "/finance/statement-lines/{line_id}/set-aside",
            post(statements::set_aside),
        )
        .route("/finance/cheques", get(statements::list_cheques))
        .route(
            "/finance/cheques/{payment_id}/{step}",
            post(statements::step_cheque),
        )
        .route("/finance/periods", get(month_end::list_periods))
        .route("/finance/periods/{month}", get(month_end::get_period))
        .route(
            "/finance/periods/{month}/summary",
            get(month_end::journal_summary),
        )
        .route(
            "/finance/periods/{month}/exports",
            get(month_end::list_exports).post(month_end::export_journals),
        )
        .route(
            "/finance/periods/{month}/{step}",
            post(month_end::step_period),
        )
        .route(
            "/finance/adjustments",
            get(month_end::list_adjustments).post(month_end::create_adjustment),
        )
        .route(
            "/finance/adjustments/{adjustment_id}",
            get(month_end::get_adjustment),
        )
        .route(
            "/finance/adjustments/{adjustment_id}/{step}",
            post(month_end::step_adjustment),
        )
        .route("/skus/{sku_id}/movements", get(products::movements))
        .route(
            "/skus/{sku_id}/reorder-rules/{branch_id}",
            put(products::set_rule).delete(products::remove_rule),
        )
        .route("/stock/postings/{posting_id}/reverse", post(stock::reverse))
        .route("/customers", get(customers::list).post(customers::create))
        .route("/customers/duplicates", post(customers::duplicates))
        .route("/customers/credit", get(credit::credit_control))
        .route("/finance/entries", get(finance::list_entries))
        .route("/finance/entries/{entry_id}", get(finance::get_entry))
        .route(
            "/finance/entries/{entry_id}/reverse",
            post(finance::reverse_entry),
        )
        .route("/finance/accounts", get(finance::list_accounts))
        .route("/finance/journals", get(finance::list_journals))
        .route(
            "/customers/{customer_id}/credit-limit-requests",
            post(credit::request_limit),
        )
        .route(
            "/customers/{customer_id}/balances",
            get(credit::list_balances).post(credit::record_balance),
        )
        .route("/credit-limit-requests", get(credit::list_limit_requests))
        .route(
            "/credit-limit-requests/{request_id}",
            get(credit::get_limit_request),
        )
        .route(
            "/credit-limit-requests/{request_id}/approve",
            post(credit::approve_limit),
        )
        .route(
            "/credit-limit-requests/{request_id}/reject",
            post(credit::reject_limit),
        )
        .route(
            "/credit-limit-requests/{request_id}/withdraw",
            post(credit::withdraw_limit),
        )
        .route(
            "/balance-uploads",
            get(credit::list_uploads)
                .post(credit::check_upload)
                .layer(DefaultBodyLimit::max(
                    medina_application::price_import::MAX_IMPORT_BYTES,
                )),
        )
        .route("/balance-uploads/template", get(credit::upload_template))
        .route("/balance-uploads/{upload_id}", get(credit::get_upload))
        .route(
            "/balance-uploads/{upload_id}/apply",
            post(credit::apply_upload),
        )
        .route(
            "/customer-imports/{import_id}/limit-requests",
            post(credit::raise_import_limits),
        )
        .route(
            "/customers/{customer_id}",
            get(customers::get).put(customers::update),
        )
        .route(
            "/customers/{customer_id}/status",
            post(customers::set_status),
        )
        .route("/customers/{customer_id}/history", get(customers::history))
        .route(
            "/customers/{customer_id}/contacts",
            post(customers::add_contact),
        )
        .route(
            "/customers/{customer_id}/summary",
            get(customer_hub::summary),
        )
        .route(
            "/customers/{customer_id}/documents",
            get(customer_hub::list_documents)
                .post(customer_hub::upload_document)
                .layer(DefaultBodyLimit::max(
                    medina_domain::sales::customers::MAX_DOCUMENT_BYTES,
                )),
        )
        .route(
            "/customers/{customer_id}/documents/{document_id}",
            delete(customer_hub::remove_document),
        )
        .route(
            "/customers/{customer_id}/documents/{document_id}/content",
            get(customer_hub::download_document),
        )
        .route(
            "/customers/{customer_id}/contacts/{contact_id}",
            put(customers::update_contact).delete(customers::remove_contact),
        )
        .route("/delivery-routes", get(customers::routes))
        .route(
            "/customer-imports",
            get(customer_imports::list)
                .post(customer_imports::check)
                .layer(DefaultBodyLimit::max(
                    medina_application::price_import::MAX_IMPORT_BYTES,
                )),
        )
        .route(
            "/customer-imports/template",
            get(customer_imports::template),
        )
        .route("/customer-imports/{import_id}", get(customer_imports::get))
        .route(
            "/customer-imports/{import_id}/apply",
            post(customer_imports::apply),
        )
        .route("/suppliers", get(suppliers::list).post(suppliers::create))
        .route(
            "/suppliers/{supplier_id}",
            get(suppliers::get).patch(suppliers::update),
        )
        .route("/supplier-items", get(suppliers::search_items))
        .route(
            "/suppliers/{supplier_id}/items",
            get(suppliers::list_items).post(suppliers::create_item),
        )
        .route(
            "/suppliers/{supplier_id}/items/{item_id}",
            axum::routing::patch(suppliers::update_item),
        )
        .route(
            "/purchase-orders",
            get(purchase_orders::list).post(purchase_orders::create),
        )
        .route(
            "/purchase-orders/{order_id}",
            get(purchase_orders::get).patch(purchase_orders::update),
        )
        .route(
            "/purchase-orders/{order_id}/document",
            get(purchase_orders::document),
        )
        .route("/purchase-orders/{order_id}/pdf", get(purchase_orders::pdf))
        .route(
            "/purchase-orders/{order_id}/email-draft",
            get(purchase_orders::email_draft),
        )
        // Static segments win over `{step}`.
        .route(
            "/purchase-orders/{order_id}/emails",
            get(purchase_orders::emails).post(purchase_orders::send_email),
        )
        .route(
            "/purchase-orders/{order_id}/{step}",
            post(purchase_orders::step),
        )
        .route(
            "/goods-receipts",
            get(goods_receipts::list).post(goods_receipts::create),
        )
        .route(
            "/goods-receipts/{receipt_id}",
            get(goods_receipts::get).patch(goods_receipts::update),
        )
        .route(
            "/goods-receipts/{receipt_id}/post",
            post(goods_receipts::post),
        )
        .route(
            "/goods-receipts/{receipt_id}/decisions",
            get(goods_receipts::decisions),
        )
        .route(
            "/goods-receipts/{receipt_id}/lines/{line_no}/decisions",
            post(goods_receipts::decide),
        )
        .route(
            "/goods-receipts/{receipt_id}/scans",
            post(receiving_qa::scan),
        )
        .route(
            "/goods-receipts/{receipt_id}/receiving",
            get(receiving_qa::state),
        )
        .route(
            "/goods-receipts/{receipt_id}/witness",
            post(receiving_qa::witness),
        )
        .route(
            "/goods-receipts/{receipt_id}/quality-reviews",
            post(receiving_qa::create_review),
        )
        .route(
            "/goods-receipts/{receipt_id}/exceptions",
            post(receiving_qa::report_exception),
        )
        .route("/quality-reviews", get(receiving_qa::list_reviews))
        .route(
            "/quality-reviews/{review_id}",
            get(receiving_qa::get_review),
        )
        .route(
            "/quality-reviews/{review_id}/confirm",
            post(receiving_qa::confirm_review),
        )
        .route(
            "/quality-reviews/{review_id}/refuse",
            post(receiving_qa::refuse_review),
        )
        .route(
            "/quality-reviews/{review_id}/withdraw",
            post(receiving_qa::withdraw_review),
        )
        .route("/quality-queue", get(receiving_qa::queue))
        .route("/receiving-exceptions", get(receiving_qa::list_exceptions))
        .route(
            "/receiving-exceptions/{exception_id}/resolve",
            post(receiving_qa::resolve_exception),
        )
        .route(
            "/sales-orders",
            get(sales_orders::list).post(sales_orders::create),
        )
        .route("/sales-orders/backorders", get(sales_orders::backorders))
        .route(
            "/sales-orders/{order_id}",
            get(sales_orders::get).put(sales_orders::replace),
        )
        .route(
            "/sales-orders/{order_id}/confirm",
            post(sales_orders::confirm),
        )
        .route(
            "/sales-orders/{order_id}/exceptions/{exception_id}/decision",
            post(sales_orders::decide),
        )
        .route(
            "/sales-orders/{order_id}/cancel",
            post(sales_orders::cancel),
        )
        .route(
            "/sales-orders/{order_id}/extend-hold",
            post(sales_orders::extend_hold),
        )
        .route(
            "/sales-orders/{order_id}/lines/{line_no}/allocate",
            post(sales_orders::allocate),
        )
        .route(
            "/sales-orders/{order_id}/delivery",
            post(sales_orders::change_delivery),
        )
        .route(
            "/sales-orders/{order_id}/attachments",
            post(sales_orders::upload_attachment).layer(DefaultBodyLimit::max(
                medina_domain::sales::orders::MAX_ATTACHMENT_BYTES,
            )),
        )
        .route(
            "/sales-orders/{order_id}/attachments/{attachment_id}/content",
            get(sales_orders::download_attachment),
        )
        .route("/sales-orders/{order_id}/events", get(sales_orders::events))
        .route(
            "/pick-lists",
            get(pick_lists::list).post(pick_lists::create),
        )
        .route("/pick-lists/{pick_list_id}", get(pick_lists::get))
        .route(
            "/pick-lists/{pick_list_id}/lines/{line_no}/pick",
            post(pick_lists::pick),
        )
        .route(
            "/pick-lists/{pick_list_id}/lines/{line_no}/short",
            post(pick_lists::short),
        )
        .route("/warehouse/orders/{order_id}", get(warehouse::get))
        .route("/warehouse/orders/{order_id}/pack", post(warehouse::pack))
        .route(
            "/warehouse/orders/{order_id}/send-back",
            post(warehouse::send_back),
        )
        .route(
            "/warehouse/orders/{order_id}/hand-over",
            post(warehouse::hand_over),
        )
        .route(
            "/warehouse/orders/{order_id}/delivery-note",
            get(warehouse::delivery_note),
        )
        .route("/warehouse/board", get(warehouse::board))
        .route("/warehouse/ready", get(warehouse::ready))
        .route("/warehouse/to-pick", get(warehouse::to_pick))
        .route(
            "/delivery-runs",
            get(delivery_runs::list).post(delivery_runs::create),
        )
        .route(
            "/delivery-runs/{run_id}",
            get(delivery_runs::get).put(delivery_runs::replace),
        )
        .route(
            "/delivery-runs/{run_id}/dispatch",
            post(delivery_runs::dispatch),
        )
        .route(
            "/delivery-runs/{run_id}/cancel",
            post(delivery_runs::cancel),
        )
        .route(
            "/delivery-runs/{run_id}/stops/{stop_no}/outcome",
            post(delivery_runs::outcome),
        )
        .route(
            "/delivery-runs/{run_id}/stops/{stop_no}/scan",
            get(delivery_runs::get_scan)
                .put(delivery_runs::put_scan)
                .layer(DefaultBodyLimit::max(
                    medina_domain::sales::delivery::MAX_SCAN_BYTES,
                )),
        )
        .route(
            "/calls",
            get(telesales::list_calls).post(telesales::start_call),
        )
        .route("/calls/{call_id}", get(telesales::get_call))
        .route("/calls/{call_id}/end", post(telesales::end_call))
        .route(
            "/callbacks",
            get(telesales::list_callbacks).post(telesales::create_callback),
        )
        .route(
            "/callbacks/{callback_id}",
            get(telesales::get_callback).put(telesales::change_callback),
        )
        .route(
            "/callbacks/{callback_id}/start",
            post(telesales::start_callback),
        )
        .route(
            "/callbacks/{callback_id}/complete",
            post(telesales::complete_callback),
        )
        .route(
            "/callbacks/{callback_id}/cancel",
            post(telesales::cancel_callback),
        )
        .route("/telesales/desk", get(telesales::desk))
        .route("/stock-counts", get(counts::list).post(counts::start))
        .route("/stock-counts/{count_id}", get(counts::get))
        .route("/stock-counts/{count_id}/lines", post(counts::add_line))
        .route(
            "/stock-counts/{count_id}/lines/{line_id}",
            put(counts::save_line),
        )
        .route("/stock-counts/{count_id}/submit", post(counts::submit))
        .route("/stock-counts/{count_id}/recount", post(counts::recount))
        .route("/stock-counts/{count_id}/approve", post(counts::approve))
        .route("/stock-counts/{count_id}/cancel", post(counts::cancel))
        .route(
            "/stock-counts/{count_id}/lift-freeze",
            post(counts::lift_freeze),
        )
        .route("/transfers", get(transfers::list).post(transfers::create))
        .route(
            "/transfers/{transfer_id}",
            get(transfers::get).patch(transfers::update),
        )
        .route("/transfers/{transfer_id}/steps", post(transfers::step))
        .route(
            "/transfers/{transfer_id}/dispatch",
            post(transfers::dispatch),
        )
        .route("/transfers/{transfer_id}/receive", post(transfers::receive))
        .route(
            "/transfers/{transfer_id}/resolutions",
            post(transfers::resolve),
        )
        .route("/roles", get(users::roles))
        .route("/users", get(users::list).post(users::invite))
        .route("/users/{user_id}", get(users::get))
        .route("/users/{user_id}/access", put(users::set_access))
        .route("/users/{user_id}/suspend", post(users::suspend))
        .route("/users/{user_id}/reactivate", post(users::reactivate))
        .route(
            "/users/{user_id}/revoke-sessions",
            post(users::revoke_sessions),
        )
        .route("/audit-events", get(audit::list))
        // Static segments win over parameters, so this does not reach `{collection}`.
        .route(
            "/catalogue/duplicate-flags/{flag_id}/resolve",
            post(catalogue::resolve_flag),
        )
        .route("/catalogue/conversions", get(catalogue::convert))
        .route("/catalogue/search", get(search::search))
        .route(
            "/catalogue/{collection}",
            get(catalogue::list).post(catalogue::create),
        )
        .route(
            "/catalogue/{collection}/{id}",
            get(catalogue::get).put(catalogue::replace),
        )
        .route(
            "/catalogue/{collection}/{id}/duplicate-flags",
            get(catalogue::duplicate_flags),
        )
        .route(
            "/catalogue/{collection}/{id}/{step}",
            post(catalogue::review),
        )
        .route(
            "/imports",
            get(imports::list)
                .post(imports::stage)
                .layer(DefaultBodyLimit::max(
                    medina_application::imports::MAX_FILE_BYTES,
                )),
        )
        // Static segments win over `{run_id}`.
        .route(
            "/imports/form-mappings",
            get(imports::list_mappings).post(imports::propose_mapping),
        )
        .route(
            "/imports/form-mappings/{mapping_id}/{step}",
            post(imports::review_mapping),
        )
        .route("/imports/{run_id}", get(imports::get))
        .route("/imports/{run_id}/rows", get(imports::rows))
        .route("/imports/{run_id}/parse", post(imports::parse))
        .route("/imports/{run_id}/draft", post(imports::draft))
        .route("/imports/{run_id}/steps", get(imports::list_steps))
        .route("/imports/{run_id}/steps/{step_id}", get(imports::get_step))
        .route("/imports/{run_id}/{step}", post(imports::batch))
}

pub fn router(state: AppState, request_timeout: Duration) -> Router {
    let request_id = HeaderName::from_static(REQUEST_ID_HEADER);

    Router::new()
        .route("/health/live", get(routes::health::live))
        .route("/health/ready", get(routes::health::ready))
        .route("/api-docs/openapi.json", get(openapi::serve))
        .nest("/api/v1", api_v1())
        .fallback(errors::not_found)
        .with_state(state)
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        // Layers run outermost-last: request ID is assigned before tracing sees the request.
        .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, request_timeout))
        .layer(PropagateRequestIdLayer::new(request_id.clone()))
        .layer(TraceLayer::new_for_http().make_span_with(|req: &Request<_>| {
            let id = req
                .headers()
                .get(REQUEST_ID_HEADER)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("-");
            tracing::info_span!("http", method = %req.method(), path = %req.uri().path(), request_id = %id,
                user_id = tracing::field::Empty)
        }).on_response(DefaultOnResponse::new().level(Level::INFO).latency_unit(tower_http::LatencyUnit::Millis)))
        .layer(SetRequestIdLayer::new(request_id, MakeRequestUuid))
}
