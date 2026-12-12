-- Who made each workflow change: the reviewer the dashboard's nginx signs in (X-Reviewer),
-- else the `reviewer` in the request body. Null for events recorded before this column
-- existed, and for API calls that name nobody.
ALTER TABLE exception_events ADD COLUMN actor TEXT;
