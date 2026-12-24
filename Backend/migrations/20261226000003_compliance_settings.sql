-- Compliance and codes (warehouse plan section 9, Phase 1): GS1, PPB and eTIMS settings for the
-- organization and for each site, their history, per-site feature flags, labels that keep the
-- codes they were issued with, and the two-person go-live request.
--
-- Unlike governed settings (ADR 0007) these are edited by an admin directly (plan 9.1), but
-- never overwritten silently: every change writes a history row with old value, new value,
-- who, when and why (plan 9.3). Values here are GS1's example prefix 952 and `DEMO-` codes:
-- the go-live check refuses while any remains (plan 9.6).

INSERT INTO permissions (code, scope, description) VALUES
    ('compliance.read', 'organization',
     'View compliance and code settings (GS1, PPB, eTIMS), site details, history, labels and the go-live checklist'),
    ('compliance.manage', 'organization',
     'Change compliance and code settings, site details and feature flags; issue labels; ask for or approve going live');

-- Plan 9.1: only an admin edits; the superintendent pharmacist (quality) and finance view.
-- The super administrator receives both through the trigger of migration 20261205000001.
INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('system_admin', 'compliance.read'),
    ('system_admin', 'compliance.manage'),
    ('quality_officer', 'compliance.read'),
    ('finance_officer', 'compliance.read'),
    ('director', 'compliance.read'),
    ('auditor', 'compliance.read');

-- GS1 mod-10 for a key of any length (GLN 13, SSCC 18); same as `gs1::check_digit_ok`.
-- `gtin_check_digit_ok` takes GTIN lengths only. Schema-qualified so a restore can call it.
CREATE FUNCTION public.gs1_check_digit_ok(digits text) RETURNS boolean
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $$
    SELECT CASE WHEN digits ~ '^[0-9]{2,30}$' THEN
        (10 - (SELECT sum(substr(digits, length(digits) - i, 1)::int
                          * CASE WHEN i % 2 = 1 THEN 3 ELSE 1 END)
               FROM generate_series(1, length(digits) - 1) AS i) % 10) % 10
            = right(digits, 1)::int
    ELSE false END;
$$;

-- One row per organization; the column defaults are the plan's demo values (section 9).
CREATE TABLE organization_compliance (
    organization_id                   uuid         PRIMARY KEY REFERENCES organizations (id),
    gs1_mode                          text         NOT NULL DEFAULT 'demo' CHECK (gs1_mode IN ('demo', 'live')),
    -- Text: a GS1 number never loses its leading zeros (plan 7, rule 5).
    gs1_company_prefix                text         NOT NULL DEFAULT '9521234' CHECK (gs1_company_prefix ~ '^[0-9]{6,12}$'),
    gs1_sscc_extension_digit          smallint     NOT NULL DEFAULT 3 CHECK (gs1_sscc_extension_digit BETWEEN 0 AND 9),
    -- The next SSCC serial: moves up only (trigger below), never reused (plan 7, rule 6).
    gs1_sscc_next_serial              bigint       NOT NULL DEFAULT 1001 CHECK (gs1_sscc_next_serial > 0),
    gs1_require_pack_serial           boolean      NOT NULL DEFAULT false,
    ppb_reporting_mode                text         NOT NULL DEFAULT 'off' CHECK (ppb_reporting_mode IN ('off', 'export', 'api')),
    etims_environment                 text         NOT NULL DEFAULT 'sandbox' CHECK (etims_environment IN ('sandbox', 'production')),
    storage_ambient_max_c             numeric(4,1) NOT NULL DEFAULT 30,
    storage_max_humidity              numeric(4,1) NOT NULL DEFAULT 75 CHECK (storage_max_humidity BETWEEN 0 AND 100),
    storage_cold_min_c                numeric(4,1) NOT NULL DEFAULT 2,
    storage_cold_max_c                numeric(4,1) NOT NULL DEFAULT 8,
    storage_readings_per_day          smallint     NOT NULL DEFAULT 2 CHECK (storage_readings_per_day BETWEEN 1 AND 48),
    calibration_interval_months       smallint     NOT NULL DEFAULT 12 CHECK (calibration_interval_months BETWEEN 1 AND 120),
    mapping_repeat_months             smallint     NOT NULL DEFAULT 24 CHECK (mapping_repeat_months BETWEEN 1 AND 120),
    self_inspection_per_year          smallint     NOT NULL DEFAULT 2 CHECK (self_inspection_per_year BETWEEN 1 AND 12),
    -- Days before a date to warn, largest first.
    licence_warn_days                 integer[]    NOT NULL DEFAULT '{90,60,30,7}',
    expiry_warn_days                  integer[]    NOT NULL DEFAULT '{180,90,30}',
    picking_round_up_percent          numeric(5,2) NOT NULL DEFAULT 10 CHECK (picking_round_up_percent BETWEEN 0 AND 100),
    records_retention_years_narcotics smallint     NOT NULL DEFAULT 5 CHECK (records_retention_years_narcotics BETWEEN 1 AND 50),
    records_retention_years_stock     smallint     NOT NULL DEFAULT 2 CHECK (records_retention_years_stock BETWEEN 1 AND 50),
    records_retention_years_sales     smallint     NOT NULL DEFAULT 5 CHECK (records_retention_years_sales BETWEEN 1 AND 50),
    -- Hall sizes and bins checked against real measurements (plan 9.6; set once the site is measured).
    layout_confirmed                  boolean      NOT NULL DEFAULT false,
    version                           integer      NOT NULL DEFAULT 1 CHECK (version > 0),
    updated_by                        uuid         REFERENCES users (id),
    updated_at                        timestamptz  NOT NULL DEFAULT now(),
    CONSTRAINT organization_compliance_cold_range CHECK (storage_cold_min_c < storage_cold_max_c),
    -- Plan 9.5: in demo mode PPB reporting and production eTIMS are blocked.
    CONSTRAINT organization_compliance_demo_blocks CHECK (
        gs1_mode = 'live' OR (ppb_reporting_mode = 'off' AND etims_environment = 'sandbox'))
);

