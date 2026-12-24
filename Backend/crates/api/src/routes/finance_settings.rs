//! Finance's governed settings routes (plan `finance` phase 3; ADR 0007): the account mapping
//! (A3, `/settings/finance-accounts`) and tax codes (A4, `/settings/finance-tax`). Read with
//! `finance.read`, `finance.manage` or `finance.approve`; propose, edit, submit and withdraw
//! with `finance.manage`; approve and reject with `finance.approve`, never by a maker.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::names::Names;
use medina_application::ports::settings::SettingProposal;
use medina_application::settings::{self, SettingView};
use medina_application::{AppResult, finance_settings, payment_accounts};
use medina_domain::finance::credit_control::{CreditControl, CreditControlInput};
use medina_domain::finance::invoice::InvoicingInput;
use medina_domain::finance::payment_accounts::PaymentAccountsInput;
use medina_domain::finance::settings::{AccountMappingInput, TaxSettingsInput};
use medina_domain::organization::documents::DocumentDetailsInput;
use medina_domain::settings::{ProposalAction, SettingKey};
use medina_domain::shared::ids::SettingProposalId;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::finance_settings::{
    AccountMappingProposalDto, AccountMappingProposalPage, AccountMappingProposalPatch,
    AccountMappingProposalRequest, AccountMappingSettingsDto, BranchPaymentAccountDto,
    CreditControlProposalDto, CreditControlProposalPage, CreditControlProposalPatch,
    CreditControlProposalRequest, CreditControlSettingsDto, CreditControlValueDto,
    DocumentDetailsProposalDto, DocumentDetailsProposalPage, DocumentDetailsProposalPatch,
    DocumentDetailsProposalRequest, DocumentDetailsSettingsDto, DocumentDetailsValueDto,
    InvoicingProposalDto, InvoicingProposalPage, InvoicingProposalPatch, InvoicingProposalRequest,
    InvoicingSettingsDto, PaymentAccountsProposalDto, PaymentAccountsProposalPage,
    PaymentAccountsProposalPatch, PaymentAccountsProposalRequest, PaymentAccountsSettingsDto,
    PaymentAccountsValueDto, ProposalFieldsDto, TaxProposalDto, TaxProposalPage, TaxProposalPatch,
    TaxProposalRequest, TaxSettingsDto,
};
use crate::dto::pricing::{ProposalStepPath, ProposalStepRequest};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};
use crate::routes::pricing::HistoryQuery;

async fn names_of(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    proposals: &[SettingProposal],
) -> Result<Names, ApiError> {
    let refs: Vec<&SettingProposal> = proposals.iter().collect();
    names::for_proposals(&state.directory, p, &refs)
        .await
        .map_err(|e| ctx.err(e))
}

fn accounts_dto(p: SettingProposal, names: &Names) -> AppResult<AccountMappingProposalDto> {
    let value = finance_settings::account_mapping_of(&p.value)?;
    Ok(AccountMappingProposalDto {
        value: value.into(),
        proposal: ProposalFieldsDto::named(p, names),
    })
}

fn tax_dto(p: SettingProposal, names: &Names) -> AppResult<TaxProposalDto> {
    let value = finance_settings::tax_of(&p.value)?;
    Ok(TaxProposalDto {
        value: value.into(),
        proposal: ProposalFieldsDto::named(p, names),
    })
}

fn documents_dto(p: SettingProposal, names: &Names) -> AppResult<DocumentDetailsProposalDto> {
    let value = finance_settings::documents_of(&p.value)?;
    Ok(DocumentDetailsProposalDto {
        value: value.into(),
        proposal: ProposalFieldsDto::named(p, names),
    })
}

fn invoicing_dto(p: SettingProposal, names: &Names) -> AppResult<InvoicingProposalDto> {
    let value = finance_settings::invoicing_of(&p.value)?;
    Ok(InvoicingProposalDto {
        value: value.into(),
        proposal: ProposalFieldsDto::named(p, names),
    })
}

/// Proposals with the names of the people on them, each read as its key's value.
async fn shaped<T>(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    proposals: Vec<SettingProposal>,
    shape: fn(SettingProposal, &Names) -> AppResult<T>,
) -> Result<Vec<T>, ApiError> {
    let names = names_of(state, ctx, p, &proposals).await?;
    proposals
        .into_iter()
        .map(|x| shape(x, &names).map_err(|e| ctx.err(e)))
        .collect()
}

async fn one<T>(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    proposal: SettingProposal,
    shape: fn(SettingProposal, &Names) -> AppResult<T>,
) -> Result<T, ApiError> {
    shaped(state, ctx, p, vec![proposal], shape)
        .await?
        .pop()
        .ok_or_else(|| ctx.err(medina_application::AppError::internal("no proposal")))
}

async fn view(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    key: SettingKey,
) -> Result<SettingView, ApiError> {
    settings::get_setting(&state.directory, p, key)
        .await
        .map_err(|e| ctx.err(e))
}

