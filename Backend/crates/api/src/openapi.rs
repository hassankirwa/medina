//! OpenAPI document generated from the implemented handlers and DTOs.

use axum::Json;
use utoipa::openapi::security::{Http, HttpAuthScheme, SecurityScheme};
use utoipa::{Modify, OpenApi};

use crate::errors::ErrorBody;
use crate::routes::{
    audit, balance_holds, bins, branches, catalogue, collections, compliance, counts, credit,
    credit_notes, customer_hub, customer_imports, customer_payments, customers, daily_close,
    delivery_runs, finance, finance_settings, goods_receipts, health, imports, invoices, me,
    month_end, opening_invoices, payables, payment_accounts, payment_checker, payment_on_delivery,
    payment_runs, pick_lists, price_agreements, prices, pricing, products, purchase_orders,
    put_away, receivables, receiving_qa, refunds, sales_orders, scanning, search, statement_runs,
    statements, stock, supplier_bills, suppliers, take_payment, tasks, telesales, transfers, users,
    vat_classes, vat_relief, warehouse, write_offs,
};

struct BearerAuth;

impl Modify for BearerAuth {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        let mut scheme = Http::new(HttpAuthScheme::Bearer);
        scheme.bearer_format = Some("JWT".into());
        scheme.description = Some(
            "Keycloak access token (realm `medina`, audience `medina-api`), obtained by the \
             client through the authorization-code flow with PKCE."
                .into(),
        );
        components.add_security_scheme("bearer", SecurityScheme::Http(scheme));
        let mut device = Http::new(HttpAuthScheme::Bearer);
        device.description = Some(
            "A paired payment checker phone: `Authorization: Device <token>`, the token it got \
             by pairing with the director's code."
                .into(),
        );
        components.add_security_scheme("device", SecurityScheme::Http(device));
    }
}