INSERT INTO organization_compliance (organization_id) SELECT id FROM organizations;

-- Plan 9.6: going back to demo once live is refused; the SSCC counter only moves up.
CREATE FUNCTION guard_organization_compliance() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.gs1_mode = 'live' AND NEW.gs1_mode = 'demo' THEN
        RAISE EXCEPTION 'going back to demo mode once live is not allowed'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'organization_compliance_no_demo_after_live';
    END IF;
    IF NEW.gs1_sscc_next_serial < OLD.gs1_sscc_next_serial THEN
        RAISE EXCEPTION 'the SSCC serial counter only moves up'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'organization_compliance_sscc_up_only';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER organization_compliance_guard BEFORE UPDATE ON organization_compliance
    FOR EACH ROW EXECUTE FUNCTION guard_organization_compliance();

CREATE TRIGGER organization_compliance_no_delete BEFORE DELETE ON organization_compliance
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- A site's codes and licences (plan 5 and 9, "Settings for each site"). One row per branch;
-- `branches.code` stays the permanent system key, `site_code` is the short label code (D18).
-- PPB and Practice/Facility 360 fields are free text until real formats are known (plan 9).
CREATE TABLE branch_compliance (
    organization_id         uuid        NOT NULL,
    branch_id               uuid        PRIMARY KEY,
    -- HQ is two letters; branches three (their bin codes start with it: plan 6).
    site_code               text        NOT NULL CHECK (site_code ~ '^[A-Z]{2,3}$'),
    -- Printed in large letters beside the code on every label.
    town                    text        NOT NULL CHECK (length(btrim(town)) BETWEEN 1 AND 100),
    legal_name              text        CHECK (legal_name IS NULL OR length(btrim(legal_name)) BETWEEN 1 AND 200),
    gln                     text        CHECK (gln IS NULL OR (gln ~ '^[0-9]{13}$' AND public.gs1_check_digit_ok(gln))),
    etims_branch_id         text        CHECK (etims_branch_id IS NULL OR etims_branch_id ~ '^[0-9A-Za-z]{1,10}$'),
    ppb_licence_no          text        CHECK (ppb_licence_no IS NULL OR length(btrim(ppb_licence_no)) BETWEEN 1 AND 100),
    ppb_licence_expires_on  date,
    facility_360_id         text        CHECK (facility_360_id IS NULL OR length(btrim(facility_360_id)) BETWEEN 1 AND 100),
    pharmacist_name         text        CHECK (pharmacist_name IS NULL OR length(btrim(pharmacist_name)) BETWEEN 1 AND 200),
    pharmacist_registration text        CHECK (pharmacist_registration IS NULL OR length(btrim(pharmacist_registration)) BETWEEN 1 AND 100),
    practice_360_id         text        CHECK (practice_360_id IS NULL OR length(btrim(practice_360_id)) BETWEEN 1 AND 100),
    -- Dispatch route letter and stop (plan 5: proposals, editable). No stop: on premises.
    route_code              text        CHECK (route_code IS NULL OR route_code ~ '^[A-Z]$'),
    route_stop              smallint    CHECK (route_stop IS NULL OR route_stop BETWEEN 1 AND 99),
    version                 integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    updated_by              uuid        REFERENCES users (id),
    updated_at              timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    CONSTRAINT branch_compliance_site_code_unique UNIQUE (organization_id, site_code),
    -- Plan 9.2: no two sites share a GLN or an eTIMS ID.
    CONSTRAINT branch_compliance_gln_unique UNIQUE (organization_id, gln),
    CONSTRAINT branch_compliance_etims_unique UNIQUE (organization_id, etims_branch_id),
    CONSTRAINT branch_compliance_stop_needs_route CHECK (route_stop IS NULL OR route_code IS NOT NULL)
);

