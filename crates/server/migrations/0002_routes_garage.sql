create table plans (
  id         uuid primary key default gen_random_uuid(),
  user_id    uuid not null references users on delete cascade,
  body       text not null,   -- shared::route::Plan as JSON
  created_at timestamptz not null default now()
);
create index on plans (user_id, created_at desc);

alter table groups add column plan text;

create table bike_photos (
  id         uuid primary key default gen_random_uuid(),
  bike_id    uuid not null references bikes on delete cascade,
  jpeg       bytea not null,
  cover      boolean not null default false,
  created_at timestamptz not null default now()
);
create index on bike_photos (bike_id);
create unique index bike_photos_one_cover on bike_photos (bike_id) where cover;

create table bike_log (
  id         uuid primary key default gen_random_uuid(),
  bike_id    uuid not null references bikes on delete cascade,
  kind       text not null,
  part       text not null,
  title      text,
  note       text,
  link       text,
  cost       int,
  km         int,
  day        date not null,
  created_at timestamptz not null default now()
);
create index on bike_log (bike_id, day desc);
