-- +goose Up
-- 067_password_reset.sql: a password that the host made for somebody who forgot theirs, migration
-- 00076_password_reset.sql. It is when that password ends; NULL for one that the person chose.
ALTER TABLE password_credentials ADD COLUMN reset_expires INTEGER;

-- +goose Down
-- An older server knows no end of a password: one that the host made, an expired one too, would sign in there for good. The
-- row stays, since an account without one could set a first password; no password has this hash.
UPDATE password_credentials
SET phc = '$argon2id$v=19$m=19456,t=2,p=1$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA'
WHERE reset_expires IS NOT NULL;
ALTER TABLE password_credentials DROP COLUMN reset_expires;
