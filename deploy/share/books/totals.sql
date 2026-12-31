-- What a database holds, in lines that can be compared. It names tables, rules and the ids of businesses, never people.
-- A login that row-level security limits gets an error instead of a part of the totals.
SET row_security = off;

-- The rows of each table.
SELECT format('SELECT %L, count(*) FROM %I.%I', 'rows ' || n.nspname || '.' || c.relname, n.nspname, c.relname)
FROM pg_class c
JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE c.relkind = 'r' AND c.relpersistence <> 't' AND n.nspname NOT IN ('pg_catalog', 'information_schema')
ORDER BY n.nspname, c.relname
\gexec

-- The posted entries of each business, with their debit and credit.
SELECT 'posted ' || w.id, count(DISTINCT h.id),
       'debit ' || coalesce(sum(l.debit), 0)::numeric(30, 8),
       'credit ' || coalesce(sum(l.credit), 0)::numeric(30, 8)
FROM workspaces w
LEFT JOIN journal_headers h ON h.workspace_id = w.id AND h.status = 'posted'
LEFT JOIN journal_lines l ON l.journal_header_id = h.id
GROUP BY w.id
ORDER BY w.id;

-- The stored papers: how many, and their bytes.
SELECT format('SELECT %1$L, count(%2$I), coalesce(sum(octet_length(%2$I)), 0) || '' bytes'' FROM %3$I.%4$I',
              'papers ' || n.nspname || '.' || c.relname || '.' || a.attname, a.attname, n.nspname, c.relname)
FROM pg_attribute a
JOIN pg_class c ON c.oid = a.attrelid
JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE c.relkind = 'r' AND c.relpersistence <> 't' AND n.nspname NOT IN ('pg_catalog', 'information_schema')
  AND a.atttypid = 'bytea'::regtype AND NOT a.attisdropped
ORDER BY n.nspname, c.relname, a.attname
\gexec

-- The row rules: whether each table enforces them, and what each one says.
SELECT 'row rules ' || n.nspname || '.' || c.relname,
       CASE WHEN c.relrowsecurity THEN 'on' ELSE 'off' END,
       CASE WHEN c.relforcerowsecurity THEN 'forced' ELSE 'not forced' END
FROM pg_class c
JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE c.relkind = 'r' AND c.relpersistence <> 't' AND n.nspname NOT IN ('pg_catalog', 'information_schema')
ORDER BY n.nspname, c.relname;

SELECT 'row rule ' || schemaname || '.' || tablename || '.' || policyname, permissive, cmd,
       array_to_string(ARRAY(SELECT role::text COLLATE "C" FROM unnest(roles) role ORDER BY 1), ','),
       md5(concat_ws(' check ', coalesce(qual, ''), coalesce(with_check, '')))
FROM pg_policies
ORDER BY schemaname, tablename, policyname;

-- The triggers, and whether each one is on.
SELECT 'trigger ' || n.nspname || '.' || c.relname || '.' || t.tgname, t.tgenabled, md5(pg_get_triggerdef(t.oid))
FROM pg_trigger t
JOIN pg_class c ON c.oid = t.tgrelid
JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE NOT t.tgisinternal
ORDER BY n.nspname, c.relname, t.tgname;
