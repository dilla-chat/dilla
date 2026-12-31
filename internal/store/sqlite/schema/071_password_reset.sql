-- 067_password_reset.sql: a password that the host made for somebody who forgot theirs, migration
-- 00076_password_reset.sql. It is when that password ends; NULL for one that the person chose.
ALTER TABLE password_credentials ADD COLUMN reset_expires INTEGER;
