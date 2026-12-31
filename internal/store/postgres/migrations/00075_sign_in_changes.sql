-- +goose Up
-- 066_sign_in_changes.sql: each change to how an account signs in, migration 00075_sign_in_changes.sql.
-- The person reads them at GET /v1/auth/factors, and dillad deletes a row after 90 days (dillad.SignInChangeRetention).
-- kind is store.SignInChange*. name is a passkey's name and null for every other kind. device_id is the device that did it,
-- null for the host. passkey is the start of the passkey's credential id, so that a removal says which one of two with
-- the same name; the credential id itself goes with the passkey. id is what a device remembers as seen, so it only grows. After a dump and a load it goes on from the
-- highest id that is left, so the id of a deleted row can come again: a device compares at as well.
CREATE TABLE sign_in_changes (
  id        BIGINT   GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  user_id   BYTEA    NOT NULL CHECK (octet_length(user_id) = 16) REFERENCES users(id) ON DELETE CASCADE,
  kind      SMALLINT NOT NULL,
  name      TEXT,
  device_id BYTEA    CHECK (device_id IS NULL OR octet_length(device_id) = 16) REFERENCES devices(id),
  passkey   BYTEA    CHECK (passkey IS NULL OR octet_length(passkey) BETWEEN 1 AND 16),
  at        BIGINT   NOT NULL
);

CREATE INDEX sign_in_changes_by_user ON sign_in_changes(user_id, id);

-- +goose Down
DROP TABLE sign_in_changes;