async fn history_of(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    key: SettingKey,
    q: HistoryQuery,
) -> Result<(Vec<SettingProposal>, Option<Uuid>), ApiError> {
    let page = settings::history(
        &state.directory,
        p,
        key,
        q.before.map(SettingProposalId::from_uuid),
        q.limit,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((page.items, page.next_before.map(|b| b.as_uuid())))
}

async fn get_one(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    key: SettingKey,
    id: Uuid,
) -> Result<SettingProposal, ApiError> {
    settings::get_proposal(&state.directory, p, key, SettingProposalId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))
}

#[allow(clippy::too_many_arguments)]
async fn step_one(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    headers: &HeaderMap,
    key: SettingKey,
    id: Uuid,
    step: ProposalStepPath,
    req: &ProposalStepRequest,
) -> Result<SettingProposal, ApiError> {
    let action = ProposalAction::from(step);
    let operation = format!("settings.{key}.{action}");
    let idem = idempotency_key(headers, ctx, &operation, &id.to_string(), req)?;
    settings::step_proposal(
        &state.directory,
        p,
        ctx.request_id.clone(),
        idem,
        key,
        SettingProposalId::from_uuid(id),
        action,
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))
}

// ---------- A3: account mapping ----------

/// The account mapping in force (`null` until one is approved) and the proposal under way.
/// Requires `finance.read`, `finance.manage` or `finance.approve`.
#[utoipa::path(get, path = "/api/v1/settings/finance-accounts", operation_id = "get_account_mapping", tag = "finance", security(("bearer" = [])),
    responses((status = 200, body = AccountMappingSettingsDto), (status = 403, body = ErrorBody)))]
pub async fn get_accounts(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<AccountMappingSettingsDto>, ApiError> {
    let v = view(&state, &ctx, &p, SettingKey::FinanceAccounts).await?;
    let effective = match v.effective {
        Some(e) => Some(one(&state, &ctx, &p, e, accounts_dto).await?),
        None => None,
    };
    Ok(Json(AccountMappingSettingsDto {
        effective,
        pending: shaped(&state, &ctx, &p, v.pending, accounts_dto).await?,
    }))
}

/// Every account mapping proposal, newest first. Same permissions as reading it.
#[utoipa::path(get, path = "/api/v1/settings/finance-accounts/history", operation_id = "list_account_mapping_history", tag = "finance", security(("bearer" = [])),
    params(HistoryQuery),
    responses((status = 200, body = AccountMappingProposalPage), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn accounts_history(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<HistoryQuery>,
) -> Result<Json<AccountMappingProposalPage>, ApiError> {
    let (items, next_before) = history_of(&state, &ctx, &p, SettingKey::FinanceAccounts, q).await?;
    Ok(Json(AccountMappingProposalPage {
        items: shaped(&state, &ctx, &p, items, accounts_dto).await?,
        next_before,
    }))
}

/// Drafts a change to the account mapping, with a comment. Every account must be on Medina's
/// chart. Requires `finance.manage` and an `Idempotency-Key`; one change at a time.
#[utoipa::path(post, path = "/api/v1/settings/finance-accounts/proposals", operation_id = "propose_account_mapping", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = AccountMappingProposalRequest,
    responses(
        (status = 201, body = AccountMappingProposalDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "PROPOSAL_PENDING or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming each row field (`value.accounts[0].package_code`), or a missing comment"),
    ))]
pub async fn propose_accounts(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<AccountMappingProposalRequest>,
) -> Result<(StatusCode, Json<AccountMappingProposalDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "settings.finance_accounts.propose",
        "",
        &req,
    )?;
    let proposal = finance_settings::propose_accounts(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &AccountMappingInput::from(&req.value),
        Some(&req.comment),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(one(&state, &ctx, &p, proposal, accounts_dto).await?),
    ))
}

