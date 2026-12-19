-- Which sign-in method each user last used. Existing users all came in through Google.
ALTER TABLE users ADD COLUMN provider TEXT NOT NULL DEFAULT 'google.com';
