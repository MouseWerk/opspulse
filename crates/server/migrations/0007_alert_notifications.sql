-- Zeitpunkt der letzten Benachrichtigung je Alert, Grundlage für
-- Erinnerungen (alert_rules.repeat_every_seconds).
ALTER TABLE alerts ADD COLUMN last_notified_at TEXT;