/// One account mapping proposal. Same permissions as reading the setting.
#[utoipa::path(get, path = "/api/v1/settings/finance-accounts/proposals/{proposal_id}", operation_id = "get_account_mapping_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path)),
    responses((status = 200, body = AccountMappingProposalDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_accounts_proposal(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<AccountMappingProposalDto>, ApiError> {
    let proposal = get_one(&state, &ctx, &p, SettingKey::FinanceAccounts, id).await?;
    Ok(Json(one(&state, &ctx, &p, proposal, accounts_dto).await?))
}

/// Edits a draft. Requires `finance.manage` and `expected_version`; the editor can no longer
/// decide it.
#[utoipa::path(patch, path = "/api/v1/settings/finance-accounts/proposals/{proposal_id}", operation_id = "update_account_mapping_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path)),
    request_body = AccountMappingProposalPatch,
    responses(
        (status = 200, body = AccountMappingProposalDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update_accounts_proposal(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<AccountMappingProposalPatch>,
) -> Result<Json<AccountMappingProposalDto>, ApiError> {
    let input = req.value.as_ref().map(AccountMappingInput::from);
    let proposal = finance_settings::update_accounts(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        SettingProposalId::from_uuid(id),
        req.expected_version,
        input.as_ref(),
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(one(&state, &ctx, &p, proposal, accounts_dto).await?))
}

/// Submits, approves, rejects or withdraws an account mapping proposal. Submit and withdraw
/// need `finance.manage`; approve and reject `finance.approve`, never by a maker; a reject
/// needs a `comment`. Requires an `Idempotency-Key`. An approved proposal is in force at once.
#[utoipa::path(post, path = "/api/v1/settings/finance-accounts/proposals/{proposal_id}/{step}", operation_id = "step_account_mapping_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path), ("step" = ProposalStepPath, Path), ("Idempotency-Key" = String, Header)),
    request_body = ProposalStepRequest,
    responses(
        (status = 200, body = AccountMappingProposalDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn step_accounts(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, ProposalStepPath)>,
    ApiJson(req): ApiJson<ProposalStepRequest>,
) -> Result<Json<AccountMappingProposalDto>, ApiError> {
    let proposal = step_one(
        &state,
        &ctx,
        &p,
        &headers,
        SettingKey::FinanceAccounts,
        id,
        step,
        &req,
    )
    .await?;
    Ok(Json(one(&state, &ctx, &p, proposal, accounts_dto).await?))
}

// ---------- A4: tax codes ----------

/// The tax codes in force (`null` until approved) and the proposal under way. Requires
/// `finance.read`, `finance.manage` or `finance.approve`.
#[utoipa::path(get, path = "/api/v1/settings/finance-tax", operation_id = "get_tax_settings", tag = "finance", security(("bearer" = [])),
    responses((status = 200, body = TaxSettingsDto), (status = 403, body = ErrorBody)))]
pub async fn get_tax(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<TaxSettingsDto>, ApiError> {
    let v = view(&state, &ctx, &p, SettingKey::FinanceTax).await?;
    let effective = match v.effective {
        Some(e) => Some(one(&state, &ctx, &p, e, tax_dto).await?),
        None => None,
    };
    Ok(Json(TaxSettingsDto {
        effective,
        pending: shaped(&state, &ctx, &p, v.pending, tax_dto).await?,
    }))
}

/// Every tax proposal, newest first. Same permissions as reading the setting.
#[utoipa::path(get, path = "/api/v1/settings/finance-tax/history", operation_id = "list_tax_settings_history", tag = "finance", security(("bearer" = [])),
    params(HistoryQuery),
    responses((status = 200, body = TaxProposalPage), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn tax_history(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<HistoryQuery>,
) -> Result<Json<TaxProposalPage>, ApiError> {
    let (items, next_before) = history_of(&state, &ctx, &p, SettingKey::FinanceTax, q).await?;
    Ok(Json(TaxProposalPage {
        items: shaped(&state, &ctx, &p, items, tax_dto).await?,
        next_before,
    }))
}

/// Drafts a change to the tax codes, with a comment. Accounts must be Medina's tax accounts.
/// Requires `finance.manage` and an `Idempotency-Key`; one change at a time.
#[utoipa::path(post, path = "/api/v1/settings/finance-tax/proposals", operation_id = "propose_tax_settings", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = TaxProposalRequest,
    responses(
        (status = 201, body = TaxProposalDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "PROPOSAL_PENDING or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming each field (`value.codes[0].rates[1].valid_from`), or a missing comment"),
    ))]
pub async fn propose_tax(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<TaxProposalRequest>,
) -> Result<(StatusCode, Json<TaxProposalDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "settings.finance_tax.propose", "", &req)?;
    let proposal = finance_settings::propose_tax(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &TaxSettingsInput::from(&req.value),
        Some(&req.comment),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(one(&state, &ctx, &p, proposal, tax_dto).await?),
    ))
}

/// One tax proposal. Same permissions as reading the setting.
#[utoipa::path(get, path = "/api/v1/settings/finance-tax/proposals/{proposal_id}", operation_id = "get_tax_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path)),
    responses((status = 200, body = TaxProposalDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_tax_proposal(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<TaxProposalDto>, ApiError> {
    let proposal = get_one(&state, &ctx, &p, SettingKey::FinanceTax, id).await?;
    Ok(Json(one(&state, &ctx, &p, proposal, tax_dto).await?))
}

/// Edits a draft. Requires `finance.manage` and `expected_version`; the editor can no longer
/// decide it.
#[utoipa::path(patch, path = "/api/v1/settings/finance-tax/proposals/{proposal_id}", operation_id = "update_tax_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path)),
    request_body = TaxProposalPatch,
    responses(
        (status = 200, body = TaxProposalDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update_tax_proposal(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<TaxProposalPatch>,
) -> Result<Json<TaxProposalDto>, ApiError> {
    let input = req.value.as_ref().map(TaxSettingsInput::from);
    let proposal = finance_settings::update_tax(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        SettingProposalId::from_uuid(id),
        req.expected_version,
        input.as_ref(),
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(one(&state, &ctx, &p, proposal, tax_dto).await?))
}

/// Submits, approves, rejects or withdraws a tax proposal, with the same rules as the account
/// mapping. An approved proposal is in force at once; each rate applies from its own date.
#[utoipa::path(post, path = "/api/v1/settings/finance-tax/proposals/{proposal_id}/{step}", operation_id = "step_tax_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path), ("step" = ProposalStepPath, Path), ("Idempotency-Key" = String, Header)),
    request_body = ProposalStepRequest,
    responses(
        (status = 200, body = TaxProposalDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn step_tax(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, ProposalStepPath)>,
    ApiJson(req): ApiJson<ProposalStepRequest>,
) -> Result<Json<TaxProposalDto>, ApiError> {
    let proposal = step_one(
        &state,
        &ctx,
        &p,
        &headers,
        SettingKey::FinanceTax,
        id,
        step,
        &req,
    )
    .await?;
    Ok(Json(one(&state, &ctx, &p, proposal, tax_dto).await?))
}

// ---------- invoicing (plan `finance` phase 7) ----------

/// The invoicing settings in force (`null` until approved) and the proposal under way.
/// Requires `finance.read`, `finance.manage` or `finance.approve`.
#[utoipa::path(get, path = "/api/v1/settings/finance-invoicing", operation_id = "get_invoicing_settings", tag = "finance", security(("bearer" = [])),
    responses((status = 200, body = InvoicingSettingsDto), (status = 403, body = ErrorBody)))]
pub async fn get_invoicing(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<InvoicingSettingsDto>, ApiError> {
    let v = view(&state, &ctx, &p, SettingKey::FinanceInvoicing).await?;
    let effective = match v.effective {
        Some(e) => Some(one(&state, &ctx, &p, e, invoicing_dto).await?),
        None => None,
    };
    Ok(Json(InvoicingSettingsDto {
        effective,
        pending: shaped(&state, &ctx, &p, v.pending, invoicing_dto).await?,
    }))
}

/// Every invoicing proposal, newest first. Same permissions as reading the setting.
#[utoipa::path(get, path = "/api/v1/settings/finance-invoicing/history", operation_id = "list_invoicing_settings_history", tag = "finance", security(("bearer" = [])),
    params(HistoryQuery),
    responses((status = 200, body = InvoicingProposalPage), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn invoicing_history(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<HistoryQuery>,
) -> Result<Json<InvoicingProposalPage>, ApiError> {
    let (items, next_before) =
        history_of(&state, &ctx, &p, SettingKey::FinanceInvoicing, q).await?;
    Ok(Json(InvoicingProposalPage {
        items: shaped(&state, &ctx, &p, items, invoicing_dto).await?,
        next_before,
    }))
}

/// Drafts a change to the invoicing settings and the product tax overrides, with a comment.
/// Every code must be an approved sales tax code and every product the catalogue's. Requires
/// `finance.manage` and an `Idempotency-Key`; one change at a time.
#[utoipa::path(post, path = "/api/v1/settings/finance-invoicing/proposals", operation_id = "propose_invoicing_settings", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = InvoicingProposalRequest,
    responses(
        (status = 201, body = InvoicingProposalDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "PROPOSAL_PENDING, TAX_SETTINGS_NOT_APPROVED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming each field (`value.products[3].tax_code`), or a missing comment"),
    ))]
pub async fn propose_invoicing(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<InvoicingProposalRequest>,
) -> Result<(StatusCode, Json<InvoicingProposalDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "settings.finance_invoicing.propose",
        "",
        &req,
    )?;
    let proposal = finance_settings::propose_invoicing(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &InvoicingInput::from(&req.value),
        Some(&req.comment),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(one(&state, &ctx, &p, proposal, invoicing_dto).await?),
    ))
}

/// One invoicing proposal. Same permissions as reading the setting.
#[utoipa::path(get, path = "/api/v1/settings/finance-invoicing/proposals/{proposal_id}", operation_id = "get_invoicing_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path)),
    responses((status = 200, body = InvoicingProposalDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_invoicing_proposal(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<InvoicingProposalDto>, ApiError> {
    let proposal = get_one(&state, &ctx, &p, SettingKey::FinanceInvoicing, id).await?;
    Ok(Json(one(&state, &ctx, &p, proposal, invoicing_dto).await?))
}

/// Edits a draft. Requires `finance.manage` and `expected_version`; the editor can no longer
/// decide it.
#[utoipa::path(patch, path = "/api/v1/settings/finance-invoicing/proposals/{proposal_id}", operation_id = "update_invoicing_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path)),
    request_body = InvoicingProposalPatch,
    responses(
        (status = 200, body = InvoicingProposalDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update_invoicing_proposal(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<InvoicingProposalPatch>,
) -> Result<Json<InvoicingProposalDto>, ApiError> {
    let input = req.value.as_ref().map(InvoicingInput::from);
    let proposal = finance_settings::update_invoicing(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        SettingProposalId::from_uuid(id),
        req.expected_version,
        input.as_ref(),
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(one(&state, &ctx, &p, proposal, invoicing_dto).await?))
}

/// Submits, approves, rejects (sends back) or withdraws an invoicing proposal: finance
/// proposes, the director (`finance.approve`) decides, never the maker. In force at once.
#[utoipa::path(post, path = "/api/v1/settings/finance-invoicing/proposals/{proposal_id}/{step}", operation_id = "step_invoicing_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path), ("step" = ProposalStepPath, Path), ("Idempotency-Key" = String, Header)),
    request_body = ProposalStepRequest,
    responses(
        (status = 200, body = InvoicingProposalDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn step_invoicing(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, ProposalStepPath)>,
    ApiJson(req): ApiJson<ProposalStepRequest>,
) -> Result<Json<InvoicingProposalDto>, ApiError> {
    let proposal = step_one(
        &state,
        &ctx,
        &p,
        &headers,
        SettingKey::FinanceInvoicing,
        id,
        step,
        &req,
    )
    .await?;
    Ok(Json(one(&state, &ctx, &p, proposal, invoicing_dto).await?))
}

// ---------- organization document details (plan `finance` phase 7.8) ----------

/// The organization's document details in force (`null` until approved) and the proposal
/// under way.
/// Requires `finance.read`, `finance.manage` or `finance.approve`.
#[utoipa::path(get, path = "/api/v1/settings/organization-documents", operation_id = "get_document_details", tag = "finance", security(("bearer" = [])),
    responses((status = 200, body = DocumentDetailsSettingsDto), (status = 403, body = ErrorBody)))]
pub async fn get_documents(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<DocumentDetailsSettingsDto>, ApiError> {
    let v = view(&state, &ctx, &p, SettingKey::OrganizationDocuments).await?;
    let effective = match v.effective {
        Some(e) => Some(one(&state, &ctx, &p, e, documents_dto).await?),
        None => None,
    };
    Ok(Json(DocumentDetailsSettingsDto {
        effective,
        pending: shaped(&state, &ctx, &p, v.pending, documents_dto).await?,
    }))
}

/// Every document-details proposal, newest first, each without its logo (`value.logo` is
/// `null`; read the proposal for it). Same permissions as reading the setting.
#[utoipa::path(get, path = "/api/v1/settings/organization-documents/history", operation_id = "list_document_details_history", tag = "finance", security(("bearer" = [])),
    params(HistoryQuery),
    responses((status = 200, body = DocumentDetailsProposalPage), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn documents_history(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<HistoryQuery>,
) -> Result<Json<DocumentDetailsProposalPage>, ApiError> {
    let (items, next_before) =
        history_of(&state, &ctx, &p, SettingKey::OrganizationDocuments, q).await?;
    let mut items = shaped(&state, &ctx, &p, items, documents_dto).await?;
    for item in &mut items {
        item.value.logo = None;
    }
    Ok(Json(DocumentDetailsProposalPage { items, next_before }))
}

/// Drafts a change to the address, phone, email, website and logo printed on branded documents
/// (never on plain ones, BD-58), with a comment. The logo is a PNG or JPEG `data:` URL of at
/// most 500 KB. Requires `finance.manage` and an `Idempotency-Key`; one change at a time.
#[utoipa::path(post, path = "/api/v1/settings/organization-documents/proposals", operation_id = "propose_document_details", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = DocumentDetailsProposalRequest,
    responses(
        (status = 201, body = DocumentDetailsProposalDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "PROPOSAL_PENDING or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming each field (`value.logo`), or a missing comment"),
    ))]
pub async fn propose_documents(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<DocumentDetailsProposalRequest>,
) -> Result<(StatusCode, Json<DocumentDetailsProposalDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "settings.organization_documents.propose",
        "",
        &req,
    )?;
    let proposal = finance_settings::propose_documents(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &DocumentDetailsInput::from(&req.value),
        Some(&req.comment),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(one(&state, &ctx, &p, proposal, documents_dto).await?),
    ))
}

/// One document-details proposal. Same permissions as reading the setting.
#[utoipa::path(get, path = "/api/v1/settings/organization-documents/proposals/{proposal_id}", operation_id = "get_document_details_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path)),
    responses((status = 200, body = DocumentDetailsProposalDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_documents_proposal(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<DocumentDetailsProposalDto>, ApiError> {
    let proposal = get_one(&state, &ctx, &p, SettingKey::OrganizationDocuments, id).await?;
    Ok(Json(one(&state, &ctx, &p, proposal, documents_dto).await?))
}

/// Edits a draft. Requires `finance.manage` and `expected_version`; the editor can no longer
/// decide it.
#[utoipa::path(patch, path = "/api/v1/settings/organization-documents/proposals/{proposal_id}", operation_id = "update_document_details_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path)),
    request_body = DocumentDetailsProposalPatch,
    responses(
        (status = 200, body = DocumentDetailsProposalDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update_documents_proposal(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<DocumentDetailsProposalPatch>,
) -> Result<Json<DocumentDetailsProposalDto>, ApiError> {
    let input = req.value.as_ref().map(DocumentDetailsInput::from);
    let proposal = finance_settings::update_documents(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        SettingProposalId::from_uuid(id),
        req.expected_version,
        input.as_ref(),
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(one(&state, &ctx, &p, proposal, documents_dto).await?))
}

/// Submits, approves, rejects (sends back) or withdraws a document-details proposal: finance
/// proposes, the director (`finance.approve`) decides, never the maker. In force at once.
#[utoipa::path(post, path = "/api/v1/settings/organization-documents/proposals/{proposal_id}/{step}", operation_id = "step_document_details_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path), ("step" = ProposalStepPath, Path), ("Idempotency-Key" = String, Header)),
    request_body = ProposalStepRequest,
    responses(
        (status = 200, body = DocumentDetailsProposalDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn step_documents(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, ProposalStepPath)>,
    ApiJson(req): ApiJson<ProposalStepRequest>,
) -> Result<Json<DocumentDetailsProposalDto>, ApiError> {
    let proposal = step_one(
        &state,
        &ctx,
        &p,
        &headers,
        SettingKey::OrganizationDocuments,
        id,
        step,
        &req,
    )
    .await?;
    Ok(Json(one(&state, &ctx, &p, proposal, documents_dto).await?))
}

/// The document details in force, for printing a branded document (order confirmation,
/// delivery note, invoice). Any signed-in person of the organization reads it; `null` until
/// approved. Plain documents never show it (BD-58).
#[utoipa::path(get, path = "/api/v1/organization/document-details", operation_id = "get_organization_document_details", tag = "finance", security(("bearer" = [])),
    responses((status = 200, body = Option<DocumentDetailsValueDto>), (status = 401, body = ErrorBody)))]
pub async fn document_details(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<Option<DocumentDetailsValueDto>>, ApiError> {
    let details = finance_settings::effective_documents(&state.directory, p.organization_id())
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(details.map(Into::into)))
}

// ---------- credit control (plan `finance` phase 8.2) ----------

fn credit_control_value(
    value: &medina_domain::finance::credit_control::CreditControl,
) -> AppResult<CreditControlValueDto> {
    CreditControlValueDto::from_input(&value.to_input())
        .map_err(medina_application::AppError::internal)
}

fn credit_control_dto(p: SettingProposal, names: &Names) -> AppResult<CreditControlProposalDto> {
    let value = finance_settings::credit_control_of(&p.value)?;
    Ok(CreditControlProposalDto {
        value: credit_control_value(&value)?,
        proposal: ProposalFieldsDto::named(p, names),
    })
}

fn credit_control_input(
    ctx: &RequestContext,
    value: &CreditControlValueDto,
) -> Result<CreditControlInput, ApiError> {
    value
        .to_input()
        .map_err(|e| ctx.err(medina_application::AppError::field("value", e.to_string())))
}

/// The credit control rules in force (`null` until approved: the rules do not run), the
/// proposal under way, and the sample defaults to prefill the first proposal.
/// Requires `finance.read`, `finance.manage` or `finance.approve`.
#[utoipa::path(get, path = "/api/v1/settings/finance-credit-control", operation_id = "get_credit_control", tag = "finance", security(("bearer" = [])),
    responses((status = 200, body = CreditControlSettingsDto), (status = 403, body = ErrorBody)))]
pub async fn get_credit_control(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<CreditControlSettingsDto>, ApiError> {
    let v = view(&state, &ctx, &p, SettingKey::FinanceCreditControl).await?;
    let effective = match v.effective {
        Some(e) => Some(one(&state, &ctx, &p, e, credit_control_dto).await?),
        None => None,
    };
    Ok(Json(CreditControlSettingsDto {
        effective,
        pending: shaped(&state, &ctx, &p, v.pending, credit_control_dto).await?,
        sample: CreditControlValueDto::from_input(&CreditControl::sample())
            .map_err(|e| ctx.err(medina_application::AppError::internal(e)))?,
    }))
}

/// Every credit control proposal, newest first. Same permissions as reading the setting.
#[utoipa::path(get, path = "/api/v1/settings/finance-credit-control/history", operation_id = "list_credit_control_history", tag = "finance", security(("bearer" = [])),
    params(HistoryQuery),
    responses((status = 200, body = CreditControlProposalPage), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn credit_control_history(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<HistoryQuery>,
) -> Result<Json<CreditControlProposalPage>, ApiError> {
    let (items, next_before) =
        history_of(&state, &ctx, &p, SettingKey::FinanceCreditControl, q).await?;
    let items = shaped(&state, &ctx, &p, items, credit_control_dto).await?;
    Ok(Json(CreditControlProposalPage { items, next_before }))
}

/// Drafts a change to the credit control rules, with a comment. Each exempt customer must
/// exist. Requires `finance.manage` and an `Idempotency-Key`; one change at a time.
#[utoipa::path(post, path = "/api/v1/settings/finance-credit-control/proposals", operation_id = "propose_credit_control", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = CreditControlProposalRequest,
    responses(
        (status = 201, body = CreditControlProposalDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "PROPOSAL_PENDING or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming each field (`value.overdue.days`), or a missing comment"),
    ))]
pub async fn propose_credit_control(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CreditControlProposalRequest>,
) -> Result<(StatusCode, Json<CreditControlProposalDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "settings.finance_credit_control.propose",
        "",
        &req,
    )?;
    let input = credit_control_input(&ctx, &req.value)?;
    let proposal = finance_settings::propose_credit_control(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &input,
        Some(&req.comment),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(one(&state, &ctx, &p, proposal, credit_control_dto).await?),
    ))
}

/// One credit control proposal. Same permissions as reading the setting.
#[utoipa::path(get, path = "/api/v1/settings/finance-credit-control/proposals/{proposal_id}", operation_id = "get_credit_control_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path)),
    responses((status = 200, body = CreditControlProposalDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_credit_control_proposal(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<CreditControlProposalDto>, ApiError> {
    let proposal = get_one(&state, &ctx, &p, SettingKey::FinanceCreditControl, id).await?;
    Ok(Json(
        one(&state, &ctx, &p, proposal, credit_control_dto).await?,
    ))
}

/// Edits a draft. Requires `finance.manage` and `expected_version`; the editor can no longer
/// decide it.
#[utoipa::path(patch, path = "/api/v1/settings/finance-credit-control/proposals/{proposal_id}", operation_id = "update_credit_control_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path)),
    request_body = CreditControlProposalPatch,
    responses(
        (status = 200, body = CreditControlProposalDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update_credit_control_proposal(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CreditControlProposalPatch>,
) -> Result<Json<CreditControlProposalDto>, ApiError> {
    let input = match &req.value {
        Some(v) => Some(credit_control_input(&ctx, v)?),
        None => None,
    };
    let proposal = finance_settings::update_credit_control(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        SettingProposalId::from_uuid(id),
        req.expected_version,
        input.as_ref(),
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(
        one(&state, &ctx, &p, proposal, credit_control_dto).await?,
    ))
}

/// Submits, approves, rejects (sends back) or withdraws a credit control proposal: finance
/// proposes, the director (`finance.approve`) decides, never the maker. In force at once; the
/// next run uses it.
#[utoipa::path(post, path = "/api/v1/settings/finance-credit-control/proposals/{proposal_id}/{step}", operation_id = "step_credit_control_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path), ("step" = ProposalStepPath, Path), ("Idempotency-Key" = String, Header)),
    request_body = ProposalStepRequest,
    responses(
        (status = 200, body = CreditControlProposalDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn step_credit_control(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, ProposalStepPath)>,
    ApiJson(req): ApiJson<ProposalStepRequest>,
) -> Result<Json<CreditControlProposalDto>, ApiError> {
    let proposal = step_one(
        &state,
        &ctx,
        &p,
        &headers,
        SettingKey::FinanceCreditControl,
        id,
        step,
        &req,
    )
    .await?;
    Ok(Json(
        one(&state, &ctx, &p, proposal, credit_control_dto).await?,
    ))
}

// ---------- branch payment accounts (plan `finance-revision` F1) ----------

fn payment_accounts_dto(
    p: SettingProposal,
    names: &Names,
) -> AppResult<PaymentAccountsProposalDto> {
    let value = payment_accounts::payment_accounts_of(&p.value)?;
    Ok(PaymentAccountsProposalDto {
        value: PaymentAccountsValueDto::from_input(&value.to_input())
            .map_err(medina_application::AppError::internal)?,
        proposal: ProposalFieldsDto::named(p, names),
    })
}

fn payment_accounts_input(
    ctx: &RequestContext,
    value: &PaymentAccountsValueDto,
) -> Result<PaymentAccountsInput, ApiError> {
    value
        .to_input()
        .map_err(|e| ctx.err(medina_application::AppError::field("value", e.to_string())))
}

/// Each branch's M-Pesa till and Gulf account in force (`null` until approved: no branch takes
/// M-Pesa or bank payments), the proposal under way, and a sample to prefill the first one.
/// Requires `finance.read`, `finance.manage` or `finance.approve`.
#[utoipa::path(get, path = "/api/v1/settings/branch-payment-accounts", operation_id = "get_branch_payment_accounts", tag = "finance", security(("bearer" = [])),
    responses((status = 200, body = PaymentAccountsSettingsDto), (status = 403, body = ErrorBody)))]
pub async fn get_payment_accounts(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<PaymentAccountsSettingsDto>, ApiError> {
    let v = view(&state, &ctx, &p, SettingKey::BranchPaymentAccounts).await?;
    let effective = match v.effective {
        Some(e) => Some(one(&state, &ctx, &p, e, payment_accounts_dto).await?),
        None => None,
    };
    let sample = payment_accounts::sample_payment_accounts(&state.directory, p.organization_id())
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(PaymentAccountsSettingsDto {
        effective,
        pending: shaped(&state, &ctx, &p, v.pending, payment_accounts_dto).await?,
        sample: PaymentAccountsValueDto::from_input(&sample)
            .map_err(|e| ctx.err(medina_application::AppError::internal(e)))?,
    }))
}

/// Every branch payment accounts proposal, newest first. Same permissions as reading it.
#[utoipa::path(get, path = "/api/v1/settings/branch-payment-accounts/history", operation_id = "list_branch_payment_accounts_history", tag = "finance", security(("bearer" = [])),
    params(HistoryQuery),
    responses((status = 200, body = PaymentAccountsProposalPage), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn payment_accounts_history(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<HistoryQuery>,
) -> Result<Json<PaymentAccountsProposalPage>, ApiError> {
    let (items, next_before) =
        history_of(&state, &ctx, &p, SettingKey::BranchPaymentAccounts, q).await?;
    let items = shaped(&state, &ctx, &p, items, payment_accounts_dto).await?;
    Ok(Json(PaymentAccountsProposalPage { items, next_before }))
}

/// Drafts a change to the branch payment accounts, with a comment: the whole list. Each
/// account names a branch; one till and one Gulf account per branch; no number twice.
/// Requires `finance.manage` and an `Idempotency-Key`; one change at a time.
#[utoipa::path(post, path = "/api/v1/settings/branch-payment-accounts/proposals", operation_id = "propose_branch_payment_accounts", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = PaymentAccountsProposalRequest,
    responses(
        (status = 201, body = PaymentAccountsProposalDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "PROPOSAL_PENDING or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming each field (`value.accounts[0].number`), or a missing comment"),
    ))]
pub async fn propose_payment_accounts(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<PaymentAccountsProposalRequest>,
) -> Result<(StatusCode, Json<PaymentAccountsProposalDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "settings.branch_payment_accounts.propose",
        "",
        &req,
    )?;
    let input = payment_accounts_input(&ctx, &req.value)?;
    let proposal = payment_accounts::propose_payment_accounts(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &input,
        Some(&req.comment),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(one(&state, &ctx, &p, proposal, payment_accounts_dto).await?),
    ))
}

/// One branch payment accounts proposal. Same permissions as reading the setting.
#[utoipa::path(get, path = "/api/v1/settings/branch-payment-accounts/proposals/{proposal_id}", operation_id = "get_branch_payment_accounts_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path)),
    responses((status = 200, body = PaymentAccountsProposalDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_payment_accounts_proposal(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<PaymentAccountsProposalDto>, ApiError> {
    let proposal = get_one(&state, &ctx, &p, SettingKey::BranchPaymentAccounts, id).await?;
    Ok(Json(
        one(&state, &ctx, &p, proposal, payment_accounts_dto).await?,
    ))
}

/// Edits a draft. Requires `finance.manage` and `expected_version`; the editor can no longer
/// decide it.
#[utoipa::path(patch, path = "/api/v1/settings/branch-payment-accounts/proposals/{proposal_id}", operation_id = "update_branch_payment_accounts_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path)),
    request_body = PaymentAccountsProposalPatch,
    responses(
        (status = 200, body = PaymentAccountsProposalDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update_payment_accounts_proposal(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<PaymentAccountsProposalPatch>,
) -> Result<Json<PaymentAccountsProposalDto>, ApiError> {
    let input = match &req.value {
        Some(v) => Some(payment_accounts_input(&ctx, v)?),
        None => None,
    };
    let proposal = payment_accounts::update_payment_accounts(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        SettingProposalId::from_uuid(id),
        req.expected_version,
        input.as_ref(),
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(
        one(&state, &ctx, &p, proposal, payment_accounts_dto).await?,
    ))
}

/// Submits, approves, rejects (sends back) or withdraws a branch payment accounts proposal:
/// finance proposes, someone else with `finance.approve` decides, never the maker. In force at
/// once.
#[utoipa::path(post, path = "/api/v1/settings/branch-payment-accounts/proposals/{proposal_id}/{step}", operation_id = "step_branch_payment_accounts_proposal", tag = "finance", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path), ("step" = ProposalStepPath, Path), ("Idempotency-Key" = String, Header)),
    request_body = ProposalStepRequest,
    responses(
        (status = 200, body = PaymentAccountsProposalDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn step_payment_accounts(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, ProposalStepPath)>,
    ApiJson(req): ApiJson<ProposalStepRequest>,
) -> Result<Json<PaymentAccountsProposalDto>, ApiError> {
    let proposal = step_one(
        &state,
        &ctx,
        &p,
        &headers,
        SettingKey::BranchPaymentAccounts,
        id,
        step,
        &req,
    )
    .await?;
    Ok(Json(
        one(&state, &ctx, &p, proposal, payment_accounts_dto).await?,
    ))
}

#[derive(Debug, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BranchAccountsQuery {
    pub branch_id: Uuid,
}

/// A branch's own M-Pesa till and Gulf account in force, as staff at its counter see them
/// (empty until approved). Requires `finance.counter` at the branch, or `finance.read`,
/// `finance.manage` or `finance.approve`.
#[utoipa::path(get, path = "/api/v1/finance/payment-accounts", operation_id = "list_branch_payment_accounts", tag = "finance", security(("bearer" = [])),
    params(BranchAccountsQuery),
    responses((status = 200, body = Vec<BranchPaymentAccountDto>), (status = 403, body = ErrorBody)))]
pub async fn branch_payment_accounts(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<BranchAccountsQuery>,
) -> Result<Json<Vec<BranchPaymentAccountDto>>, ApiError> {
    let accounts = payment_accounts::branch_accounts(
        &state.directory,
        &p,
        medina_domain::shared::ids::BranchId::from_uuid(q.branch_id),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(accounts.iter().map(Into::into).collect()))
}
