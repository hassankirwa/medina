-- Employee list imports (plan `four_imports_plan`, section 5): a second kind of
-- `list_import_runs`. A created invitation names its run in its audit event.

ALTER TABLE list_import_runs
    DROP CONSTRAINT list_import_runs_kind_check,
    ADD CONSTRAINT list_import_runs_kind_check CHECK (kind IN ('suppliers', 'employees'));
