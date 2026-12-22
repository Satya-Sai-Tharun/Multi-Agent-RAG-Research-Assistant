CREATE EXTENSION IF NOT EXISTS vector;

ALTER TABLE chunks
    ADD COLUMN embedding       vector(768) NOT NULL,
    -- Vectors from different models cannot be compared.
    ADD COLUMN embedding_model text NOT NULL,
    -- No GIN index: under row-level security Postgres checks the tenant first, and
    -- would not use one. The unique key's tenant_id prefix narrows the scan instead.
    ADD COLUMN tsv tsvector NOT NULL
        GENERATED ALWAYS AS (to_tsvector('english', coalesce(heading, '') || ' ' || text)) STORED;

-- One row per document that still needs work; finished and failed jobs are deleted,
-- because documents.status holds the outcome. IDs only: this table is read before a
-- tenant is known.
CREATE TABLE jobs (
    document_id  uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL,
    attempts     integer NOT NULL DEFAULT 0,
    run_after    timestamptz NOT NULL DEFAULT now(),
    locked_until timestamptz,
    -- Changes with every claim, so a worker that lost its lease cannot finish the job.
    lock_token   uuid,
    FOREIGN KEY (tenant_id, document_id) REFERENCES documents (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX ON jobs (run_after);

-- rag_app may add a job in the same transaction as its document, for its own tenant
-- only, and cannot read the queue. rag_system runs the queue.
ALTER TABLE jobs ENABLE ROW LEVEL SECURITY;
ALTER TABLE jobs FORCE ROW LEVEL SECURITY;
CREATE POLICY enqueue ON jobs FOR INSERT TO rag_app
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
CREATE POLICY run_queue ON jobs TO rag_system USING (true) WITH CHECK (true);

GRANT INSERT ON jobs TO rag_app;
GRANT SELECT, UPDATE, DELETE ON jobs TO rag_system;
