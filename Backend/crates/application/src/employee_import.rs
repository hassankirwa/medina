//! Employee list import (plan `four_imports_plan`, section 5), working as the supplier import
//! does: a file is checked first and the check kept as a run; applying the run invites the ok
//! rows, and the rows the person confirmed, in one transaction.
//!
//! An invitation is all a row creates: the person still needs a Keycloak account with the same
//! verified email. Someone who already has access is left out, and their access never changed.
//! A row giving wide access (`WIDE_ROLES`, or every branch) is never invited unconfirmed.
//!
//! Checking and applying both need `identity.user.manage`, as a single invitation does.

use std::collections::{BTreeMap, BTreeSet};

use medina_domain::identity::Permission;
use medina_domain::sales::customers::name_key;
use medina_domain::shared::ids::ListImportRunId;
use sha2::{Digest, Sha256};

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::identity::members::{AccessInput, new_invitation};
use crate::list_file::{
    EXAMPLE_ROW, ListShape, Values, is_example, read_list, unknown_confirmations,
};
use crate::ports::customer_import::{ImportRowStatus, ImportRunStatus, RowError};
use crate::ports::employee_import::{
    EmployeeApplyAction, EmployeeImportRow, EmployeeImportRun, EmployeeImportStore,
    EmployeeImportSummary, KnownEmployee, NewEmployeeImport,
};
use crate::ports::store::{Branch, InviteMember, MembershipStatus, OrganizationStore};
use crate::price_import::squash;

/// The columns an import reads, in template order, and their heading in the template.
const COLUMNS: [(&str, &str); 8] = [
    ("name", "Full name"),
    ("email", "Email"),
    ("phone", "Phone"),
    ("department", "Department"),
    ("job_title", "Job title"),
    ("branch", "Branch"),
    ("role", "Role in the system"),
    ("training", "Joining the January training?"),
];

const LIST: ListShape = ListShape {
    fields: &[
        "name",
        "email",
        "phone",
        "department",
        "job_title",
        "branch",
        "role",
        "training",
    ],
    aliases,
    subject: "employee",
};

/// Other names a column is recognised by (squashed). The roles guide beside the list, headed
/// "Role (guide)", must never be read as the role.
fn aliases(field: &str) -> &'static [&'static str] {
    match field {
        "name" => &["fullname", "employeename", "employee"],
        "email" => &["emailaddress"],
        "phone" => &["phonenumber", "telephone", "mobile"],
        "job_title" => &["job", "position"],
        "branch" => &["branchname"],
        "role" => &["roleinthesystem", "systemrole"],
        "training" => &["joiningthejanuarytraining", "joiningthetraining"],
        _ => &[],
    }
}

/// The roles a file may give, as the template names them. A super administrator is only ever
/// made one at a time.
const ROLES: [(&str, &str); 12] = [
    ("Telesales agent", "telesales_agent"),
    ("Sales clerk", "sales_clerk"),
    ("Sales supervisor", "sales_supervisor"),
    ("Procurement officer", "procurement_officer"),
    ("Receiving clerk", "receiving_clerk"),
    ("Receiving verifier", "receiving_verifier"),
    ("Warehouse operator", "warehouse_operator"),
    ("Branch operator", "branch_operator"),
    ("Head of branch", "branch_manager"),
    ("Finance officer", "finance_officer"),
    ("Director", "director"),
    ("System administrator", "system_admin"),
];

/// Roles that reach the whole company: the money, every approval, or everyone's access.
const WIDE_ROLES: [&str; 3] = ["finance_officer", "director", "system_admin"];

const NO_ACCESS: &str = "Does not use the system";

/// A template file: the columns an import reads and one example row, which it refuses.
fn template() -> AppResult<Vec<u8>> {
    let mut w = csv::Writer::from_writer(Vec::new());
    w.write_record(COLUMNS.map(|(_, heading)| heading))
        .map_err(AppError::internal)?;
    w.write_record([
        "EXAMPLE: Jane Example",
        "jane@example.test",
        "0700 000 001",
        "Sales",
        "Telesales",
        "Nairobi",
        "Telesales agent",
        "Yes",
    ])
    .map_err(AppError::internal)?;
    w.into_inner().map_err(AppError::internal)
}

