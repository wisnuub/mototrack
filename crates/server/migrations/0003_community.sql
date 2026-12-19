-- Profile photos. A new photo gets a new id, so no cache shows the old one.
create table avatars (
  id         uuid primary key default gen_random_uuid(),
  user_id    uuid not null unique references users on delete cascade,
  jpeg       bytea not null,
  created_at timestamptz not null default now()
);

-- A picture of the finished job, kept with the bike's photos.
alter table bike_log add column photo uuid references bike_photos on delete set null;

-- Speed and time at every point, for the places where riders speed. Older
-- rides have neither: their batches are gone.
alter table ride_points add column kmh real, add column at timestamptz;
create index ride_points_fast on ride_points (lat, lng) where kmh >= 100;

-- Rides, meetups and road news. Without a group everyone nearby sees it.
create table events (
  id         uuid primary key default gen_random_uuid(),
  user_id    uuid not null references users on delete cascade,
  group_id   uuid references groups on delete cascade,
  kind       text not null,
  title      text not null,
  note       text,
  place_name text not null,
  lat        double precision not null,
  lng        double precision not null,
  starts_at  timestamptz not null,
  ends_at    timestamptz not null,
  -- Rupiah per person, 0 is free, null not said.
  price      bigint,
  -- Where to book a place: a link or a WhatsApp number. Official accounts only.
  booking    text,
  created_at timestamptz not null default now()
);
create index events_open on events (ends_at);
create index on events (group_id);
create index on events (user_id);

-- A poster or banner. A new picture gets a new id.
create table event_posters (
  id       uuid primary key default gen_random_uuid(),
  event_id uuid not null unique references events on delete cascade,
  jpeg     bytea not null
);

-- Checked by hand: 'official' for brands, clubs and dealers, 'dev' for the
-- people who make the app. Either gets longer events and booking links.
alter table users add column badge text check (badge in ('official', 'dev'));

create table event_going (
  event_id uuid not null references events on delete cascade,
  user_id  uuid not null references users on delete cascade,
  primary key (event_id, user_id)
);

-- Enough reports from different people take a public event off the map.
create table event_reports (
  event_id uuid not null references events on delete cascade,
  user_id  uuid not null references users on delete cascade,
  primary key (event_id, user_id)
);
