-- AI usage accounting, response cache and natural-language search history.
CREATE TABLE IF NOT EXISTS ai_usage(
 id INTEGER PRIMARY KEY,
 request_kind TEXT NOT NULL,
 provider TEXT NOT NULL,
 model TEXT NOT NULL,
 prompt_tokens INTEGER NOT NULL DEFAULT 0,
 completion_tokens INTEGER NOT NULL DEFAULT 0,
 total_tokens INTEGER NOT NULL DEFAULT 0,
 cached INTEGER NOT NULL DEFAULT 0 CHECK(cached IN (0,1)),
 success INTEGER NOT NULL DEFAULT 0 CHECK(success IN (0,1)),
 error TEXT,
 created_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS ai_usage_created ON ai_usage(created_at DESC);

CREATE TABLE IF NOT EXISTS ai_response_cache(
 cache_key TEXT PRIMARY KEY,
 provider TEXT NOT NULL,
 model TEXT NOT NULL,
 kind TEXT NOT NULL,
 input_hash TEXT NOT NULL,
 response_json TEXT NOT NULL,
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ai_response_cache_expiry ON ai_response_cache(expires_at);

CREATE TABLE IF NOT EXISTS ai_search_history(
 id INTEGER PRIMARY KEY,
 query TEXT NOT NULL,
 answer_json TEXT NOT NULL,
 created_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS ai_search_history_created ON ai_search_history(created_at DESC);