/// A branch by its name; an ending in brackets is not needed ("Kakamega (dev)"). Never by
/// code: the same code is a different town on different systems.
fn branch_named<'a>(branches: &'a [Branch], raw: &str) -> Result<&'a Branch, String> {
    let wanted = squash(raw);
    let active = || branches.iter().filter(|b| b.active);
    let found: Vec<&Branch> = active().filter(|b| squash(&b.name) == wanted).collect();
    let found = if found.is_empty() {
        active()
            .filter(|b| squash(b.name.split('(').next().unwrap_or_default()) == wanted)
            .collect()
    } else {
        found
    };
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err(format!("no branch is called \"{raw}\"")),
        _ => Err(format!("more than one branch is called \"{raw}\"")),
    }
}

struct ReadRow {
    invite: Option<InviteMember>,
    errors: Vec<RowError>,
    notes: Vec<String>,
    confirm: Vec<String>,
    /// The person does not use the system.
    no_access: bool,
}

fn read_row(branches: &[Branch], values: &Values) -> ReadRow {
    let get = |f: &str| values.get(f).map(|v| v.trim()).unwrap_or_default();
    let mut read = ReadRow {
        invite: None,
        errors: Vec::new(),
        notes: Vec::new(),
        confirm: Vec::new(),
        no_access: false,
    };
    let mut errors: Vec<RowError> = Vec::new();
    let mut err = |field: &str, message: String| {
        errors.push(RowError {
            field: field.into(),
            message,
        });
    };
    let name = get("name");
    // The template's example has no code to say so: its name starts with it.
    if name.split(':').next().is_some_and(is_example) {
        err("name", EXAMPLE_ROW.into());
        read.errors = errors;
        return read;
    }
    if squash(get("role")) == squash(NO_ACCESS) {
        read.no_access = true;
        return read;
    }

    let role = match get("role") {
        "" => {
            err(
                "role",
                format!("is required: choose a role, or \"{NO_ACCESS}\""),
            );
            None
        }
        raw => {
            let found = ROLES.iter().find(|(n, _)| squash(n) == squash(raw));
            if found.is_none() {
                err("role", format!("\"{raw}\" is not a role in the list"));
            }
            found
        }
    };
    let all_branches = squash(get("branch")) == "allbranches";
    let branch = match get("branch") {
        "" => {
            err("branch", "is required".into());
            None
        }
        _ if all_branches => None,
        raw => branch_named(branches, raw)
            .map_err(|m| err("branch", m))
            .ok(),
    };
    // A person's email is checked even when the role or branch is wrong, to name every error.
    let invite = new_invitation(
        get("email"),
        name,
        &AccessInput {
            roles: role.iter().map(|(_, code)| (*code).to_string()).collect(),
            all_branches,
            branch_ids: branch.iter().map(|b| b.id).collect(),
        },
    );
    match invite {
        Ok(invite) => read.invite = Some(invite),
        Err(found) => {
            for e in found {
                match e.field.as_str() {
                    "display_name" => err("name", e.message),
                    // Said above, in the file's words.
                    "roles" if role.is_none() => {}
                    field => err(field, e.message),
                }
            }
        }
    }
    match squash(get("training")).as_str() {
        "" | "yes" | "no" => {}
        _ => read
            .notes
            .push("the training answer is neither Yes nor No".into()),
    }
    if let Some((name, code)) = role
        && WIDE_ROLES.contains(code)
    {
        read.confirm
            .push(format!("{name} reaches the whole company"));
    }
    if all_branches {
        read.confirm
            .push("every branch, including ones opened later".into());
    }
    if !errors.is_empty() {
        read.invite = None;
    }
    read.errors = errors;
    read
}

