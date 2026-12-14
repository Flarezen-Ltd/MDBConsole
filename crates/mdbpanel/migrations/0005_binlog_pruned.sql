-- Pruned binlogs keep their row so the shipper never re-uploads them.
ALTER TABLE binlog_uploads ADD COLUMN pruned INTEGER NOT NULL DEFAULT 0;
