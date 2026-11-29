CREATE TABLE image_requests (
    message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    model_id TEXT NOT NULL,
    model_name TEXT NOT NULL,
    source_id TEXT REFERENCES assets(id) ON DELETE SET NULL,
    options TEXT NOT NULL
);

CREATE INDEX image_requests_source ON image_requests(source_id);