/// Reads and checks every row against the people with access and the rows before it. A row
/// with nothing in the columns read is no person: the roles guide runs beside the list.
fn check_rows(
    known: &[KnownEmployee],
    branches: &[Branch],
    values: Vec<(u32, Values)>,
) -> Vec<(EmployeeImportRow, Option<InviteMember>)> {
    let by_email: BTreeMap<String, &KnownEmployee> =
        known.iter().map(|k| (k.email.to_lowercase(), k)).collect();
    let mut by_name: BTreeMap<String, &KnownEmployee> = BTreeMap::new();
    for k in known {
        by_name.entry(name_key(&k.name)).or_insert(k);
    }
    let mut seen_emails: BTreeMap<String, u32> = BTreeMap::new();
    let mut seen_names: BTreeMap<String, u32> = BTreeMap::new();
    values
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(row, values)| {
            let read = read_row(branches, &values);
            let mut checked = EmployeeImportRow {
                row,
                values,
                status: ImportRowStatus::Ok,
                errors: read.errors,
                notes: read.notes,
                confirm: Vec::new(),
                left_out: None,
                outcome: None,
            };
            if read.no_access {
                checked.status = ImportRowStatus::Existing;
                checked.left_out = Some("does not use the system".into());
                return (checked, None);
            }
            let Some(invite) = read.invite else {
                checked.status = ImportRowStatus::Error;
                return (checked, None);
            };
            let email = invite.email.to_lowercase();
            if let Some(first) = seen_emails.get(&email) {
                checked.status = ImportRowStatus::Error;
                checked.errors.push(RowError {
                    field: "email".into(),
                    message: format!("row {first} has the same email"),
                });
                return (checked, None);
            }
            seen_emails.insert(email.clone(), row);
            if let Some(k) = by_email.get(&email) {
                checked.status = ImportRowStatus::Existing;
                checked.left_out = Some(match k.status {
                    MembershipStatus::Active => {
                        format!("{} already has access; it is not changed", k.name)
                    }
                    MembershipStatus::Suspended => {
                        format!(
                            "{} already has access, now suspended; it is not changed",
                            k.name
                        )
                    }
                });
                return (checked, None);
            }
            checked.confirm = read.confirm;
            let key = name_key(&invite.display_name);
            if !key.is_empty() {
                if let Some(k) = by_name.get(&key) {
                    checked
                        .confirm
                        .push(format!("{} ({}) has the same name", k.name, k.email));
                }
                if let Some(first) = seen_names.get(&key) {
                    checked
                        .confirm
                        .push(format!("row {first} has the same name"));
                }
                seen_names.entry(key).or_insert(row);
            }
            if !checked.confirm.is_empty() {
                checked.status = ImportRowStatus::Duplicate;
            }
            (checked, Some(invite))
        })
        .collect()
}

/// Reads an employee list file and checks every row; the check is kept as a run to apply.
pub async fn check_import<S: EmployeeImportStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    file_name: &str,
    bytes: &[u8],
) -> AppResult<EmployeeImportRun> {
    principal.require(Permission::UserManage)?;
    let org = principal.organization_id();
    let file = read_list(&LIST, file_name, bytes)?;
    let known = store.known_employees(org).await?;
    let branches = store.list_branches(org).await?;
    let rows = check_rows(&known, &branches, file.rows)
        .into_iter()
        .map(|(r, _)| r)
        .collect();
    store
        .save_employee_import(
            &principal.command(request_id, None),
            &NewEmployeeImport {
                file_name: file_name.trim().to_string(),
                file_sha256: hex::encode(Sha256::digest(bytes)),
                sheet: file.sheet,
                columns: file.columns,
                rows,
            },
        )
        .await
}

