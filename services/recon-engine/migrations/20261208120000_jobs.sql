-- Week 3: background jobs (DOCUMENTATION §7.6). Workers claim jobs with
-- SELECT ... FOR UPDATE SKIP LOCKED, hold a lease they renew with heartbeats, and retry
-- with exponential backoff. `attempts` doubles as a fencing token: every claim increments
-- it, so a worker that lost its lease can no longer complete or fail the job.

CREATE TABLE jobs (
    id                BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind              TEXT        NOT NULL CHECK (kind IN ('reconcile')),
    payload           JSONB       NOT NULL DEFAULT '{}',
    status            TEXT        NOT NULL DEFAULT 'queued'
                                  CHECK (status IN ('queued', 'running', 'succeeded', 'failed')),
    attempts          INTEGER     NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts      INTEGER     NOT NULL DEFAULT 3 CHECK (max_attempts >= 1),
    -- Not before this time: now() when enqueued, later after a failed attempt (backoff).
    run_after         TIMESTAMPTZ NOT NULL DEFAULT now(),
    lease_expires_at  TIMESTAMPTZ,
    locked_by         TEXT,        -- last worker that claimed it (kept for debugging)
    last_error        TEXT,
    result            JSONB,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT jobs_lease_only_when_running
        CHECK ((status = 'running') = (lease_expires_at IS NOT NULL)),
    CONSTRAINT jobs_result_only_when_succeeded
        CHECK (result IS NULL OR status = 'succeeded'),
    CONSTRAINT jobs_attempts_within_max CHECK (attempts <= max_attempts)
);

-- The claim query looks for queued jobs that are due and running jobs whose lease expired.
CREATE INDEX jobs_status_run_after_idx ON jobs (status, run_after);

-- The run a job produced. Nullable: POST /recon-runs still runs synchronously, without a job.
ALTER TABLE recon_runs ADD COLUMN job_id BIGINT REFERENCES jobs (id);
CREATE INDEX recon_runs_job_id_idx ON recon_runs (job_id) WHERE job_id IS NOT NULL;