CREATE TRIGGER branch_compliance_no_delete BEFORE DELETE ON branch_compliance
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- Each phase of the warehouse plan sits behind a flag switched per site (plan 14). No row is off.
CREATE TABLE site_feature_flags (
    organization_id uuid        NOT NULL,
    branch_id       uuid        NOT NULL,
    flag            text        NOT NULL CHECK (flag IN (
        'bins', 'scanning', 'receiving_qa', 'putaway', 'pick_pack', 'dispatch',
        'returns_recalls', 'temperature')),
    enabled         boolean     NOT NULL,
    updated_by      uuid        REFERENCES users (id),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (branch_id, flag),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id)
);

-- Plan 9.3: every change, never overwritten. `setting` is the key (`gs1.company_prefix`,
-- `site.gln`, `feature.bins`…); `branch_id` is set for site settings and flags.
CREATE TABLE compliance_settings_history (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    branch_id       uuid,
    setting         text        NOT NULL CHECK (setting ~ '^[a-z0-9_]+(\.[a-z0-9_]+)+$'),
    old_value       text,
    new_value       text,
    reason          text        NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 1000),
    changed_by      uuid        REFERENCES users (id),
    changed_at      timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id)
);

CREATE INDEX compliance_settings_history_idx
    ON compliance_settings_history (organization_id, changed_at DESC, id DESC);
CREATE INDEX compliance_settings_history_branch_idx
    ON compliance_settings_history (organization_id, branch_id, changed_at DESC);

CREATE TRIGGER compliance_settings_history_no_update BEFORE UPDATE OR DELETE ON compliance_settings_history
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER compliance_settings_history_no_truncate BEFORE TRUNCATE ON compliance_settings_history
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- Labels keep the codes they were issued with (plan 9.4): a later change of GLN or prefix
-- never alters one. `demo` marks labels issued in demo mode: they print the watermark and form
-- the reprint list after go-live (plan 9.7).
CREATE TABLE issued_labels (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    branch_id       uuid        NOT NULL,
    kind            text        NOT NULL CHECK (kind IN ('ship_to', 'zone', 'sscc')),
    -- Human-readable element string, e.g. (410)9521234000112.
    element_string  text        NOT NULL CHECK (element_string ~ '^\([0-9]{2,4}\)'),
    -- The site code and town as printed beside the barcode.
    site_code       text        NOT NULL,
    town            text        NOT NULL,
    zone            text,
    sscc            text        CHECK (sscc IS NULL OR (sscc ~ '^[0-9]{18}$' AND public.gs1_check_digit_ok(sscc))),
    demo            boolean     NOT NULL,
    issued_by       uuid        REFERENCES users (id),
    issued_at       timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    CONSTRAINT issued_labels_sscc_once UNIQUE (organization_id, sscc),
    CONSTRAINT issued_labels_sscc_kind CHECK ((kind = 'sscc') = (sscc IS NOT NULL)),
    CONSTRAINT issued_labels_zone_kind CHECK ((kind = 'zone') = (zone IS NOT NULL))
);

CREATE INDEX issued_labels_idx ON issued_labels (organization_id, issued_at DESC, id DESC);

CREATE TRIGGER issued_labels_no_update BEFORE UPDATE OR DELETE ON issued_labels
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- Going live is a checklist and two people (plan 9.6): one asks, another approves. The check
-- runs again at approval; nothing here flips the mode on its own.
CREATE TABLE go_live_requests (
    id               uuid        PRIMARY KEY,
    organization_id  uuid        NOT NULL REFERENCES organizations (id),
    status           text        NOT NULL DEFAULT 'pending'
                                 CHECK (status IN ('pending', 'approved', 'rejected', 'withdrawn')),
    reason           text        NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 1000),
    requested_by     uuid        NOT NULL REFERENCES users (id),
    requested_at     timestamptz NOT NULL DEFAULT now(),
    decided_by       uuid        REFERENCES users (id),
    decided_at       timestamptz,
    decision_comment text        CHECK (decision_comment IS NULL OR length(btrim(decision_comment)) BETWEEN 1 AND 1000),
    version          integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    CONSTRAINT go_live_requests_decided CHECK ((status = 'pending') = (decided_by IS NULL AND decided_at IS NULL)),
    CONSTRAINT go_live_requests_four_eyes CHECK (status NOT IN ('approved', 'rejected') OR decided_by <> requested_by)
);

CREATE UNIQUE INDEX go_live_requests_one_pending ON go_live_requests (organization_id) WHERE status = 'pending';
