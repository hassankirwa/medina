//! Import staging (increment 2d.R2, ADR 0011, PRD §14).
//!
//! A file is read once into a run of raw rows, kept exactly as read, so every later step
//! (parsing in 2d.R3, drafts in 2d.R4) can point back at the row it came from. Staging the
//! same file again returns the first run: its SHA-256 identifies it.
//!
//! Permission: `imports.stage` to stage files and read staged runs.

use std::collections::HashSet;

use medina_domain::identity::Permission;
use medina_domain::shared::ids::ImportRunId;
use sha2::{Digest, Sha256};

use crate::context::{Page, Paged};
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::imports::{
    ImportKind, ImportRow, ImportRows, ImportRun, ImportStore, NewImportRun, RowPage, Staged,
};

/// Largest file accepted. The client's list is a few hundred kilobytes.
pub const MAX_FILE_BYTES: usize = 20 * 1024 * 1024;
/// Most records after the header.
pub const MAX_ROWS: usize = 50_000;
/// Most cells in one record.
pub const MAX_COLUMNS: usize = 200;
/// Longest file name, in characters (`import_runs.file_name`).
pub const MAX_FILE_NAME_CHARS: usize = 255;

fn file_error(code: &'static str, message: String) -> AppError {
    AppError::InvalidValue {
        code,
        field: "file".into(),
        message,
    }
}

fn check_file_name(file_name: &str) -> AppResult<()> {
    let chars = file_name.chars().count();
    if chars == 0 || chars > MAX_FILE_NAME_CHARS {
        return Err(AppError::field(
            "file_name",
            format!("must be 1 to {MAX_FILE_NAME_CHARS} characters"),
        ));
    }
    if file_name.trim() != file_name {
        return Err(AppError::field(
            "file_name",
            "must not start or end with spaces",
        ));
    }
    if file_name.contains(['/', '\\']) || file_name.chars().any(char::is_control) {
        return Err(AppError::field(
            "file_name",
            "must be a file name only, without folders or control characters",
        ));
    }
    Ok(())
}

/// 1-based line of a byte offset.
fn line_of(bytes: &[u8], offset: usize) -> usize {
    bytes[..offset].iter().filter(|&&b| b == b'\n').count() + 1
}

/// Line numbers of record starts, counted forward once through the file.
struct Lines<'a> {
    bytes: &'a [u8],
    offset: usize,
    line: usize,
}

impl<'a> Lines<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            offset: 0,
            line: 1,
        }
    }

    /// Line of the record the reader reports at `offset`. The reported offset can sit on the
    /// line break that ended the previous record (CRLF files) or before skipped blank lines,
    /// so line breaks there are stepped over first.
    fn at(&mut self, offset: u64) -> AppResult<i32> {
        let mut start = usize::try_from(offset).map_err(AppError::internal)?;
        while matches!(self.bytes.get(start), Some(b'\r' | b'\n')) {
            start += 1;
        }
        let start = start.max(self.offset).min(self.bytes.len());
        self.line += self.bytes[self.offset..start]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
        self.offset = start;
        i32::try_from(self.line).map_err(AppError::internal)
    }
}

