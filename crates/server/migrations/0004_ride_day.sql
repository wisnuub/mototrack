-- What a piece of road news is about. Closed roads, jams and floods make
-- live routes go around them.
alter table events add column tag text
  check (tag in ('razia', 'macet', 'tutup', 'banjir', 'kecelakaan', 'rusak'));

-- A group's next ride: where and when everyone meets. One per group; a new
-- one gets a new id, so the old answers go with the old one.
create table meetups (
  id         uuid primary key default gen_random_uuid(),
  group_id   uuid not null unique references groups on delete cascade,
  place_name text not null,
  lat        double precision not null,
  lng        double precision not null,
  meet_at    timestamptz not null,
  created_by uuid references users on delete set null,
  created_at timestamptz not null default now()
);

-- Coming, not coming, not sure yet. Arrival is noticed from the live position.
create table meetup_answers (
  meetup_id  uuid not null references meetups on delete cascade,
  user_id    uuid not null references users on delete cascade,
  answer     text check (answer in ('yes', 'no', 'maybe')),
  arrived_at timestamptz,
  primary key (meetup_id, user_id)
);

-- What happened to riders during the day: arrived at the meeting point, lost
-- the connection (with the last battery level and position), back again.
create table ride_log (
  id       bigserial primary key,
  group_id uuid not null references groups on delete cascade,
  user_id  uuid not null references users on delete cascade,
  kind     text not null check (kind in ('arrived', 'lost', 'back')),
  battery  smallint,
  lat      double precision,
  lng      double precision,
  at       timestamptz not null default now()
);
create index on ride_log (group_id, at);
