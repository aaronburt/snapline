ALTER TABLE capture ADD COLUMN text_state TEXT CHECK (text_state IN ('new', 'requested', 'done', 'failed'));
CREATE INDEX capture_text_queue ON capture(text_state, id) WHERE text_state IN ('new', 'requested');