/// Reads a CSV file into a run to stage: UTF-8 (a leading byte-order mark is dropped),
/// comma-separated, quoted cells may hold commas and line breaks, rows may differ in width.
/// The first record names the columns; blank lines are skipped. Cells are kept as read,
/// spaces included. The hash is of the bytes as given, so the same file always matches.
pub fn read_csv(kind: ImportKind, file_name: &str, bytes: &[u8]) -> AppResult<NewImportRun> {
    check_file_name(file_name)?;
    if bytes.is_empty() {
        return Err(AppError::field("file", "the file is empty"));
    }
    if bytes.len() > MAX_FILE_BYTES {
        return Err(file_error(
            "FILE_TOO_LARGE",
            format!(
                "the file is {} bytes; the most accepted is {MAX_FILE_BYTES}",
                bytes.len()
            ),
        ));
    }
    let sha256 = hex::encode(Sha256::digest(bytes));
    let size_bytes = i64::try_from(bytes.len()).map_err(AppError::internal)?;

    // The CSV reader skips a leading UTF-8 byte-order mark itself (tested below).
    let body = bytes;
    if let Err(e) = std::str::from_utf8(body) {
        return Err(file_error(
            "NOT_UTF8",
            format!(
                "line {} is not UTF-8 text; save the file as \"CSV UTF-8\"",
                line_of(body, e.valid_up_to())
            ),
        ));
    }

    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(body);
    let mut lines = Lines::new(body);
    let mut header: Option<Vec<String>> = None;
    let mut rows = Vec::new();
    for record in reader.records() {
        let record = record.map_err(|e| {
            let line = e.position().map_or(0, csv::Position::line);
            file_error(
                "MALFORMED_CSV",
                format!("the file is not valid CSV near line {line}"),
            )
        })?;
        if record.len() > MAX_COLUMNS {
            return Err(file_error(
                "TOO_MANY_COLUMNS",
                format!(
                    "a row has {} cells; the most accepted is {MAX_COLUMNS}",
                    record.len()
                ),
            ));
        }
        let cells: Vec<String> = record.iter().map(str::to_owned).collect();
        if header.is_none() {
            header = Some(check_header(cells)?);
            continue;
        }
        if rows.len() == MAX_ROWS {
            return Err(file_error(
                "TOO_MANY_ROWS",
                format!("the file has more than {MAX_ROWS} rows after the header"),
            ));
        }
        let line = lines.at(record.position().map_or(0, csv::Position::byte))?;
        rows.push(ImportRow {
            row_number: i32::try_from(rows.len() + 1).map_err(AppError::internal)?,
            line,
            cells,
        });
    }
    let Some(header) = header else {
        return Err(AppError::field(
            "file",
            "the first row must name the columns",
        ));
    };
    if rows.is_empty() {
        return Err(AppError::field(
            "file",
            "the file has no rows after the header",
        ));
    }
    Ok(NewImportRun {
        kind,
        file_name: file_name.to_owned(),
        sha256,
        size_bytes,
        header,
        rows,
    })
}

/// The header must name at least one column, and no name twice (ignoring case and the
/// spaces around it), since later steps find columns by name. Blank names are allowed:
/// spreadsheets often export empty trailing columns.
fn check_header(cells: Vec<String>) -> AppResult<Vec<String>> {
    let mut seen = HashSet::new();
    for name in &cells {
        let key = name.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        if !seen.insert(key) {
            return Err(AppError::field(
                "file",
                format!("column \"{}\" appears twice in the header", name.trim()),
            ));
        }
    }
    if seen.is_empty() {
        return Err(AppError::field(
            "file",
            "the first row must name the columns",
        ));
    }
    Ok(cells)
}

/// Stages the client's product list (ADR 0011). Staging a file already staged returns its
/// run with `created: false`.
pub async fn stage_catalogue_list<S: ImportStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    file_name: &str,
    bytes: &[u8],
) -> AppResult<Staged> {
    principal.require(Permission::ImportStage)?;
    let run = read_csv(ImportKind::CatalogueList, file_name, bytes)?;
    store
        .stage(&principal.command(request_id, None), &run)
        .await
}

pub async fn get_run<S: ImportStore>(
    store: &S,
    principal: &Principal,
    run: ImportRunId,
) -> AppResult<ImportRun> {
    principal.require(Permission::ImportStage)?;
    store
        .get_run(principal.organization_id(), run)
        .await?
        .ok_or(AppError::NotFound("import run"))
}

pub async fn list_runs<S: ImportStore>(
    store: &S,
    principal: &Principal,
    page: Page,
) -> AppResult<Paged<ImportRun>> {
    principal.require(Permission::ImportStage)?;
    store.list_runs(principal.organization_id(), page).await
}

