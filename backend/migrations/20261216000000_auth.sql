-- Firebase-authenticated users and their server-side sessions.
CREATE TABLE users (
    uid         TEXT PRIMARY KEY,               -- Firebase user id
    email       TEXT NOT NULL,
    name        TEXT NOT NULL DEFAULT '',
    status      TEXT NOT NULL DEFAULT 'pending'
                CHECK (status IN ('pending', 'approved', 'rejected')),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE sessions (
    token_hash  BYTEA PRIMARY KEY,              -- sha256 of the cookie value
    uid         TEXT NOT NULL REFERENCES users(uid) ON DELETE CASCADE,
    expires_at  TIMESTAMPTZ NOT NULL
);

CREATE INDEX idx_sessions_expires ON sessions (expires_at);