/// Applies a checked run: each row is checked again, then the ok rows and the rows to confirm
/// that `confirmed` names (row numbers) are invited, in one transaction.
pub async fn apply_import<S: EmployeeImportStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: ListImportRunId,
    confirmed: &[u32],
) -> AppResult<EmployeeImportRun> {
    principal.require(Permission::UserManage)?;
    let org = principal.organization_id();
    let run = get_import(store, principal, id).await?;
    let meta = principal.command(request_id, Some(idempotency));
    if run.status == ImportRunStatus::Applied {
        return store.apply_employee_import(&meta, id, &[], &[]).await;
    }
    let confirmed: BTreeSet<u32> = confirmed.iter().copied().collect();
    if let Some(rows) =
        unknown_confirmations(run.rows.iter().map(|r| (r.row, r.status)), &confirmed)
    {
        return Err(AppError::field(
            "confirm_rows",
            format!("rows {rows} are not waiting to be confirmed"),
        ));
    }
    let skip = |reason: String| EmployeeApplyAction::Skip { reason };
    let known = store.known_employees(org).await?;
    let branches = store.list_branches(org).await?;
    let values = run.rows.iter().map(|r| (r.row, r.values.clone())).collect();
    let actions: Vec<EmployeeApplyAction> = check_rows(&known, &branches, values)
        .into_iter()
        .zip(&run.rows)
        .map(|((row, invite), seen)| match (row.status, invite) {
            (ImportRowStatus::Ok, Some(i)) => EmployeeApplyAction::Invite(Box::new(i)),
            // What the person confirmed is what they saw: a new reason needs a new check.
            (ImportRowStatus::Duplicate, Some(i))
                if confirmed.contains(&row.row)
                    && row.confirm.iter().all(|c| seen.confirm.contains(c)) =>
            {
                EmployeeApplyAction::Invite(Box::new(i))
            }
            (ImportRowStatus::Duplicate, _) => {
                skip(format!("not confirmed: {}", row.confirm.join("; ")))
            }
            (ImportRowStatus::Existing, _) => {
                skip(row.left_out.unwrap_or_else(|| "already has access".into()))
            }
            _ => skip("has errors: fix the file and import it again".into()),
        })
        .collect();
    store
        .apply_employee_import(&meta, id, &known, &actions)
        .await
}

pub async fn get_import<S: EmployeeImportStore>(
    store: &S,
    principal: &Principal,
    id: ListImportRunId,
) -> AppResult<EmployeeImportRun> {
    principal.require(Permission::UserManage)?;
    store
        .get_employee_import(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("employee import"))
}

pub async fn list_imports<S: EmployeeImportStore>(
    store: &S,
    principal: &Principal,
    page: Page,
) -> AppResult<Paged<EmployeeImportSummary>> {
    principal.require(Permission::UserManage)?;
    store
        .list_employee_imports(principal.organization_id(), page)
        .await
}

/// The template, for those who check files.
pub fn template_for(principal: &Principal) -> AppResult<Vec<u8>> {
    principal.require(Permission::UserManage)?;
    template()
}

#[cfg(test)]
mod tests {
    use super::*;
    use medina_domain::organization::BranchKind;
    use medina_domain::shared::ids::{BranchId, UserId};
    use time::OffsetDateTime;

