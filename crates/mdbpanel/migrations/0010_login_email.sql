-- Sign-in is by email. An email is unique (case-insensitive) once set; accounts created before
-- this change keep working with their username until they add one.
CREATE UNIQUE INDEX idx_users_email ON users(lower(email)) WHERE email != '';
