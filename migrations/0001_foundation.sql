-- Roles belong to the whole Postgres cluster, so they may already exist.
-- `rag migrate` sets their passwords from the configured URLs.
DO $$
DECLARE
    role_name text;
BEGIN
    FOREACH role_name IN ARRAY ARRAY['rag_app', 'rag_system'] LOOP
        BEGIN
            EXECUTE format(
                'CREATE ROLE %I LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEDB NOCREATEROLE', role_name);
        EXCEPTION WHEN duplicate_object OR unique_violation THEN
            NULL;
        END;
    END LOOP;
END $$;

GRANT USAGE ON SCHEMA public TO rag_app, rag_system;

-- System tables: read before a tenant is known. rag_app has no access to them.

CREATE TABLE tenants (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name       text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE users (
    id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    email         text NOT NULL UNIQUE CHECK (email = lower(email)),
    password_hash text NOT NULL,
    created_at    timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE memberships (
    tenant_id uuid NOT NULL REFERENCES tenants ON DELETE CASCADE,
    user_id   uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    role      text NOT NULL CHECK (role IN ('owner', 'admin', 'member', 'viewer')),
    PRIMARY KEY (tenant_id, user_id)
);
CREATE INDEX ON memberships (user_id);

-- The foreign key to memberships ends a session when the user leaves the tenant.
CREATE TABLE sessions (
    token_hash bytea PRIMARY KEY,
    user_id    uuid NOT NULL,
    tenant_id  uuid NOT NULL,
    expires_at timestamptz NOT NULL,
    FOREIGN KEY (tenant_id, user_id) REFERENCES memberships ON DELETE CASCADE
);
CREATE INDEX ON sessions (expires_at);
CREATE INDEX ON sessions (tenant_id, user_id);

GRANT SELECT, INSERT ON tenants, users, memberships TO rag_system;
GRANT SELECT, INSERT, DELETE ON sessions TO rag_system;

-- Tenant tables: reached only through TenantTx. rag_system has no access to them.

CREATE TABLE documents (
    id           uuid NOT NULL PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id    uuid NOT NULL REFERENCES tenants ON DELETE CASCADE,
    name         text NOT NULL,
    source_kind  text NOT NULL CHECK (source_kind IN ('upload', 'url')),
    source_url   text,
    storage_key  text NOT NULL,
    content_hash bytea NOT NULL,
    status       text NOT NULL DEFAULT 'pending'
                 CHECK (status IN ('pending', 'processing', 'ready', 'failed')),
    page_count   integer,
    error_code   text,
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, id),
    UNIQUE (tenant_id, content_hash)
);

-- Stage 2 adds the embedding and full-text columns, with pgvector.
CREATE TABLE chunks (
    id          uuid NOT NULL PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id   uuid NOT NULL,
    document_id uuid NOT NULL,
    ordinal     integer NOT NULL,
    page        integer,
    heading     text,
    text        text NOT NULL,
    token_count integer NOT NULL,
    UNIQUE (tenant_id, document_id, ordinal),
    -- Includes tenant_id so a chunk cannot belong to another tenant's document.
    FOREIGN KEY (tenant_id, document_id) REFERENCES documents (tenant_id, id) ON DELETE CASCADE
);

-- FORCE applies the policy to the table owner too. An unset tenant reads back as
-- NULL or '', and both must match no rows.
ALTER TABLE documents ENABLE ROW LEVEL SECURITY;
ALTER TABLE documents FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant_isolation ON documents
    USING      (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

ALTER TABLE chunks ENABLE ROW LEVEL SECURITY;
ALTER TABLE chunks FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant_isolation ON chunks
    USING      (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

GRANT SELECT, INSERT, UPDATE, DELETE ON documents, chunks TO rag_app;
