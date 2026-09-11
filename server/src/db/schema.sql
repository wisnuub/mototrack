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

-- Opt-out of contributing to the community heatmap.
alter table profiles add column if not exists share_rides boolean not null default true;

-- ─── Phase 2: Rides ─────────────────────────────────────────

create table if not exists rides (
  id             uuid primary key default gen_random_uuid(),
  user_id        uuid not null references users(id) on delete cascade,
  bike_name      text,
  started_at     timestamptz not null,
  ended_at       timestamptz,
  duration_ms    bigint,
  distance_km    numeric(8,2) not null default 0,
  max_speed_kmh  int not null default 0,
  avg_speed_kmh  int not null default 0,
  start_location text,
  end_location   text,
  created_at     timestamptz not null default now()
);

create index if not exists rides_user_started_idx on rides (user_id, started_at desc);

-- Waypoints live in their own table rather than a JSON blob on `rides` so the
-- heatmap can aggregate them in SQL instead of pulling every route into memory.
create table if not exists ride_waypoints (
  ride_id     uuid not null references rides(id) on delete cascade,
  seq         int  not null,
  lat         double precision not null,
  lng         double precision not null,
  speed_kmh   int,
  heading     int,
  recorded_at timestamptz,
  primary key (ride_id, seq)
);

create index if not exists ride_waypoints_latlng_idx on ride_waypoints (lat, lng);
