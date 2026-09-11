-- ============================================================
-- MotoTrack — self-hosted Postgres schema
-- Derived from src/lib/db.ts row mappers (NOT from the stale
-- supabase/schema.sql, which drifted from actual app code).
-- Safe to re-run (all statements are idempotent).
-- ============================================================

create extension if not exists pgcrypto;

-- ─── Phase 1: Auth ──────────────────────────────────────────

create table if not exists users (
  id             uuid primary key default gen_random_uuid(),
  email          text unique not null,
  password_hash  text,                    -- null for Google-only accounts
  provider       text not null default 'email',  -- 'email' | 'google'
  google_id      text unique,
  token_version  int not null default 0,  -- bump to invalidate all issued JWTs (ban, password change)
  created_at     timestamptz default now()
);

create table if not exists profiles (
  id          uuid primary key references users(id) on delete cascade,
  name        text not null,
  avatar      text default '🤙',
  username    text unique,
  location    text,
  badges      text[] default '{}',
  is_admin    boolean default false,
  is_banned   boolean default false,
  created_at  timestamptz default now()
);
