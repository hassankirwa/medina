-- Who cancelled a planned run, when and why. A cancelled run was never dispatched.
ALTER TABLE delivery_runs
    ADD COLUMN cancelled_by  uuid        REFERENCES users (id),
    ADD COLUMN cancelled_at  timestamptz,
    ADD COLUMN cancel_reason text        CHECK (cancel_reason IS NULL
                                                OR length(btrim(cancel_reason)) BETWEEN 1 AND 500);

ALTER TABLE delivery_runs DROP CONSTRAINT delivery_runs_dispatched;
ALTER TABLE delivery_runs ADD CONSTRAINT delivery_runs_dispatched CHECK (
    (status IN ('planned', 'cancelled')) = (dispatched_at IS NULL)
    AND (dispatched_at IS NULL) = (dispatched_by IS NULL)
    AND (status = 'completed') = (completed_at IS NOT NULL)
    AND (status = 'cancelled') = (cancelled_at IS NOT NULL)
    AND (cancelled_at IS NULL) = (cancelled_by IS NULL)
    AND (cancelled_at IS NULL) = (cancel_reason IS NULL));
