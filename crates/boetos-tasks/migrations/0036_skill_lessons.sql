ALTER TABLE skill ADD COLUMN archived INTEGER NOT NULL DEFAULT 0 CHECK(archived IN(0,1));
ALTER TABLE skill ADD COLUMN last_used INTEGER;
ALTER TABLE skill ADD COLUMN project_id TEXT;
ALTER TABLE skill ADD COLUMN agent_id TEXT;
CREATE TABLE skill_version (
    item_id TEXT NOT NULL REFERENCES skill(item_id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    instructions TEXT NOT NULL,
    approved INTEGER NOT NULL CHECK(approved IN(0,1)),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (item_id, version)
);
