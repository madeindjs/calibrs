-- Hidden libraries are left out of the combined views (home, types, search).
ALTER TABLE libraries ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;