/// A run's raw rows in file order. `after` is the last row number already seen.
pub async fn list_rows<S: ImportStore>(
    store: &S,
    principal: &Principal,
    run: ImportRunId,
    limit: Option<u32>,
    after: Option<i32>,
) -> AppResult<ImportRows> {
    principal.require(Permission::ImportStage)?;
    let limit = Page::new(limit, None)?.limit;
    if after.is_some_and(|a| a < 0) {
        return Err(AppError::field("after", "must be a row number"));
    }
    store
        .list_rows(principal.organization_id(), run, RowPage { limit, after })
        .await?
        .ok_or(AppError::NotFound("import run"))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    use medina_domain::identity::{Access, BranchScope};
    use medina_domain::shared::ids::OrganizationId;
    use time::OffsetDateTime;

    use super::*;
    use crate::context::CommandMeta;
    use crate::ports::imports::ImportRunStatus;

    fn read(bytes: &[u8]) -> AppResult<NewImportRun> {
        read_csv(ImportKind::CatalogueList, "list.csv", bytes)
    }

    fn code(result: AppResult<NewImportRun>) -> &'static str {
        match result {
            Err(AppError::InvalidValue { code, .. }) => code,
            other => panic!("expected a coded file error, got {other:?}"),
        }
    }

    fn field(result: AppResult<NewImportRun>) -> (String, String) {
        match result {
            Err(AppError::Validation(errors)) => {
                (errors[0].field.clone(), errors[0].message.clone())
            }
            other => panic!("expected a field error, got {other:?}"),
        }
    }

    fn cells(run: &NewImportRun) -> Vec<Vec<&str>> {
        run.rows
            .iter()
            .map(|r| r.cells.iter().map(String::as_str).collect())
            .collect()
    }

    #[test]
    fn rows_are_kept_as_read_with_their_number_and_line() {
        let run = read(
            b"\xEF\xBB\xBFName,Generic\r\n Panadol 500mg ,Paracetamol\r\n\r\n\"Syrup, 100ml\",\"two\nlines\"\r\nGloves\r\n",
        )
        .expect("valid file");
        assert_eq!(
            run.header,
            ["Name", "Generic"],
            "the byte-order mark is dropped"
        );
        assert_eq!(
            cells(&run),
            [
                vec![" Panadol 500mg ", "Paracetamol"],
                vec!["Syrup, 100ml", "two\nlines"],
                vec!["Gloves"],
            ],
            "cells keep their spaces, quoted commas and line breaks; widths may differ"
        );
        let numbers: Vec<(i32, i32)> = run.rows.iter().map(|r| (r.row_number, r.line)).collect();
        assert_eq!(
            numbers,
            [(1, 2), (2, 4), (3, 6)],
            "row numbers count records; lines point into the file past blank and wrapped lines"
        );
        assert_eq!(run.size_bytes, 84, "every byte, the mark included");
        assert_eq!(run.file_name, "list.csv");
    }

    #[test]
    fn the_hash_is_of_the_file_as_given() {
        let plain = read(b"Name\nPanadol\n").expect("valid");
        assert_eq!(
            plain.sha256,
            hex::encode(Sha256::digest(b"Name\nPanadol\n")),
            "SHA-256 of the exact bytes"
        );
        let with_bom = read(b"\xEF\xBB\xBFName\nPanadol\n").expect("valid");
        assert_ne!(
            with_bom.sha256, plain.sha256,
            "the mark is part of the file"
        );
        assert_eq!(with_bom.rows, plain.rows);
    }

    #[test]
    fn files_that_cannot_be_read_are_refused_with_a_reason() {
        assert_eq!(
            field(read(b"")),
            ("file".into(), "the file is empty".into())
        );
        assert_eq!(code(read(b"Name\nPana\xFFdol\n")), "NOT_UTF8");
        match read(b"Name\nok\nPana\xFFdol\n") {
            Err(AppError::InvalidValue { message, .. }) => {
                assert!(message.starts_with("line 3 "), "{message}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            field(read(b"Name\n")),
            (
                "file".into(),
                "the file has no rows after the header".into()
            )
        );
        assert_eq!(
            field(read(b" , \nPanadol,x\n")),
            ("file".into(), "the first row must name the columns".into())
        );
        assert_eq!(
            field(read(b"Name, name ,\nPanadol,x,y\n")),
            (
                "file".into(),
                "column \"name\" appears twice in the header".into()
            )
        );
    }

    #[test]
    fn a_header_may_have_blank_trailing_columns() {
        let run = read(b"Name,,\nPanadol,,\n").expect("valid");
        assert_eq!(run.header, ["Name", "", ""]);
    }

    #[test]
    fn size_row_and_column_limits_are_enforced() {
        let big = vec![b'a'; MAX_FILE_BYTES + 1];
        assert_eq!(code(read(&big)), "FILE_TOO_LARGE");

        let mut at_limit = String::from("Name\n");
        at_limit.push_str(&"x\n".repeat(MAX_ROWS));
        assert_eq!(
            read(at_limit.as_bytes()).expect("at the limit").rows.len(),
            MAX_ROWS
        );
        at_limit.push_str("x\n");
        assert_eq!(code(read(at_limit.as_bytes())), "TOO_MANY_ROWS");

        let wide = format!("Name\n{}\n", vec!["x"; MAX_COLUMNS + 1].join(","));
        assert_eq!(code(read(wide.as_bytes())), "TOO_MANY_COLUMNS");
        let widest = format!("Name\n{}\n", vec!["x"; MAX_COLUMNS].join(","));
        assert!(read(widest.as_bytes()).is_ok());
    }

    #[test]
    fn file_names_are_names_only() {
        let named = |name: &str| read_csv(ImportKind::CatalogueList, name, b"Name\nx\n");
        assert!(named("Pharmacy list (Nov).csv").is_ok());
        assert!(named(&"a".repeat(MAX_FILE_NAME_CHARS)).is_ok());
        for bad in [
            "",
            "../list.csv",
            "C:\\lists\\list.csv",
            "list\n.csv",
            " list.csv",
            &"a".repeat(MAX_FILE_NAME_CHARS + 1),
        ] {
            assert_eq!(field(named(bad)).0, "file_name", "{bad:?}");
        }
    }

    // -- use cases ------------------------------------------------------------------

    #[derive(Default)]
    struct FakeStore {
        staged: Mutex<Option<(CommandMeta, NewImportRun)>>,
        rows_asked: Mutex<Option<RowPage>>,
    }

    fn run_from(meta: &CommandMeta, new: &NewImportRun) -> ImportRun {
        ImportRun {
            id: ImportRunId::new(),
            kind: new.kind,
            file_name: new.file_name.clone(),
            sha256: new.sha256.clone(),
            size_bytes: new.size_bytes,
            header: new.header.clone(),
            row_count: 1,
            status: ImportRunStatus::Staged,
            version: 1,
            created_by: meta.actor.user_id().expect("a user stages"),
            created_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    impl ImportStore for FakeStore {
        async fn stage(&self, meta: &CommandMeta, run: &NewImportRun) -> AppResult<Staged> {
            *self.staged.lock().expect("lock") = Some((meta.clone(), run.clone()));
            Ok(Staged {
                run: run_from(meta, run),
                created: true,
            })
        }

        async fn get_run(&self, _: OrganizationId, _: ImportRunId) -> AppResult<Option<ImportRun>> {
            Ok(None)
        }

        async fn list_runs(&self, _: OrganizationId, _: Page) -> AppResult<Paged<ImportRun>> {
            Ok(Paged {
                items: Vec::new(),
                next_cursor: None,
            })
        }

        async fn list_rows(
            &self,
            _: OrganizationId,
            _: ImportRunId,
            page: RowPage,
        ) -> AppResult<Option<ImportRows>> {
            *self.rows_asked.lock().expect("lock") = Some(page);
            Ok(Some(ImportRows {
                items: Vec::new(),
                next_after: None,
            }))
        }
    }

    fn with(permissions: &[Permission]) -> Principal {
        Principal::for_tests(Access::new(
            permissions.iter().copied(),
            BranchScope::Only(BTreeSet::new()),
        ))
    }

    #[tokio::test]
    async fn staging_needs_the_stage_permission_and_a_readable_file() {
        let store = FakeStore::default();
        let others = with(&[
            Permission::CatalogueDraft,
            Permission::CatalogueApprove,
            Permission::ImportApprove,
            Permission::ImportCommit,
        ]);
        let refused = stage_catalogue_list(&store, &others, None, "list.csv", b"Name\nx\n").await;
        assert!(
            matches!(refused, Err(AppError::Forbidden(_))),
            "{refused:?}"
        );
        assert!(store.staged.lock().expect("lock").is_none());

        let steward = with(&[Permission::ImportStage]);
        let unreadable = stage_catalogue_list(&store, &steward, None, "list.csv", b"").await;
        assert!(matches!(unreadable, Err(AppError::Validation(_))));
        assert!(
            store.staged.lock().expect("lock").is_none(),
            "nothing is staged"
        );

        let staged = stage_catalogue_list(
            &store,
            &steward,
            Some("req-1".into()),
            "list.csv",
            b"Name\nx\n",
        )
        .await
        .expect("staged");
        assert_eq!(staged.run.kind, ImportKind::CatalogueList);
        let (meta, run) = store.staged.lock().expect("lock").clone().expect("stored");
        assert_eq!(meta.organization_id, steward.organization_id());
        assert_eq!(meta.actor, steward.actor());
        assert_eq!(meta.request_id.as_deref(), Some("req-1"));
        assert!(
            meta.idempotency.is_none(),
            "the file hash is the deduplication"
        );
        assert_eq!(run.kind, ImportKind::CatalogueList);
        assert_eq!(run.rows.len(), 1);
    }

    #[tokio::test]
    async fn reading_runs_needs_the_stage_permission() {
        let store = FakeStore::default();
        let reader = with(&[Permission::CatalogueRead, Permission::ImportApprove]);
        let id = ImportRunId::new();
        assert!(matches!(
            get_run(&store, &reader, id).await,
            Err(AppError::Forbidden(_))
        ));
        assert!(matches!(
            list_runs(&store, &reader, Page::new(None, None).expect("page")).await,
            Err(AppError::Forbidden(_))
        ));
        assert!(matches!(
            list_rows(&store, &reader, id, None, None).await,
            Err(AppError::Forbidden(_))
        ));

        let steward = with(&[Permission::ImportStage]);
        assert_eq!(
            get_run(&store, &steward, id).await,
            Err(AppError::NotFound("import run"))
        );
        assert!(
            list_runs(&store, &steward, Page::new(None, None).expect("page"))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn row_pages_are_bounded() {
        let store = FakeStore::default();
        let steward = with(&[Permission::ImportStage]);
        let id = ImportRunId::new();
        list_rows(&store, &steward, id, None, Some(40))
            .await
            .expect("page");
        assert_eq!(
            *store.rows_asked.lock().expect("lock"),
            Some(RowPage {
                limit: Page::DEFAULT_LIMIT,
                after: Some(40)
            })
        );
        for limit in [0, Page::MAX_LIMIT + 1] {
            assert!(matches!(
                list_rows(&store, &steward, id, Some(limit), None).await,
                Err(AppError::Validation(_))
            ));
        }
        assert!(matches!(
            list_rows(&store, &steward, id, None, Some(-1)).await,
            Err(AppError::Validation(_))
        ));
    }
}