    fn branch(name: &str, active: bool) -> Branch {
        Branch {
            id: BranchId::new(),
            code: "BR-A".into(),
            name: name.into(),
            kind: BranchKind::Branch,
            timezone: "Africa/Nairobi".into(),
            active,
            version: 1,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    fn known(email: &str, name: &str) -> KnownEmployee {
        KnownEmployee {
            id: UserId::new(),
            email: email.into(),
            name: name.into(),
            status: MembershipStatus::Active,
        }
    }

    const HEADER: &str = "Full name,Email,Phone,Department,Job title,Branch,Role in the system,Joining the January training?,,Role (guide),What they do\n";

    fn check(
        known: &[KnownEmployee],
        branches: &[Branch],
        rows: &str,
    ) -> Vec<(EmployeeImportRow, Option<InviteMember>)> {
        let file =
            read_list(&LIST, "employees.csv", format!("{HEADER}{rows}").as_bytes()).expect("read");
        check_rows(known, branches, file.rows)
    }

    #[test]
    fn the_template_is_read_whole_and_its_example_refused() {
        let file = read_list(&LIST, "t.csv", &template().expect("template")).expect("read");
        let fields: Vec<_> = file.columns.iter().map(|c| c.field.as_deref()).collect();
        assert_eq!(fields, COLUMNS.map(|(f, _)| Some(f)));
        assert_eq!(LIST.fields, COLUMNS.map(|(f, _)| f));
        let checked = check_rows(&[], &[branch("Nairobi", true)], file.rows);
        assert_eq!(checked[0].0.status, ImportRowStatus::Error);
        assert_eq!(checked[0].0.errors[0].message, EXAMPLE_ROW);
    }

    #[test]
    fn the_roles_guide_beside_the_list_is_no_person_and_no_role() {
        let nairobi = [branch("Nairobi", true)];
        let checked = check(
            &[],
            &nairobi,
            "Test Person One,one@example.test,,Sales,Telesales,Nairobi,Telesales agent,Yes,,Director,Sees all\n\
             ,,,,,,,,,Director,Sees every branch\n",
        );
        assert_eq!(checked.len(), 1);
        let invite = checked[0].1.as_ref().expect("invite");
        assert_eq!(invite.access.roles, ["telesales_agent"]);
        assert_eq!(invite.access.branch_ids, [nairobi[0].id]);
        assert!(!invite.access.all_branches);
    }

    #[test]
    fn branches_go_by_name_never_by_code() {
        let branches = [
            branch("Kakamega (dev)", true),
            branch("Mombasa", false),
            branch("Nandi (a)", true),
            branch("Nandi (b)", true),
        ];
        assert_eq!(
            branch_named(&branches, " kakamega").expect("found").id,
            branches[0].id
        );
        for raw in ["BR-A", "Mombasa", "Nandi", "Kaka"] {
            assert!(branch_named(&branches, raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn wide_access_waits_to_be_confirmed() {
        let checked = check(
            &[],
            &[branch("Nairobi", true)],
            "Test One,1@example.test,,,,Nairobi,Director,\n\
             Test Two,2@example.test,,,,All branches,Sales clerk,\n\
             Test Three,3@example.test,,,,Nairobi,Finance officer,\n\
             Test Four,4@example.test,,,,Nairobi,System administrator,\n\
             Test Five,5@example.test,,,,Nairobi,Head of branch,\n\
             Test Six,6@example.test,,,,Nairobi,Super administrator,\n",
        );
        let status: Vec<_> = checked.iter().map(|(r, _)| r.status).collect();
        use ImportRowStatus::{Duplicate, Error, Ok};
        assert_eq!(
            status,
            [Duplicate, Duplicate, Duplicate, Duplicate, Ok, Error]
        );
        let two = checked[1].1.as_ref().expect("invite");
        assert!(two.access.all_branches && two.access.branch_ids.is_empty());
    }

    #[test]
    fn what_is_wrong_is_named_by_its_column() {
        let checked = check(
            &[],
            &[branch("Nairobi", true)],
            ",not-an-email,,,,Atlantis,Boss,maybe\n\
             Test Two,two@example.test,,,,,,\n",
        );
        let fields = |i: usize| -> Vec<&str> {
            checked[i]
                .0
                .errors
                .iter()
                .map(|e| e.field.as_str())
                .collect()
        };
        assert_eq!(fields(0), ["role", "branch", "email", "name"]);
        assert_eq!(fields(1), ["role", "branch"]);
        assert!(checked.iter().all(|(_, i)| i.is_none()));
    }

    #[test]
    fn rows_are_compared_with_people_and_with_each_other() {
        let checked = check(
            &[
                known("old@example.test", "Test Old"),
                known("x@example.test", "Test Twin"),
            ],
            &[branch("Nairobi", true)],
            "New Name,OLD@example.test,,,,Nairobi,Director,\n\
             Test Twin,twin@example.test,,,,Nairobi,Sales clerk,\n\
             Test Three,three@example.test,,,,Nairobi,Sales clerk,\n\
             Someone Else,Three@example.test,,,,Nairobi,Sales clerk,\n\
             Test Three,other@example.test,,,,Nairobi,Sales clerk,\n\
             Test Cleaner,,,,,Nairobi,Does not use the system,\n",
        );
        let status: Vec<_> = checked.iter().map(|(r, _)| r.status).collect();
        use ImportRowStatus::{Duplicate, Error, Existing, Ok};
        assert_eq!(
            status,
            [Existing, Duplicate, Ok, Error, Duplicate, Existing]
        );
        assert_eq!(checked[4].0.confirm, ["row 4 has the same name"]);
    }
}
