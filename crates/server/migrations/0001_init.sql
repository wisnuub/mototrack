create table users (
  id            uuid primary key default gen_random_uuid(),
  email         text not null unique,
  password_hash text not null,
  name          text not null,
  username      text unique,
  hof_hidden    boolean not null default false,
  created_at    timestamptz not null default now()
);

-- Opaque tokens, stored hashed. Deleting a row signs that session out.
create table sessions (
  token_hash bytea primary key,
  user_id    uuid not null references users on delete cascade,
  created_at timestamptz not null default now(),
  seen_at    timestamptz not null default now()
);
create index on sessions (user_id);

create table bikes (
  id           uuid primary key default gen_random_uuid(),
  user_id      uuid not null references users on delete cascade,
  brand        text not null,
  model        text not null,
  year         int,
  cc           int,
  nickname     text,
  plate        text,
  odometer_km  int not null default 0,
  oil_km       int,
  oil_every_km int,
  main         boolean not null default false,
  created_at   timestamptz not null default now()
);
create index on bikes (user_id);
create unique index bikes_one_main on bikes (user_id) where main;

create table groups (
  id         uuid primary key default gen_random_uuid(),
  name       text not null,
  code       text not null unique,
  owner_id   uuid not null references users on delete cascade,
  dest_name  text,
  dest_lat   double precision,
  dest_lng   double precision,
  created_at timestamptz not null default now()
);

create table members (
  group_id  uuid not null references groups on delete cascade,
  user_id   uuid not null references users on delete cascade,
  sharing   boolean not null default true,
  joined_at timestamptz not null default now(),
  read_id   bigint not null default 0,
  primary key (group_id, user_id)
);
create index on members (user_id);

create table messages (
  id       bigint generated always as identity primary key,
  group_id uuid not null references groups on delete cascade,
  user_id  uuid not null references users on delete cascade,
  kind     text not null,
  body     text not null,
  lat      double precision,
  lng      double precision,
  at       timestamptz not null default now()
);
create index on messages (group_id, id desc);

create table sos (
  user_id uuid primary key references users on delete cascade,
  lat     double precision,
  lng     double precision,
  at      timestamptz not null default now()
);

create table challenges (
  id         uuid primary key default gen_random_uuid(),
  user_id    uuid not null references users on delete cascade,
  bytes      bytea not null,
  created_at timestamptz not null default now()
);

create table devices (
  id           uuid primary key default gen_random_uuid(),
  user_id      uuid not null references users on delete cascade,
  model        text not null,
  public_key   bytea not null,          -- uncompressed P-256 point
  trusted      boolean not null,
  problem      text,
  serials      text[] not null default '{}',  -- checked against Google's revocation list
  created_at   timestamptz not null default now()
);
create index on devices (user_id);

create table rides (
  id            uuid primary key default gen_random_uuid(),
  user_id       uuid not null references users on delete cascade,
  bike_id       uuid references bikes on delete set null,
  device_id     uuid references devices on delete set null,
  seed          text not null,
  started_at    timestamptz not null default now(),
  finished_at   timestamptz,
  distance_m    double precision not null default 0,
  duration_ms   bigint not null default 0,
  moving_ms     bigint not null default 0,
  max_speed_kmh real not null default 0,
  avg_speed_kmh real not null default 0,
  verdict       text not null default 'unranked',
  reasons       text not null default '[]'
);
create index on rides (user_id, started_at desc);
create index rides_verified on rides (started_at) where verdict = 'verified';
-- Two phones on one account must not collect kilometres at the same time.
create unique index rides_one_active on rides (user_id) where finished_at is null;

create table ride_batches (
  ride_id uuid not null references rides on delete cascade,
  seq     int not null,
  prev    text not null,
  hash    text not null,
  body    bytea not null,
  primary key (ride_id, seq)
);

create table ride_points (
  ride_id uuid not null references rides on delete cascade,
  i       int not null,
  lat     double precision not null,
  lng     double precision not null,
  moving  boolean not null,
  primary key (ride_id, i)
);
create index ride_points_exact on ride_points (lat, lng) where moving;