#[derive(OpenApi)]
#[openapi(
    info(title = "Medina Remedies API", description = "Medina operational backend."),
    paths(
        health::live, health::ready,
        me::me, me::my_branches, me::select_working_branch, me::sign_out,
        branches::list, branches::create, branches::get, branches::update,
        branches::list_locations, branches::create_location,
        users::roles, users::list, users::invite, users::get, users::set_access,
        users::suspend, users::reactivate, users::revoke_sessions,
        audit::list,
        catalogue::list, catalogue::create, catalogue::get, catalogue::replace,
        catalogue::review, catalogue::duplicate_flags, catalogue::resolve_flag,
        catalogue::convert, search::search,
        imports::stage, imports::list, imports::get, imports::rows, imports::parse,
        imports::draft, imports::batch, imports::list_steps, imports::get_step,
        imports::list_mappings, imports::propose_mapping, imports::review_mapping,
        stock::balances, stock::postings, stock::reconciliation, stock::adjust,
        stock::posting, stock::reverse, stock::inventory_overview,
        counts::list, counts::start, counts::get, counts::save_line, counts::add_line,
        counts::submit, counts::recount, counts::approve, counts::cancel, counts::lift_freeze,
        products::list_categories, products::create_category, products::list,
        products::overview, products::get_profile, products::update_profile,
        products::sku_stock, products::set_rule, products::remove_rule, products::movements,
        products::batches,
        pricing::get_settings, pricing::history, pricing::propose, pricing::get_proposal,
        pricing::update_proposal, pricing::step, pricing::sku_cost, pricing::sku_cost_history,
        prices::sku_prices, prices::price_history, prices::list, prices::create, prices::get,
        prices::update, prices::step, prices::branch_prices, prices::price_list,
        prices::export_price_list, prices::price_import_template,
        prices::check_price_import, prices::create_imported,
        price_agreements::list, price_agreements::get, price_agreements::create,
        price_agreements::amend, price_agreements::customer_prices,
        suppliers::list, suppliers::create, suppliers::get, suppliers::update,
        suppliers::list_items, suppliers::search_items, suppliers::create_item, suppliers::update_item,
        purchase_orders::list, purchase_orders::create, purchase_orders::get,
        purchase_orders::update, purchase_orders::step, purchase_orders::document,
        purchase_orders::pdf, purchase_orders::email_draft, purchase_orders::send_email,
        purchase_orders::emails,
        goods_receipts::list, goods_receipts::create, goods_receipts::get,
        goods_receipts::update, goods_receipts::post, goods_receipts::decide,
        goods_receipts::decisions,
        receiving_qa::scan, receiving_qa::state, receiving_qa::witness,
        receiving_qa::create_review, receiving_qa::list_reviews, receiving_qa::get_review,
        receiving_qa::confirm_review, receiving_qa::refuse_review, receiving_qa::withdraw_review,
        receiving_qa::queue, receiving_qa::report_exception, receiving_qa::list_exceptions,
        receiving_qa::resolve_exception,
        transfers::list, transfers::create, transfers::get, transfers::update,
        transfers::step, transfers::dispatch, transfers::receive, transfers::resolve,
        sales_orders::list, sales_orders::create, sales_orders::get, sales_orders::replace,
        sales_orders::confirm, sales_orders::decide, sales_orders::cancel,
        sales_orders::extend_hold, sales_orders::allocate, sales_orders::backorders,
        sales_orders::change_delivery, sales_orders::upload_attachment,
        sales_orders::download_attachment, sales_orders::events,
        pick_lists::list, pick_lists::create, pick_lists::get, pick_lists::pick, pick_lists::short,
        warehouse::get, warehouse::delivery_note, warehouse::pack, warehouse::send_back,
        warehouse::hand_over, warehouse::board, warehouse::ready, warehouse::to_pick,
        delivery_runs::list, delivery_runs::create, delivery_runs::get, delivery_runs::replace,
        delivery_runs::dispatch, delivery_runs::cancel, delivery_runs::outcome, delivery_runs::put_scan,
        delivery_runs::get_scan,
        telesales::list_calls, telesales::start_call, telesales::get_call, telesales::end_call,
        telesales::list_callbacks, telesales::create_callback, telesales::get_callback,
        telesales::change_callback, telesales::start_callback, telesales::complete_callback,
        telesales::cancel_callback, telesales::desk,
        customers::list, customers::create, customers::get, customers::update,
        customers::set_status, customers::history, customers::duplicates, customers::routes,
        customers::add_contact, customers::update_contact, customers::remove_contact,
        customer_hub::summary, customer_hub::list_documents, customer_hub::upload_document,
        customer_hub::download_document, customer_hub::remove_document,
        customer_imports::check, customer_imports::list, customer_imports::get,
        customer_imports::apply, customer_imports::template,
        credit::request_limit, credit::list_limit_requests, credit::get_limit_request,
        credit::approve_limit, credit::reject_limit, credit::withdraw_limit,
        credit::record_balance, credit::list_balances, credit::credit_control,
        credit::check_upload, credit::list_uploads, credit::get_upload, credit::apply_upload,
        credit::upload_template, credit::raise_import_limits,
        tasks::list,
        finance::list_entries, finance::get_entry, finance::reverse_entry,
        finance::list_accounts, finance::list_journals,
        finance_settings::get_accounts, finance_settings::accounts_history,
        finance_settings::propose_accounts, finance_settings::get_accounts_proposal,
        finance_settings::update_accounts_proposal, finance_settings::step_accounts,
        finance_settings::get_tax, finance_settings::tax_history, finance_settings::propose_tax,
        finance_settings::get_tax_proposal, finance_settings::update_tax_proposal,
        finance_settings::step_tax,
        finance_settings::get_invoicing, finance_settings::invoicing_history,
        finance_settings::propose_invoicing, finance_settings::get_invoicing_proposal,
        finance_settings::update_invoicing_proposal, finance_settings::step_invoicing,
        finance_settings::get_documents, finance_settings::documents_history,
        finance_settings::propose_documents, finance_settings::get_documents_proposal,
        finance_settings::update_documents_proposal, finance_settings::step_documents,
        finance_settings::get_credit_control, finance_settings::credit_control_history,
        finance_settings::propose_credit_control, finance_settings::get_credit_control_proposal,
        finance_settings::update_credit_control_proposal, finance_settings::step_credit_control,
        finance_settings::document_details,
        payment_accounts::list_accounts, payment_accounts::update_account,
        payment_accounts::history, payment_accounts::branch_accounts,
        vat_classes::list, vat_classes::propose, vat_classes::decide, vat_classes::unclassified,
        vat_classes::sales_by_class,
        take_payment::take, take_payment::for_order, take_payment::undo,
        payment_on_delivery::order_payment, payment_on_delivery::release,
        payment_on_delivery::waiting, payment_on_delivery::confirm_waiting,
        payment_on_delivery::create_link, payment_on_delivery::cancel_link,
        payment_on_delivery::driver_run, payment_on_delivery::run_cash,
        payment_on_delivery::finance_day,
        daily_close::day, daily_close::days, daily_close::count, daily_close::note,
        daily_close::close, daily_close::reopen, daily_close::reconciliation,
        daily_close::explain, daily_close::balances, daily_close::record_balance,
        daily_close::transfers, daily_close::bank_cash, daily_close::transfer,
        daily_close::match_line, daily_close::unmatch_line, daily_close::cancel,
        refunds::list, refunds::options, refunds::get_one, refunds::create, refunds::prepare,
        refunds::approve, refunds::reject, refunds::withdraw, refunds::send, refunds::give_back,
        refunds::match_line, refunds::unmatch_line, refunds::accounts, refunds::add_account,
        refunds::check_account, refunds::retire_account,
        bins::zones, bins::list, bins::generate, bins::bin_labels, bins::aisle_signs,
        bins::hq_layout, bins::lookup, bins::set_active, bins::add_alias,
        put_away::waiting, put_away::suggest, put_away::put, put_away::settings,
        put_away::set_setting, put_away::tasks, put_away::task, put_away::take,
        put_away::place, put_away::cancel,
        bins::issued_label_pdf,
        scanning::get_handling, scanning::write_handling, scanning::get_pack_levels,
        scanning::write_pack_levels, scanning::gaps, scanning::scan, scanning::recent,
        payment_checker::list_devices, payment_checker::propose_device,
        payment_checker::approve_device, payment_checker::cancel_device,
        payment_checker::list_senders, payment_checker::write_sender,
        payment_checker::list_patterns, payment_checker::create_pattern,
        payment_checker::update_pattern, payment_checker::list_unread,
        payment_checker::resolve_unread, payment_checker::list_receipts,
        payment_checker::check_code, payment_checker::stopped_sellers,
        payment_checker::clear_stop, payment_checker::customer_money,
        payment_checker::hand_check, payment_checker::pair_phone, payment_checker::heartbeat,
        payment_checker::phone_messages,
        balance_holds::order_balance, balance_holds::use_on_order, balance_holds::list,
        balance_holds::get, balance_holds::confirm, balance_holds::release,
        balance_holds::cross_branch_report, balance_holds::use_on_invoice,
        invoices::list_invoices, invoices::ready_to_invoice, invoices::generate,
        invoices::issue_many, invoices::get_invoice, invoices::issue, invoices::cancel,
        invoices::pdf,
        credit_notes::list_notes, credit_notes::create_note, credit_notes::get_note,
        credit_notes::update_note, credit_notes::step_note,
        collections::worklist, collections::list_collectors, collections::assign, collections::list_promises,
        collections::record_promise, collections::list_notes, collections::add_note,
        collections::credit_profile,
        write_offs::list, write_offs::create, write_offs::get_one, write_offs::step,
        write_offs::upload_evidence, write_offs::download_evidence,
        vat_relief::request, vat_relief::get_one, vat_relief::step,
        compliance::status, compliance::get_settings, compliance::update_settings,
        compliance::list_sites, compliance::get_site, compliance::update_site,
        compliance::set_feature, compliance::history, compliance::issue_label,
        compliance::list_labels, compliance::get_label, compliance::go_live_checklist,
        compliance::request_go_live, compliance::step_go_live, compliance::parse_gs1,
        supplier_bills::list_bills, supplier_bills::unbilled_receipts,
        supplier_bills::create_bill, supplier_bills::get_bill, supplier_bills::update_bill,
        supplier_bills::step_bill,
        payment_runs::payable_bills, payment_runs::list_runs, payment_runs::create_run,
        payment_runs::get_run, payment_runs::step_run, payment_runs::remittance,
        payables::ageing, payables::statement_check, receivables::ageing, receivables::statement,
        customer_payments::list_payments, customer_payments::record_payment,
        customer_payments::by_reference, customer_payments::get_payment,
        customer_payments::reallocate, customer_payments::reverse,
        customer_payments::open_invoices,
        opening_invoices::check_import, opening_invoices::list_imports,
        opening_invoices::get_import, opening_invoices::step_import, opening_invoices::template,
        statements::import_statement, statements::list_imports, statements::get_import,
        statements::list_lines, statements::get_line, statements::match_line, statements::split_line,
        statement_runs::create, statement_runs::list, statement_runs::get,
        statement_runs::mark_sent, statement_runs::statements,
        statements::bounce_line, statements::set_aside, statements::list_cheques,
        statements::step_cheque,
        month_end::list_periods, month_end::get_period, month_end::step_period,
        month_end::journal_summary, month_end::export_journals, month_end::list_exports,
        month_end::create_adjustment, month_end::list_adjustments, month_end::get_adjustment,
        month_end::step_adjustment,
    ),
    components(schemas(
        ErrorBody, crate::dto::credit_notes::CreditNoteStepDto, crate::dto::write_offs::WriteOffStepDto, crate::dto::vat_relief::VatReliefStepDto, crate::dto::compliance::GoLiveStepDto, crate::dto::supplier_bills::BillStepDto, crate::dto::payment_runs::RunStepDto, crate::dto::opening_invoices::OpeningImportStepDto, crate::dto::statements::ChequeStepDto, crate::dto::month_end::PeriodStepDto, crate::dto::month_end::ExportFormatDto, crate::dto::month_end::ManualAdjustmentStepDto, catalogue::Collection, catalogue::ReviewStep, imports::BatchStep,
        imports::MappingStep, crate::dto::purchase_orders::OrderStepPath,
        crate::dto::products::ExpiryWindowDto, crate::dto::products::ProductStockStatusDto,
        crate::dto::products::ScheduleDto, crate::dto::pricing::ProposalStepPath,
        crate::dto::prices::PriceLevelDto, crate::dto::pricing::ProposalStatusDto,
        crate::routes::prices::PriceFileFormatDto,
        crate::dto::customers::DuplicateCandidateDto, crate::dto::tasks::TaskViewDto,
        crate::dto::tasks::TaskTypeDto, crate::dto::customers::LicenceFilterDto,
        crate::dto::balance_holds::BalanceHoldStatusDto, crate::dto::refunds::RefundStatusDto,
        crate::dto::customer_hub::DocumentKindDto,
        crate::dto::telesales::CallbackStateDto,
        crate::dto::telesales::CallPurposeDto, crate::dto::collections::OverdueBandDto,
    )),
    modifiers(&BearerAuth),
    tags(
        (name = "health", description = "Liveness and readiness"),
        (name = "me", description = "The signed-in user's workspace"),
        (name = "organization", description = "Branches and stock locations"),
        (name = "compliance", description = "Compliance and codes: GS1, PPB and eTIMS settings, site details, labels, going live"),
        (name = "users", description = "Roles, user invitations, access and sessions"),
        (name = "audit", description = "Audit evidence"),
        (name = "catalogue", description = "Medicines and products, their units, barcodes and aliases: drafts, maker-checker review, duplicate flags"),
        (name = "imports", description = "Import files: staging, dosage-form mappings, parsing, drafting and batch review"),
        (name = "procurement", description = "Suppliers and what each sells; purchase orders approved by a second person; goods receipts into quarantine, released or held by a verifier"),
        (name = "stock", description = "Stock ledger: balances, postings and reconciliation per site; reasoned adjustments and reversals"),
        (name = "inventory", description = "Inventory module: how much stock there is and where. The overview's figures over the caller's stock branches: stock status, expiry and quarantine, value at cost, open transfers and recent ledger activity"),
        (name = "products", description = "Products module (phase 1): categories and product profiles, the catalogue with stock and its overview, reorder rules per SKU and branch, batches with expiry, a SKU's stock by branch and movements. With pricing access, list items carry the wholesale price of each SKU's default unit and, for cost readers, its margin; the overview and batches carry value at weighted-average cost"),
        (name = "stock-counts", description = "Stock take (ADR 0018): counts of a site's stock over chosen locations and SKUs (or all), numbered SC-<branch>-000001. Counted blind by inventory.count.post holders (expected quantity snapshotted when each count is saved; found stock added), submitted once every line is counted, reviewed by an inventory.count.approve holder who neither counted nor submitted it: lines sent back for a recount, approval posting the variances as `count` postings (≤500 lines each, never reversed) with a Stock journal entry at average cost, or cancellation. A location + SKU is in one open count at a time; a frozen scope refuses every other posting (STOCK_FROZEN) until the count ends or the freeze is lifted"),
        (name = "transfers", description = "Stock transfers from the main warehouse to a branch (ADR 0014): requested by the branch, approved by a second person at the main warehouse, dispatched from picked batches into transit at a transfer price (organization average cost plus the transfer markup), received with short and damaged quantities, short quantities settled as found or lost; each branch keeps its own moving-average cost"),
        (name = "customers", description = "Customers (sales module, slice 1): pharmacies, clinics, hospitals and the walk-in account, with contacts by purpose and delivery addresses on a branch's routes. Every member who reads customers at any branch reads them all; editing needs customers.manage at the home branch. A possible duplicate (same name, phone or KRA PIN) is refused until confirmed. Status on hold or blocked, with a reason"),
        (name = "credit", description = "Customer credit (sales module, phase 2; BD-48, BD-51): credit limits changed only by a request (customers.credit.manage) approved by a director, never the requester (customers.credit.approve); balances recorded by finance by hand or from a file, split by age, append-only, the latest in force; credit control. Every customer reader sees limit, used, available and overdue; age bands, balance history, requests and uploads need customers.credit.manage or customers.credit.approve"),
        (name = "telesales", description = "Telesales (sales module, slice 2): call records and callbacks entered by hand (no telephony). An agent starts a call record (CALL-00001), may take an order in it and ends it with an outcome; one call at a time per agent. Callbacks go open → in progress → completed (optionally scheduling the next) or cancelled. The call desk lists the agent's callbacks overdue, due now, later today and upcoming, their call in progress and recent calls. Everything needs sales.callback.manage at the site"),
        (name = "warehouse", description = "Sites, zones, bins and labels (warehouse plan Phase 2): the bin generator, retiring bins, old codes that lead to new bins, location lookup, bin labels and aisle signs. Packing and delivery (sales module, slice 3 phase 2; ADR 0016): the packing check by someone other than the picker (G4), the dispatch board and Ready list, delivery runs of packed orders and dispatched transfers, dispatch (staging → transit, all or nothing), proof of delivery per stop (issue from transit; returns to staging, quarantine or damaged), the delivery note, and counter hand-over of collect orders"),
        (name = "fulfilment", description = "Picking (sales module, slice 3): pick lists of confirmed orders at one site, in walking order. A pick takes the batches the order line holds (or swaps to another free batch, with a reason when it expires later), consumes the line's reservation and moves the stock into the site's dispatch staging location; stock leaves the ledger only at delivery. Less than asked needs a reason; the rest is backordered or cancelled as the line says"),
        (name = "sales-orders", description = "Sales orders (sales module, slice 2): one workflow for every channel (phone, WhatsApp, email, walk-in; recorded by hand). Drafts are replaced whole at their version and show what confirming would do (prices at the customer's level or agreement, no fallback; stock; credit; licence). Confirming freezes prices, reserves stock earliest expiry first and confirms, or sends the order for approval with a 4-hour hold: a price set by hand or under the site's minimum (pricing.override), over the credit limit (head of the selling branch or the director), an expired licence (head of branch); never decided by a maker. What is left is cancelled with a reason, releasing its stock; backorders are allocated by staff. Orders record who received them, the salesperson, the customer PO and email subject, keep files (PDF, PNG, JPEG, WebP), change delivery until put on a delivery run, and show their history from the audit log"),
        (name = "finance", description = "Finance sub-ledger (plan finance; BD-33, ADR 0017): posted journal entries only, numbered JE-<year>-<number> without gaps, never edited, corrected by a reversal with a reason, at most once and only while nothing else is matched to it; receivable and payable lines keep a balance due that matches lower. Amounts are strings with 2 decimals. Reading needs finance.read or finance.manage; reversing needs finance.manage"),
        (name = "payment-checker-phone", description = "The payment checker phone (plan finance-revision 5A.3): it pairs with the director's one-time code, checks in, and sends messages from approved senders. It cannot confirm a payment, choose a customer or spend anything"),
        (name = "tasks", description = "My Tasks (sales module, phase 4): every document waiting for the caller's decision across modules, scoped as each module's approve step checks it, the caller's own marked self_created; and what they decided in the last 90 days"),
        (name = "pricing", description = "Pricing (phase 2): the governed pricing setting, proposed by finance and approved by a second person (ADR 0007, BD-04, BD-42), each SKU's moving weighted-average landed cost with its history (BD-07), and selling prices per SKU, level and sale unit, effective-dated, changed only by a price change request approved by a second person (BD-42)"),
    )
)]
pub struct ApiDoc;

