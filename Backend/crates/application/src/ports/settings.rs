//! Governed settings store (ADR 0007).

use medina_domain::settings::{ProposalAction, ProposalStatus, SettingKey};
use medina_domain::shared::ids::{OrganizationId, SettingProposalId, UserId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::context::CommandMeta;
use crate::error::AppResult;

/// A proposed change to a setting; approved, it is the setting's version from
/// `effective_from` until the next approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingProposal {
    pub id: SettingProposalId,
    pub key: SettingKey,
    /// Per organization and key, from 1.
    pub number: i32,
    pub status: ProposalStatus,
    /// The whole value, canonical for its key.
    pub value: serde_json::Value,
    /// Why the change is proposed.
    pub comment: String,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub submitted_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    /// Who approved, rejected or withdrew it.
    pub decided_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub effective_from: Option<OffsetDateTime>,
    /// The version in force when this one was approved.
    pub replaces_id: Option<SettingProposalId>,
    pub version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProposal {
    pub key: SettingKey,
    pub value: serde_json::Value,
    pub comment: String,
}

/// Changes to a draft; `None` keeps a field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProposalChanges {
    pub value: Option<serde_json::Value>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalStep {
    pub action: ProposalAction,
    pub comment: Option<String>,
}

/// A page of proposals, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalPage {
    pub items: Vec<SettingProposal>,
    pub next_before: Option<SettingProposalId>,
}

pub trait SettingsStore: Send + Sync {
    /// A draft, numbered; refused (`PROPOSAL_PENDING`) while another proposal for the key is
    /// a draft or submitted.
    fn create_proposal(
        &self,
        meta: &CommandMeta,
        new: &NewProposal,
    ) -> impl Future<Output = AppResult<SettingProposal>> + Send;

    /// Only a draft.
    fn update_proposal(
        &self,
        meta: &CommandMeta,
        id: SettingProposalId,
        expected_version: i32,
        changes: &ProposalChanges,
    ) -> impl Future<Output = AppResult<SettingProposal>> + Send;

    /// Under a lock on the proposal. A decision (approve, reject) by anyone who drafted,
    /// edited or submitted it is `SELF_APPROVAL`. Approving makes it the version in force.
    fn step_proposal(
        &self,
        meta: &CommandMeta,
        id: SettingProposalId,
        step: &ProposalStep,
    ) -> impl Future<Output = AppResult<SettingProposal>> + Send;

    fn get_proposal(
        &self,
        organization: OrganizationId,
        id: SettingProposalId,
    ) -> impl Future<Output = AppResult<Option<SettingProposal>>> + Send;

    /// The version in force: the latest approved.
    fn effective(
        &self,
        organization: OrganizationId,
        key: SettingKey,
    ) -> impl Future<Output = AppResult<Option<SettingProposal>>> + Send;

    /// Drafts and submitted proposals, oldest first.
    fn pending(
        &self,
        organization: OrganizationId,
        key: SettingKey,
    ) -> impl Future<Output = AppResult<Vec<SettingProposal>>> + Send;

    /// Every proposal of the key, newest first.
    fn history(
        &self,
        organization: OrganizationId,
        key: SettingKey,
        before: Option<SettingProposalId>,
        limit: u32,
    ) -> impl Future<Output = AppResult<ProposalPage>> + Send;
}
