-- ComicInfo `Number` (stored as chapter) is the source of truth for the
-- series index of comics; older scans preferred `Volume`.
UPDATE books SET series_index = chapter WHERE format = 'cbz' AND chapter IS NOT NULL;