pub fn document() -> utoipa::openapi::OpenApi {
    ApiDoc::openapi()
}

pub async fn serve() -> Json<utoipa::openapi::OpenApi> {
    Json(document())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    /// Every `$ref` names a registered schema. Enums used only as path parameters are not
    /// collected automatically and must be listed in `components`.
    #[test]
    fn schema_refs_resolve() {
        let doc = super::document();
        let text = serde_json::to_string(&doc).expect("serializes");
        let known: BTreeSet<String> = doc
            .components
            .map(|c| c.schemas.into_keys().collect())
            .unwrap_or_default();
        let prefix = "#/components/schemas/";
        let dangling: BTreeSet<&str> = text
            .match_indices(prefix)
            .map(|(i, _)| {
                let rest = &text[i + prefix.len()..];
                &rest[..rest.find('"').unwrap_or(rest.len())]
            })
            .filter(|name| !known.contains(*name))
            .collect();
        assert!(dangling.is_empty(), "unregistered schemas: {dangling:?}");
    }

    fn operations() -> Vec<(String, String, serde_json::Value)> {
        let doc = serde_json::to_value(super::document()).expect("serializes");
        let mut out = Vec::new();
        for (path, item) in doc["paths"].as_object().expect("paths").clone() {
            for (method, op) in item.as_object().expect("path item").clone() {
                if op.is_object() {
                    out.push((method.to_uppercase(), path.clone(), op));
                }
            }
        }
        out
    }

    /// Operation IDs must be unique (OpenAPI requires it). Client generators key operations by
    /// ID, so a repeat (`list` in several modules) silently gives one route another's types.
    /// utoipa takes the handler's function name unless `operation_id` is set.
    #[test]
    fn operation_ids_are_unique() {
        let mut seen = std::collections::BTreeMap::<String, String>::new();
        let mut repeated = Vec::new();
        for (method, path, op) in operations() {
            let id = op["operationId"].as_str().unwrap_or_default().to_owned();
            if let Some(first) = seen.insert(id.clone(), format!("{method} {path}")) {
                repeated.push(format!("{id}: {first} and {method} {path}"));
            }
        }
        assert!(repeated.is_empty(), "repeated operation IDs: {repeated:#?}");
    }

    /// Schema names must be unique across the crate. utoipa keys schemas by type name, so a
    /// second `ToSchema` type with a name already taken (`AgeingDto` in two modules) silently
    /// replaces the first in the document, and the first one's clients get the wrong shape.
    #[test]
    fn schema_names_are_unique() {
        fn walk(dir: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).expect("reads src").flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, files);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    files.push(p);
                }
            }
        }
        let mut files = Vec::new();
        walk(
            std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")),
            &mut files,
        );
        let mut seen = std::collections::BTreeMap::<String, String>::new();
        let mut repeated = Vec::new();
        for f in files {
            let text = std::fs::read_to_string(&f).expect("reads file");
            let mut derives_schema = false;
            for line in text.lines().map(str::trim) {
                if line.starts_with("#[derive(") {
                    derives_schema = line.contains("ToSchema");
                    continue;
                }
                if line.starts_with("#[") || line.starts_with("///") {
                    continue;
                }
                let item = line
                    .strip_prefix("pub struct ")
                    .or_else(|| line.strip_prefix("pub enum "));
                if let (true, Some(rest)) = (derives_schema, item) {
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect();
                    let at = f.display().to_string();
                    // `pub enum $dto` inside a macro_rules! body names no type here.
                    if name.is_empty() {
                        derives_schema = false;
                        continue;
                    }
                    if let Some(first) = seen.insert(name.clone(), at.clone()) {
                        repeated.push(format!("{name}: {first} and {at}"));
                    }
                }
                derives_schema = false;
            }
        }
        assert!(repeated.is_empty(), "repeated schema names: {repeated:#?}");
    }

    /// A path parameter must appear in the URL template. An `IntoParams` struct without
    /// `#[into_params(parameter_in = Query)]` is documented as path parameters, and clients
    /// then drop the filters.
    #[test]
    fn path_parameters_are_in_the_path() {
        let mut wrong = Vec::new();
        for (method, path, op) in operations() {
            for p in op["parameters"].as_array().cloned().unwrap_or_default() {
                let name = p["name"].as_str().unwrap_or_default();
                if p["in"] == "path" && !path.contains(&format!("{{{name}}}")) {
                    wrong.push(format!("{method} {path}: {name}"));
                }
            }
        }
        assert!(
            wrong.is_empty(),
            "declared in: path but not in the URL: {wrong:#?}"
        );
    }
}
